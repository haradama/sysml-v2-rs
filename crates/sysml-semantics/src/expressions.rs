//! The names written inside an expression.
//!
//! The model keeps an expression as the text its author wrote rather than
//! as a tree of elements, so the names in a constraint body, in the result
//! of a `calc` and after an `=` are read off the syntax and looked up from
//! the element the expression belongs to -- the scope the language gives
//! them. Working it out is a pass of its own: what an invocation hands its
//! arguments to, what a chain steps through, what a cast casts to.

use std::collections::HashSet;

use sysml_model::{ElementId, ElementKind, Value};
use sysml_syntax::{SyntaxKind, SyntaxNode, SyntaxToken, TextRange};

use crate::lookup::Reach;
use crate::syntax::*;
use crate::{Access, ResolveStats, Workspace};

impl Workspace {
    /// What each expression in the tree refers to, and what it invokes.
    ///
    /// A feature reference names a feature; an invocation names the function
    /// it hands its arguments to, which an operator names through the
    /// specification's operator table. Both are held on a `Membership` the
    /// builder stands there ahead of everything else, since
    /// `instantiatedType()` and `referent` each read the first one.
    pub(crate) fn resolve_expression_tree(
        &mut self,
        asked: &[ElementId],
        stats: &mut ResolveStats,
    ) {
        // Only what was asked for. Walking a name before the file it is
        // written in has been resolved settles what the walk found into
        // the caches this workspace keeps, and the answer a later pass
        // gets is then the one from before that file was there.
        let asked: HashSet<ElementId> = asked.iter().copied().collect();
        // What the expression builder made, and only that: a
        // `RequirementUsage` is a kind of `BooleanExpression` in SysML,
        // and reading one as an invocation hands its subject over as an
        // argument of something it never invoked.
        let expressions: Vec<(ElementId, SyntaxNode)> = self
            .expressions
            .clone()
            .into_iter()
            .filter_map(|elem| {
                // what a chain chains to is written with the chain, and
                // has no text of its own to be asked by
                let written = match self.source.contains_key(&elem) {
                    true => elem,
                    false => self.model.owner(elem)?,
                };
                asked
                    .contains(&written)
                    .then(|| self.written_as(written))
                    .flatten()
                    .map(|node| (elem, node))
            })
            .collect();
        for (elem, node) in expressions {
            // what a chain chains to: the feature a `Membership` names,
            // or the features the chain the expression owns goes through
            let chained = self
                .model
                .owner(elem)
                .is_some_and(|it| self.model.kind(it) == ElementKind::FeatureChainExpression)
                && (self.model.kind(elem) == ElementKind::Membership
                    || self.model.kind(elem) == ElementKind::Feature
                        && self.model.owning_member(elem));
            if chained {
                self.chains_to(elem, &node, stats);
                continue;
            }
            // `x istype T` names the type it asks about through a
            // membership of its own, beside the one naming the function
            if self.model.kind(elem) == ElementKind::Membership {
                match self.model.owner(elem).map(|it| self.model.kind(it)) {
                    Some(ElementKind::FeatureChainExpression) => {
                        self.chains_to(elem, &node, stats);
                    }
                    _ => self.names_what_it_asks_about(elem, &node, stats),
                }
                continue;
            }
            if self.model.kind(elem) == ElementKind::FeatureReferenceExpression {
                self.refers_where_it_is_written(elem);
                continue;
            }
            // `a#(1)` comes to one of the `a`s, whatever function the
            // `#` invokes -- and the argument it indexes is read before
            // the function is, since the rule holds where no library
            // is loaded to name one.
            if self.model.kind(elem) == ElementKind::IndexExpression {
                self.comes_to_one_of_what_it_indexes(elem);
            }
            let triggered = match self.model.maybe(elem, "kind") {
                Some(Value::EnumLit(kind)) => triggered_function(kind),
                _ => None,
            };
            let found = match (
                self.model.maybe(elem, "operator").and_then(Value::as_str),
                triggered,
            ) {
                (Some(operator), _) => {
                    invoked_function(operator).and_then(|it| self.named_globally(it))
                }
                (None, Some(named)) => self.named_globally(named),
                // `F(x)`, `new W()` and `xs->f()` name what they invoke,
                // and a name is a reference whether or not it resolves:
                // `new Nope()` was a model that resolved
                (None, None) => {
                    let (segments, range, counted) = match &invoked_through_arrow(&node)[..] {
                        // what `xs->f()` invokes is looked up with the
                        // names of the expression it is written in
                        named @ [_, ..] => (spelled(named), node.text_range(), true),
                        [] => {
                            // `F(x)` writes `F` where the names of the
                            // expression are looked up already
                            let callee = invoked_by_name(&node);
                            let mut chains = Vec::new();
                            name_chains(&node, &mut chains);
                            let counted = callee.as_ref().is_none_or(|it| chains.contains(it));
                            let segments =
                                callee.as_ref().map(operand_segments).unwrap_or_default();
                            let range = callee.map_or(node.text_range(), |it| it.text_range());
                            (segments, range, counted)
                        }
                    };
                    let found = self.resolve_operand(elem, &segments);
                    if !segments.is_empty() && !counted {
                        let file = self.file_of(elem);
                        match found {
                            // recorded as well as counted: a rename that
                            // does not know `new A()` names `A` leaves it
                            // naming nothing
                            Some(target) => {
                                stats.resolved += 1;
                                // only a name written in front of the
                                // arguments is counted here
                                let callee = invoked_by_name(&node)
                                    .expect("what is not counted names its callee");
                                let at = operand_ranges(&callee);
                                let name_range = last_name_range(&callee);
                                self.record(elem, file, range, name_range, &at, target);
                            }
                            None => self.record_miss(file, range, &segments, stats),
                        }
                    }
                    found
                }
            };
            let Some(target) = found else {
                continue;
            };
            // `x hastype T` owns a membership too, and it names `T`: the
            // function the operator invokes is never what that one holds,
            // and written there when `T` did not resolve, a misspelt type
            // was a test against the library's `hastype` itself
            let asks_about_a_type = matches!(
                self.model.maybe(elem, "operator").and_then(Value::as_str),
                Some("istype" | "hastype" | "as" | "meta" | "@" | "@@")
            );
            let standing = self
                .model
                .owned(elem)
                .iter()
                .copied()
                // nor is it what a chain chains to: `x.nope` is no
                // reference to the library's `'.'`
                .filter(|_| {
                    !asks_about_a_type
                        && self.model.kind(elem) != ElementKind::FeatureChainExpression
                })
                .find(|&child| self.model.kind(child) == ElementKind::Membership);
            if let Some(membership) = standing {
                self.try_set(membership, "memberElement", Value::Ref(target));
            }
            // `private calc getElapsedUtcTime { ... }` names no type,
            // and `validateInvocationExpressionInstantiatedType` holds
            // what invokes it to invoking something typed by a
            // behaviour. The notation writes that type nowhere.
            // `x.metadata` names an element and invokes nothing: what it
            // comes to is a `Metaobject`, and no `x`
            if self.model.kind(elem) == ElementKind::MetadataAccessExpression {
                continue;
            }
            self.type_by_implied_bases(target);
            self.hands_over_what_it_takes(elem, target, stats);
            if self.model.kind(elem) == ElementKind::ConstructorExpression {
                self.sets_what_it_names(elem, target, stats);
            }
            self.comes_to_what_it_invokes(elem, target);
        }
    }
    /// The expression an element the expression builder made was written
    /// as.
    ///
    /// The result of a body answers for its whole statement, which is
    /// where the names in it are looked up from; the expression is what
    /// the statement holds, inside whatever parentheses it wrote.
    pub(crate) fn written_as(&self, expression: ElementId) -> Option<SyntaxNode> {
        let node = self.source.get(&expression)?;
        if node.kind() != SyntaxKind::EXPR_STMT {
            return Some(node.clone());
        }
        let mut written = node.children().next()?;
        while written.kind() == SyntaxKind::PAREN_EXPR {
            let mut inside = written.children();
            match (inside.next(), inside.next()) {
                (Some(only), None) => written = only,
                _ => break,
            }
        }
        Some(written)
    }
    /// What a feature reference refers to, looked up where it is
    /// written -- unless that is settled already.
    fn refers_where_it_is_written(&mut self, reference: ElementId) {
        if self.model.maybe(reference, "referent").is_some() {
            return;
        }
        let segments = self
            .written_as(reference)
            .as_ref()
            .map(operand_segments)
            .unwrap_or_default();
        let from = self.written_from(reference);
        if let Some(target) = self.resolve_operand(from, &segments) {
            self.refers_to(reference, target);
        }
    }
    /// Where a name written in an expression is looked up from: the
    /// outermost of the invocations it is an argument of.
    ///
    /// An argument is held by a parameter of the invocation it is
    /// handed to, and that parameter redefines the function's own -- so
    /// read from where the element stands, the `target` of `source.x ==
    /// target.x` is first of all the `target` the library declares
    /// inside the `source` of `ControlFunctions::'.'`, which the
    /// argument inherits. The text names what is in scope where the
    /// whole expression is written, as it does for the names the
    /// expression is read for. A body is another matter: `{in x; x > 0}`
    /// declares the `x` it names, and the walk stops inside it.
    pub(crate) fn written_from(&self, expression: ElementId) -> ElementId {
        let mut from = expression;
        while let Some(owner) = self.model.owner(from) {
            let kind = self.model.kind(owner);
            // an invocation, as against a usage that is an expression --
            // a constraint, a calculation -- whose members are in scope
            let invoking = kind.is_a(ElementKind::InstantiationExpression)
                || kind == ElementKind::FeatureReferenceExpression;
            // the parameter an argument is the value of, and the result
            // a constructor hands its arguments to
            let handed = kind == ElementKind::FeatureValue
                || kind == ElementKind::Feature
                    && self.model.name(owner).is_none()
                    && self.model.owner(owner).is_some_and(|it| {
                        self.model
                            .kind(it)
                            .is_a(ElementKind::InstantiationExpression)
                    });
            if !(invoking || handed) {
                break;
            }
            from = owner;
        }
        // The value of a feature is written beside the feature and not
        // in it: `attribute col : Color = red;` does not name the `red`
        // of a `Color`, here as where the name is counted.
        match self.model.kind(from) {
            ElementKind::FeatureValue => self.model.owner(from).unwrap_or(from),
            _ => from,
        }
    }
    /// What an index expression comes to.
    ///
    /// `checkIndexExpressionResultSpecialization`: the result of `a#(1)`
    /// subsets the result of `a`.
    fn comes_to_one_of_what_it_indexes(&mut self, index: ElementId) {
        let Some((mine, theirs)) = self.indexes(index) else {
            return;
        };
        self.reified(
            mine,
            ElementKind::Subsetting,
            &[
                ("subsettingFeature", Value::Ref(mine)),
                ("subsettedFeature", Value::Ref(theirs)),
                ("isImplied", Value::Bool(true)),
            ],
        );
        self.model.set(mine, "isImpliedIncluded", Value::Bool(true));
        // what it specializes was worked out before this was written
        self.supertypes.remove(&mine);
    }
    /// The result of an index expression and the result of what it
    /// indexes -- or nothing, where that is a collection: `#` on a
    /// `Collections::Array` picks an element out of it, which is not an
    /// array. Whether it is one is known once `a` has been looked up,
    /// and the builder stands the expression in front of its argument,
    /// so the argument is looked up here rather than waited for.
    fn indexes(&mut self, index: ElementId) -> Option<(ElementId, ElementId)> {
        let argument = self.takes(index).into_iter().next()?;
        let sequence = self
            .model
            .owned(argument)
            .iter()
            .copied()
            .find(|&it| self.model.kind(it) == ElementKind::FeatureValue)
            .and_then(|it| self.model.maybe(it, "value").and_then(Value::as_id))?;
        if self.model.kind(sequence) == ElementKind::FeatureReferenceExpression {
            self.refers_where_it_is_written(sequence);
        }
        let theirs = self.hands_back(sequence)?;
        let collection = self.named_globally("Collections::Collection");
        if collection.is_some_and(|it| self.reaches(theirs, it)) {
            return None;
        }
        Some((self.hands_back(index)?, theirs))
    }
    /// The type a classification operator asks about.
    ///
    /// `x istype T` hands over `x` and names `T`, and the name is held
    /// on a membership of the expression's own beside the one naming
    /// the function it invokes.
    fn names_what_it_asks_about(
        &mut self,
        membership: ElementId,
        node: &SyntaxNode,
        stats: &mut ResolveStats,
    ) {
        let segments = operand_segments(node);
        // `all T` writes the type as an operand, which the names of the
        // expression already looked up; `xs istype T` writes it as a type
        // reference, which nothing else reads
        let counted = matches!(node.kind(), SyntaxKind::NAME_REF | SyntaxKind::PATH_EXPR);
        let found = self.resolve_operand(membership, &segments);
        if !counted {
            match found {
                Some(target) => {
                    stats.resolved += 1;
                    let file = self.file_of(membership);
                    let at = operand_ranges(node);
                    self.record(
                        membership,
                        file,
                        node.text_range(),
                        last_name_range(node),
                        &at,
                        target,
                    );
                }
                // `xs istype Nope` asks about nothing
                None => {
                    let file = self.file_of(membership);
                    self.record_miss(file, node.text_range(), &segments, stats);
                }
            }
        }
        let Some(target) = found else {
            return;
        };
        self.try_set(membership, "memberElement", Value::Ref(target));
        self.comes_to_what_it_casts_to(membership, target);
    }
    /// A cast comes to the type it casts to.
    ///
    /// `as` is "select instances of type (cast)", and `BaseFunctions::'as'`
    /// returns `Anything`: the type is named beside the operator rather than
    /// returned, so what the expression comes to is nowhere in the model
    /// unless this puts it there. `(that as SpatialItem).localClock` reads
    /// `localClock` on the strength of it.
    fn comes_to_what_it_casts_to(&mut self, membership: ElementId, cast: ElementId) {
        let casts = self
            .model
            .owner(membership)
            .filter(|&it| {
                matches!(
                    self.model.maybe(it, "operator").and_then(Value::as_str),
                    Some("as" | "meta")
                )
            })
            .and_then(|expression| self.hands_back(expression));
        let Some(result) = casts else {
            return;
        };
        let (kind, from, to) = match self.model.kind(cast).is_a(ElementKind::Classifier) {
            true => (ElementKind::FeatureTyping, "typedFeature", "type"),
            false => (
                ElementKind::Subsetting,
                "subsettingFeature",
                "subsettedFeature",
            ),
        };
        self.reified(
            result,
            kind,
            &[
                (from, Value::Ref(result)),
                (to, Value::Ref(cast)),
                ("isImplied", Value::Bool(true)),
            ],
        );
        self.model
            .set(result, "isImpliedIncluded", Value::Bool(true));
        // what it specializes was worked out before this was written
        self.supertypes.remove(&result);
    }
    /// The features a chain expression chains through.
    ///
    /// "If the membershipOwningNamespace is a FeatureChainExpression, then the
    /// local Namespace is the result parameter of the argument Expression":
    /// `(that as SpatialItem).localClock` reads `localClock` from what `that
    /// as SpatialItem` comes to, which for a cast is the type it casts to.
    /// And each name after the first is read from the feature before it:
    /// `FeatureChain : Feature = ownedRelationship += OwnedFeatureChaining (
    /// '.' ownedRelationship += OwnedFeatureChaining )+`.
    ///
    /// `member` is what the builder stood there for it: a `Membership`
    /// where the chain is to one feature, and a `Feature` owning a
    /// `FeatureChaining` apiece where it is to several.
    fn chains_to(
        &mut self,
        member: ElementId,
        node: &SyntaxNode,
        stats: &mut ResolveStats,
    ) -> Option<()> {
        let owner = self
            .model
            .owner(member)
            .expect("the builder puts the member on the expression it chains from");
        let (base, names) = sysml_syntax::chain_base(node)?;
        let mut targets = Vec::new();
        if sysml_syntax::is_name_chain(&base) {
            // A name from end to end -- `x.u.v` -- is looked up, counted
            // and recorded where the names of the expression are read,
            // as the one reference it is. Each step is that name as far
            // as the step.
            let segments = operand_segments(node);
            let steps = operand_chain_steps(node);
            let from = self.written_from(owner);
            for &depth in steps.iter().skip(1) {
                targets.push(self.resolve_operand(from, &segments[..depth])?);
            }
        } else {
            let file = self.file_of(member);
            for token in &names {
                let name = sysml_syntax::unquote(token.text());
                let range = token.text_range();
                let scopes = match targets.last().copied() {
                    None => self.comes_to_scopes(owner),
                    Some(before) => std::iter::once(before)
                        .chain(self.supertypes_of(before))
                        .collect(),
                };
                // where what the chain starts from is known and none of it has
                // the name, the name is missing like any other: `A().nope`
                let known = !scopes.is_empty();
                // a chain chains to a feature: `targetFeature` is null where
                // what the name reaches is not one, which is what the
                // derivation's own `oclIsKindOf(Feature)` guard says
                let found = scopes.into_iter().find_map(|scope| {
                    self.lookup(scope, &name, Reach::all(Access::External))
                        .filter(|&it| self.model.kind(it).is_a(ElementKind::Feature))
                });
                match found {
                    // a name like any other, which a rename has to follow:
                    // `A().y`, `c#(1).count`, `(as T).level`
                    Some(target) => {
                        stats.resolved += 1;
                        self.record(owner, file, range, range, &[range], target);
                        targets.push(target);
                    }
                    None => {
                        if known {
                            self.record_miss(file, range, &[name], stats);
                        }
                        return Some(());
                    }
                }
            }
        }
        let last = *targets.last()?;
        match self.model.kind(member) {
            ElementKind::Membership => {
                self.try_set(member, "memberElement", Value::Ref(last));
            }
            // `chainingFeature` is derived from the chainings, and kept
            // beside them because that is where every reader of a chain
            // looks
            _ => {
                self.try_set(member, "chainingFeature", Value::RefList(targets.clone()));
                self.chainings(member, targets);
            }
        }
        // `checkFeatureChainExpressionResultSpecialization` --
        // what a chain comes to is what it chains to
        if let Some(result) = self.hands_back(owner) {
            self.reified(
                result,
                ElementKind::Subsetting,
                &[
                    ("subsettingFeature", Value::Ref(result)),
                    ("subsettedFeature", Value::Ref(last)),
                    ("isImplied", Value::Bool(true)),
                ],
            );
            self.model
                .set(result, "isImpliedIncluded", Value::Bool(true));
            self.supertypes.remove(&result);
        }
        Some(())
    }
    /// Where the first name of a chain is read from: what the expression
    /// it chains from comes to.
    fn comes_to_scopes(&mut self, chain: ElementId) -> Vec<ElementId> {
        let held: Vec<ElementId> = self
            .takes(chain)
            .into_iter()
            .filter_map(|argument| {
                self.model
                    .owned(argument)
                    .iter()
                    .copied()
                    .find(|&it| self.model.kind(it) == ElementKind::FeatureValue)
                    .and_then(|it| self.model.maybe(it, "value").and_then(Value::as_id))
            })
            .collect();
        let mut scopes = Vec::new();
        for expression in held {
            // a cast names the type it casts to outright
            scopes.extend(
                self.model
                    .owned(expression)
                    .iter()
                    .copied()
                    .filter(|&it| self.model.kind(it) == ElementKind::Membership)
                    .filter_map(|it| self.model.get(it, "memberElement").and_then(Value::as_id))
                    .collect::<Vec<_>>(),
            );
            if let Some(result) = self.hands_back(expression) {
                scopes.extend(self.supertypes_of(result));
            }
        }
        scopes
    }
    /// Each argument redefines the parameter it is handed to.
    ///
    /// `deriveInvocationExpressionArgument` reads an argument back as "the
    /// owned feature that redefines this input, and the value it holds", and
    /// `validateInvocationExpressionParameterRedefinition` holds every
    /// argument to redefining exactly one. The notation names none of them, so
    /// the order is what says which is which.
    fn hands_over_what_it_takes(
        &mut self,
        invocation: ElementId,
        function: ElementId,
        stats: &mut ResolveStats,
    ) {
        let taken = self.taken_by(function, &mut Vec::new());
        let handed = self.takes(invocation);
        // An argument that names the parameter it is for says which one
        // it redefines; where none of them do, the order says it.
        let named: Vec<Option<ElementId>> = handed
            .iter()
            .map(|&argument| self.names_a_parameter(argument, function, stats))
            .collect();
        let pairs: Vec<(ElementId, ElementId)> = match named.iter().all(Option::is_some) {
            true => handed
                .iter()
                .copied()
                .zip(named.into_iter().flatten())
                .collect(),
            false => handed.into_iter().zip(taken).collect(),
        };
        for (argument, input) in pairs {
            self.reified(
                argument,
                ElementKind::Redefinition,
                &[
                    ("redefiningFeature", Value::Ref(argument)),
                    ("redefinedFeature", Value::Ref(input)),
                    ("isImplied", Value::Bool(true)),
                ],
            );
            self.model
                .set(argument, "isImpliedIncluded", Value::Bool(true));
            // what it specializes was worked out before this was written
            self.supertypes.remove(&argument);
        }
    }
    /// What `new A(y = 1)` gives the `A` it constructs a value for.
    ///
    /// A constructor hands its arguments to the result it constructs, and
    /// an argument that names a feature of the type is a value for that
    /// one: it redefines it, as a named argument to a function redefines
    /// the parameter it names.
    fn sets_what_it_names(
        &mut self,
        constructor: ElementId,
        constructed: ElementId,
        stats: &mut ResolveStats,
    ) -> Option<()> {
        let result = self.hands_back(constructor)?;
        for argument in self.model.owned(result).to_vec() {
            let Some(feature) = self.names_a_parameter(argument, constructed, stats) else {
                continue;
            };
            self.reified(
                argument,
                ElementKind::Redefinition,
                &[
                    ("redefiningFeature", Value::Ref(argument)),
                    ("redefinedFeature", Value::Ref(feature)),
                    ("isImplied", Value::Bool(true)),
                ],
            );
            self.model
                .set(argument, "isImpliedIncluded", Value::Bool(true));
            self.supertypes.remove(&argument);
        }
        Some(())
    }
    /// An invocation comes to what the function it invokes hands back.
    ///
    /// The result an invocation owns redefines the function's own: `@Safety`
    /// is a boolean because `BaseFunctions::'@'` returns one, and nothing else
    /// in the model says so.
    ///
    /// `checkInvocationExpressionSpecialization` has the invocation specialize
    /// the function outright. Read that way it inherits the function's
    /// parameters too, and every constraint counting what an invocation is
    /// handed counts those beside them -- which the standard removes as
    /// redefined and this model does not.
    fn comes_to_what_it_invokes(&mut self, invocation: ElementId, function: ElementId) {
        let mine = self.hands_back(invocation).expect(
            "the builder gives every invocation the parameter it hands its value back through",
        );
        // `checkInvocationExpressionBehaviorResultSpecialization` --
        // where what is invoked is no function, what the invocation
        // comes to is the thing itself: `new A(...)` comes to an `A`,
        // and a classifier hands nothing back for the result to
        // redefine.
        // `expr at { ... }` is typed by a function it does not name.
        let kind = self.model.kind(function);
        let a_function = kind.is_a(ElementKind::Function)
            || kind.is_a(ElementKind::Expression)
            || self
                .supertypes_of(function)
                .into_iter()
                .any(|up| self.model.kind(up).is_a(ElementKind::Function));
        if !a_function {
            self.reified(
                mine,
                ElementKind::FeatureTyping,
                &[
                    ("typedFeature", Value::Ref(mine)),
                    ("type", Value::Ref(function)),
                    ("isImplied", Value::Bool(true)),
                ],
            );
            self.model.set(mine, "isImpliedIncluded", Value::Bool(true));
            self.supertypes.remove(&mine);
            return;
        }
        let Some(theirs) = self.handed_back_by(function, &mut Vec::new()) else {
            return;
        };
        self.reified(
            mine,
            ElementKind::Redefinition,
            &[
                ("redefiningFeature", Value::Ref(mine)),
                ("redefinedFeature", Value::Ref(theirs)),
                ("isImplied", Value::Bool(true)),
            ],
        );
        self.model.set(mine, "isImpliedIncluded", Value::Bool(true));
        // what it specializes was worked out before this was written
        self.supertypes.remove(&mine);
    }
    /// The parameter something hands its value back through.
    fn hands_back(&self, of: ElementId) -> Option<ElementId> {
        self.model
            .owned(of)
            .iter()
            .copied()
            .find(|&it| self.model.maybe(it, "direction") == Some(&Value::EnumLit("out")))
    }
    /// The one a function hands back, its own or the one it inherits.
    fn handed_back_by(
        &mut self,
        function: ElementId,
        seen: &mut Vec<ElementId>,
    ) -> Option<ElementId> {
        if seen.contains(&function) {
            return None;
        }
        seen.push(function);
        if let Some(own) = self.hands_back(function) {
            return Some(own);
        }
        for up in self.supertypes_of(function) {
            if let Some(found) = self.handed_back_by(up, seen) {
                return Some(found);
            }
        }
        None
    }
    /// The parameter an argument names itself for, where it names one.
    ///
    /// The name is a reference like any other: `F(q = 1)` names the `q`
    /// of `F`, a rename of it has to reach the argument, and `F(nope =
    /// 1)` names nothing `F` takes.
    fn names_a_parameter(
        &mut self,
        argument: ElementId,
        function: ElementId,
        stats: &mut ResolveStats,
    ) -> Option<ElementId> {
        let node = self.source.get(&argument)?.clone();
        let name = operand_segments(&node).pop()?;
        let file = self.file_of(argument);
        let range = node.text_range();
        let found = self.lookup(function, &name, Reach::all(Access::Internal));
        match found {
            Some(parameter) => {
                stats.resolved += 1;
                self.record(argument, file, range, range, &[range], parameter);
            }
            None => self.record_miss(file, range, &[name], stats),
        }
        found
    }
    /// What something is handed, in the order it is handed them.
    fn takes(&self, of: ElementId) -> Vec<ElementId> {
        self.model
            .owned(of)
            .iter()
            .copied()
            .filter(|&it| {
                matches!(
                    self.model.maybe(it, "direction"),
                    Some(Value::EnumLit("in") | Value::EnumLit("inout"))
                )
            })
            .collect()
    }
    /// What a function takes, its own or the ones it inherits.
    ///
    /// `calc getOutput` is a usage, and the parameters it is invoked
    /// with are declared on the calculation that defines it. Read off
    /// the usage alone there are none, and every argument then redefines
    /// nothing.
    fn taken_by(&mut self, function: ElementId, seen: &mut Vec<ElementId>) -> Vec<ElementId> {
        if seen.contains(&function) {
            return Vec::new();
        }
        seen.push(function);
        let own = self.takes(function);
        if !own.is_empty() {
            return own;
        }
        for up in self.supertypes_of(function) {
            let taken = self.taken_by(up, seen);
            if !taken.is_empty() {
                return taken;
            }
        }
        Vec::new()
    }
    /// Resolve every name written in an expression, from `owner`.
    ///
    /// The model keeps an expression as the text the author wrote, so the
    /// names in it are read off the syntax and looked up from the element it
    /// belongs to. That is the scope the language gives them: the constraint
    /// of a requirement sees the requirement's subject, the result of a `calc`
    /// its parameters.
    pub(crate) fn resolve_expression(
        &mut self,
        owner: ElementId,
        expr: &SyntaxNode,
        stats: &mut ResolveStats,
    ) {
        let file = self.file_of(owner);
        let mut chains = Vec::new();
        name_chains(expr, &mut chains);
        for chain in chains {
            // `{in i; private attribute a = v#(i); a > 0}` declares `a` as
            // an element of its own, whose value is read with it
            if self.declared_in_a_body(file, &chain, expr) {
                continue;
            }
            let segments = operand_segments(&chain);
            // a parameter of a body expression the name is written in:
            // `{ in x; x > 0 }` names its own `x`
            let from = segments
                .first()
                .and_then(|first| self.body_parameter(file, &chain, expr, first))
                .unwrap_or(owner);
            let at = operand_ranges(&chain);
            let name_range = *at.last().expect("a name chain spells a name");
            let range = chain.text_range();
            let found = self.resolve_operand(from, &segments);
            // "if the resulting Element does not have the proper type for
            // its context, then the qualified name has no resolution":
            // what an expression refers to is a feature
            let itself = matches!(&segments[..], [only] if only == "self" || only == "that");
            let mismatch = found.filter(|&it| {
                !itself && names_a_value(&chain) && !self.model.kind(it).is_a(ElementKind::Feature)
            });
            if let Some(hit) = mismatch {
                self.wrong_kind = Some((hit, ElementKind::Feature));
                self.chain.clear();
            }
            match found.filter(|_| mismatch.is_none()) {
                Some(target) => {
                    stats.resolved += 1;
                    self.record(owner, file, range, name_range, &at, target);
                    // where the whole expression is that one name, the
                    // model reified it as a reference to a feature and
                    // this is the feature
                    if chain == *expr {
                        if let Some(reference) = self.reference_expression(owner) {
                            self.refers_to(reference, target);
                        }
                    }
                }
                None => {
                    self.record_miss(file, range, &segments, stats);
                }
            }
        }
        self.resolve_arrows(owner, expr, stats);
    }
    /// The usage a `perform`/`exhibit`/`include`/... or an `entry`/`do`/
    /// `exit` adapts, when it names one rather than declaring it: the
    /// reference is what the usage is *about*, and without it the model
    /// says only that something is performed.
    ///
    /// `satisfy r;` and `verify r;` among them. A name that resolves to
    /// nothing is reported like any other: `perform nope;` passed as a
    /// model that performs something. `satisfy requirement x by that`
    /// declares `x`, and writes no operand to look up.
    pub(crate) fn resolve_adapted(
        &mut self,
        id: ElementId,
        node: &SyntaxNode,
        stats: &mut ResolveStats,
    ) {
        // `satisfy r by p;` and `verify r;` name what they adapt as
        // `perform a;` does: `SatisfyRequirementUsage = ...
        // ownedRelationship += OwnedReferenceSubsetting`, and the same
        // of `RequirementVerificationUsage`. Kept apart, each had its
        // name looked up and held the answer as a derived property
        // alone, so `validateSatisfyRequirementUsageReference` had no
        // reference to ask about.
        //
        // `satisfy requirement conformance by that;` declares the
        // requirement and writes one name all the same, which is what
        // satisfies it and no requirement at all: only the name straight
        // after `satisfy` is the reference.
        let satisfies = self
            .model
            .kind(id)
            .is_a(ElementKind::SatisfyRequirementUsage);
        let operand = match satisfies {
            true => operand_after(node, SyntaxKind::SATISFY_KW),
            false => crate::syntax::adapter_target(node),
        };
        let Some(operand) = operand else {
            return;
        };
        self.refer_to(id, &operand, stats);
    }
    /// Look up the name `operand` writes from `id`, and keep what it
    /// names as the reference subsetting `id` owns.
    pub(crate) fn refer_to(
        &mut self,
        id: ElementId,
        operand: &SyntaxNode,
        stats: &mut ResolveStats,
    ) {
        let file = self.file_of(id);
        let segments = operand_segments(operand);
        let range = operand.text_range();
        match self.resolve_from(id, &segments) {
            Some(target) => {
                stats.resolved += 1;
                let name_range = crate::syntax::last_name_range(operand);
                self.record(
                    id,
                    file,
                    range,
                    name_range,
                    &operand_ranges(operand),
                    target,
                );
                // `event setSpeedMessage.sourceEvent;` is the event of that
                // message, not the library's `sourceEvent` of any message:
                // kept as the last feature alone, which message it belonged
                // to was nowhere in the model
                let steps = crate::syntax::operand_chain_steps(operand);
                self.reify_through(
                    id,
                    false,
                    SyntaxKind::REFERENCES,
                    (&segments, &steps),
                    target,
                );
            }
            None => self.record_miss(file, range, &segments, stats),
        }
    }
    /// The file an element is written in: its own, or that of the
    /// nearest owner the builder put on the text.
    pub(crate) fn file_of(&self, elem: ElementId) -> usize {
        std::iter::successors(Some(elem), |&at| self.model.owner(at))
            .find_map(|at| self.elem_file.get(&at).copied())
            .unwrap_or_default()
    }
    /// Look up the names a bracketed import filter is written with: the
    /// metadata each `@` asks about, and any other name in the condition.
    pub(crate) fn resolve_filter_names(
        &mut self,
        import: ElementId,
        filter: &SyntaxNode,
        stats: &mut ResolveStats,
    ) {
        let file = self.file_of(import);
        // `[@Safety]` writes the metadata it asks about, and `[(as T).x]`
        // the type it casts to, under the operator
        let asked_about = |it: &SyntaxNode| {
            it.ancestors()
                .skip(1)
                .find(|up| up.kind() != SyntaxKind::TYPE_REF)
                .is_some_and(|up| up.kind() == SyntaxKind::UNARY_EXPR)
        };
        for asked in filter
            .descendants()
            .filter(|it| it.kind() == SyntaxKind::QUALIFIED_NAME && asked_about(it))
        {
            let segments = name_segments(&asked);
            match self.resolve_from(import, &segments) {
                Some(target) => {
                    stats.resolved += 1;
                    let at = segment_ranges(&asked);
                    let range = asked.text_range();
                    self.record(import, file, range, last_name_range(&asked), &at, target);
                }
                None => self.record_miss(file, asked.text_range(), &segments, stats),
            }
        }
        for condition in filter.children() {
            self.resolve_expression(import, &condition, stats);
        }
        // `[(as T).level > 1]` reads `level` off what the member is cast
        // to: a bracketed condition is built into no expression, so the
        // chain is followed here, from the type the cast names
        let cast_to = |chain: &SyntaxNode| {
            let cast = chain
                .children()
                .next()
                .filter(|it| it.kind() == SyntaxKind::PAREN_EXPR)?
                .children()
                .next()
                .filter(|it| it.kind() == SyntaxKind::UNARY_EXPR)?;
            let ty = cast
                .descendants()
                .find(|it| it.kind() == SyntaxKind::QUALIFIED_NAME)?;
            let member = chain
                .children_with_tokens()
                .filter_map(|it| it.into_token())
                .filter(|it| matches!(it.kind(), SyntaxKind::IDENT | SyntaxKind::UNRESTRICTED_NAME))
                .last()?;
            Some((ty, member))
        };
        let casts: Vec<_> = filter
            .descendants()
            .filter(|it| it.kind() == SyntaxKind::PATH_EXPR)
            .filter_map(|chain| cast_to(&chain))
            .collect();
        // where the type does not resolve, that is reported above
        let resolved: Vec<_> = casts
            .into_iter()
            .filter_map(|(ty, member)| {
                Some((self.resolve_from(import, &name_segments(&ty))?, member))
            })
            .collect();
        for (ty, member) in resolved {
            let name = sysml_syntax::unquote(member.text());
            let range = member.text_range();
            match self.lookup(ty, &name, Reach::all(Access::External)) {
                Some(target) => {
                    stats.resolved += 1;
                    self.record(import, file, range, range, &[range], target);
                }
                None => self.record_miss(file, range, &[name], stats),
            }
        }
    }
    /// What `xs->f(...)` invokes, looked up where the expression is
    /// written: `select` and `collect` are the library's own, and any
    /// other name is a function in scope. Counted here rather than with
    /// the expression the builder made, since some expressions -- what
    /// a function returns -- are kept as text.
    fn resolve_arrows(&mut self, owner: ElementId, expr: &SyntaxNode, stats: &mut ResolveStats) {
        let file = self.file_of(owner);
        let arrows: Vec<SyntaxNode> = expr
            .descendants()
            .filter(|it| it.kind() == SyntaxKind::ARROW_EXPR)
            .filter(|arrow| !self.declared_in_a_body(file, arrow, expr))
            .collect();
        for arrow in arrows {
            let named = invoked_through_arrow(&arrow);
            let ranges: Vec<TextRange> = named.iter().map(|it| it.text_range()).collect();
            let (Some(&first), Some(&last)) = (ranges.first(), ranges.last()) else {
                continue;
            };
            let range = first.cover(last);
            let segments = spelled(&named);
            let found = match &segments[..] {
                [alone] if matches!(alone.as_str(), "select" | "collect") => {
                    self.named_globally(&format!("ControlFunctions::{alone}"))
                }
                _ => self.resolve_operand(owner, &segments),
            };
            match found {
                Some(target) => {
                    stats.resolved += 1;
                    self.record(owner, file, range, last, &ranges, target);
                }
                None => self.record_miss(file, range, &segments, stats),
            }
        }
    }
    /// Whether `chain` is written in a member of a body expression, within
    /// `expr`, that was built into an element: its names are read with
    /// that element, and reading them here as well recorded each twice.
    fn declared_in_a_body(&self, file: usize, chain: &SyntaxNode, expr: &SyntaxNode) -> bool {
        chain
            .ancestors()
            .take_while(|it| it != expr)
            .filter(|it| {
                it.parent()
                    .is_some_and(|parent| parent.kind() == SyntaxKind::BODY_EXPR)
            })
            .any(|member| {
                self.files[file]
                    .elements
                    .iter()
                    .any(|it| self.source.get(it) == Some(&member))
            })
    }
    /// The element a body expression around `chain`, within `expr`,
    /// declares under `first`, the first name of the chain: a parameter
    /// `{in x; ...}` or a member `{private attribute a = ...; ...}`.
    fn body_parameter(
        &self,
        file: usize,
        chain: &SyntaxNode,
        expr: &SyntaxNode,
        first: &str,
    ) -> Option<ElementId> {
        let declared = chain
            .ancestors()
            .take_while(|it| it != expr)
            .chain(std::iter::once(expr.clone()))
            .filter(|it| it.kind() == SyntaxKind::BODY_EXPR)
            .find_map(|body| {
                body.children().find(|it| {
                    it.kind() == SyntaxKind::USAGE
                        && it
                            .children()
                            .find(|part| part.kind() == SyntaxKind::NAME)
                            .and_then(|part| part.first_token())
                            .is_some_and(|name| sysml_syntax::unquote(name.text()) == first)
                })
            })?;
        self.files[file]
            .elements
            .iter()
            .copied()
            .find(|it| self.source.get(it) == Some(&declared))
    }
    /// Look up the names in what a control node asks and hands over,
    /// from where the node stands.
    pub(crate) fn resolve_asked(
        &mut self,
        owner: ElementId,
        node: &SyntaxNode,
        stats: &mut ResolveStats,
    ) {
        let inside = self.inside(owner);
        for written in crate::syntax::asked_expressions(node) {
            self.resolve_expression(inside, &written, stats);
        }
    }
    /// Where what a node is handed is looked up from: inside the node.
    ///
    /// A name is looked up from the namespace that owns the element it is
    /// written on, and what a control node asks or sends is not written on
    /// the node but on a parameter of it. So `action t send cmd via p { in
    /// cmd; }` sends the `cmd` it declares, and a transition's guard and
    /// effect see the `accepted` parameter, which answers to the name of
    /// what its trigger accepts: `accept s : Sig if s.ok do send s`.
    pub(crate) fn inside(&self, owner: ElementId) -> ElementId {
        self.model
            .owned(owner)
            .iter()
            .copied()
            .find(|&it| self.model.kind(it).is_a(ElementKind::Feature))
            .unwrap_or(owner)
    }
    /// The `FeatureReferenceExpression` an element's value was built
    /// into, where the model made one -- which it does exactly when the
    /// whole value is a name.
    /// The bounds of an element's multiplicity that were built from an
    /// expression, each with the text it was built from. A literal bound
    /// was built from no node of its own and names nothing.
    pub(crate) fn bounds_written_as_expressions(
        &self,
        elem: ElementId,
    ) -> Vec<(ElementId, SyntaxNode)> {
        let Some(range) = self
            .model
            .maybe(elem, "multiplicity")
            .and_then(Value::as_id)
        else {
            return Vec::new();
        };
        self.model
            .owned(range)
            .iter()
            .filter_map(|&bound| Some((bound, self.source.get(&bound)?.clone())))
            .collect()
    }
    pub(crate) fn reference_expression(&self, owner: ElementId) -> Option<ElementId> {
        let membership = self
            .model
            .owned(owner)
            .iter()
            .copied()
            .find(|&child| self.model.kind(child) == ElementKind::FeatureValue)?;
        let expression = self.model.maybe(membership, "value")?.as_id()?;
        (self.model.kind(expression) == ElementKind::FeatureReferenceExpression)
            .then_some(expression)
    }
    pub(crate) fn resolve_operand(
        &mut self,
        elem: ElementId,
        segments: &[String],
    ) -> Option<ElementId> {
        if !matches!(segments, [only] if only == "self" || only == "that") {
            return self.resolve_from(elem, segments);
        }
        // `self` and `that` are not looked up, so no qualified name was
        // walked to reach what they name.
        self.chain.clear();
        // ... unless the model declares one of its own where it is
        // written: `part def A { attribute that = 1; attribute b = that; }`
        // means the attribute, and was read as `A`, while at a package's
        // top level the same name resolved to nothing at all. The
        // library's own -- `Occurrence` redeclares `self` -- are what
        // `self` and `that` stand for already, and stay read that way.
        // Only as far out as the type the expression is in: that type
        // has a `self` of its own, inherited, which a declaration further
        // out does not shadow.
        let mut scopes: Vec<ElementId> = Vec::new();
        for scope in std::iter::successors(self.model.owner(elem), |&it| self.model.owner(it))
            .take_while(|&it| it != self.root)
        {
            scopes.push(scope);
            if self.model.kind(scope).is_a(ElementKind::Type) {
                break;
            }
        }
        let in_library = scopes
            .iter()
            .any(|&it| self.model.kind(it) == ElementKind::LibraryPackage);
        let declared =
            scopes
                .iter()
                .copied()
                .filter(|_| !in_library)
                .find_map(|scope| {
                    self.model.owned(scope).iter().copied().find(|&member| {
                        member != elem && self.model.name(member) == Some(&segments[0])
                    })
                });
        if declared.is_some() {
            return declared;
        }
        let mut scope = self.model.owner(elem);
        while let Some(current) = scope {
            if self.model.kind(current).is_a(ElementKind::Type) {
                return Some(current);
            }
            scope = self.model.owner(current);
        }
        None
    }
}

/// Whether a name in an expression stands for a value -- `= x`, `x + 1`,
/// `f(x)` -- rather than for what is invoked, a type asked about or an
/// element whose metadata is read.
fn names_a_value(name: &SyntaxNode) -> bool {
    use SyntaxKind::*;
    let Some(parent) = name.parent() else {
        return false;
    };
    match parent.kind() {
        VALUE | ARG_LIST | PAREN_EXPR => true,
        BINARY_EXPR => parent
            .children_with_tokens()
            .filter_map(|it| it.into_token())
            .find(|it| !it.kind().is_trivia())
            .is_some_and(|operator| {
                matches!(
                    operator.kind(),
                    PLUS | MINUS
                        | STAR
                        | SLASH
                        | EQ_EQ
                        | NOT_EQ
                        | LT
                        | LT_EQ
                        | GT
                        | GT_EQ
                        | AND_KW
                        | OR_KW
                        | XOR_KW
                        | IMPLIES_KW
                )
            }),
        _ => false,
    }
}

/// The names those tokens write.
fn spelled(tokens: &[SyntaxToken]) -> Vec<String> {
    tokens
        .iter()
        .map(|it| sysml_syntax::unquote(it.text()))
        .collect()
}
