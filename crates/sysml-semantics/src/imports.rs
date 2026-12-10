//! What an `import` brings into a namespace, and what an `alias` stands
//! for.
//!
//! `import A::B;` takes one member, `A::*` the namespace's own, `A::**`
//! those and everything nested below, and each may be filtered: `import
//! A::*[@Safety];` admits only what the condition holds of, which means
//! classifying every candidate before it is known whether the name is
//! there at all. A re-export chain is walked the same way, with a guard,
//! since a model may write a cycle.
//!
//! An alias is here because it is the same question asked of one name.

use std::collections::HashSet;

use sysml_model::{ElementId, ElementKind, Vis};
use sysml_syntax::{SyntaxKind, SyntaxNode};

use crate::lookup::Reach;
use crate::syntax::*;
use crate::{Access, ImportScope, ImportTarget, Workspace, MAX_ALIAS_NESTING};

/// What an operand of a filter condition comes to.
#[derive(PartialEq)]
enum Held {
    /// A literal, as it is written.
    Written(String),
    /// The element a name stands for: one of an enumeration's values.
    Element(ElementId),
    /// No value at all.
    Nothing,
}

/// What a comparison in a filter condition asks of its two sides.
fn comparison(operator: SyntaxKind) -> Option<fn(&Held, &Held) -> bool> {
    fn number(held: &Held) -> Option<f64> {
        match held {
            Held::Written(value) => value.parse().ok(),
            _ => None,
        }
    }
    fn ordered(left: &Held, right: &Held, holds: fn(&f64, &f64) -> bool) -> bool {
        number(left)
            .zip(number(right))
            .is_some_and(|(left, right)| holds(&left, &right))
    }
    fn same(left: &Held, right: &Held) -> bool {
        left == right || ordered(left, right, f64::eq)
    }
    Some(match operator {
        SyntaxKind::EQ_EQ | SyntaxKind::EQ_EQ_EQ => same,
        SyntaxKind::NOT_EQ | SyntaxKind::NOT_EQ_EQ => |left, right| !same(left, right),
        SyntaxKind::LT => |left, right| ordered(left, right, f64::lt),
        SyntaxKind::LT_EQ => |left, right| ordered(left, right, f64::le),
        SyntaxKind::GT => |left, right| ordered(left, right, f64::gt),
        SyntaxKind::GT_EQ => |left, right| ordered(left, right, f64::ge),
        _ => return None,
    })
}

impl Workspace {
    /// All references resolving to `target`.
    /// Whether `elem` is an `alias X for Y;`. A name reached through one
    /// resolves to what it stands for, so nothing records that the alias
    /// was the way in -- which is why renaming one cannot be offered.
    pub fn is_alias(&self, elem: ElementId) -> bool {
        self.source
            .get(&elem)
            .is_some_and(|node| node.kind() == SyntaxKind::ALIAS)
    }
    /// What an `alias X for Y;` stands for, once it has been resolved.
    ///
    /// Read back off the model rather than out of the resolver's
    /// memory, so it costs nothing and answers for a workspace that is
    /// only being read. A model written out carries the alias as an
    /// element of its own, and an alias that says nothing about what it
    /// names is a name given to nothing.
    pub fn alias_target(&self, alias: ElementId) -> Option<ElementId> {
        self.model.member_element(alias)
    }
    /// What one import element resolved to: the member a
    /// `import A::B;` names, or the namespace whose members a
    /// `import A::*;` or `import A::**;` exposes.
    pub fn import_of(&mut self, import: ElementId) -> Option<ElementId> {
        self.import_target(import).map(|target| target.target)
    }
    /// The names of the alias `import A::Alias;` names.
    fn alias_names(&mut self, import: ElementId, path: &[String], leaf: &str) -> Vec<String> {
        let ns = match path {
            [_] | [] => self.model.owner(import),
            [path @ .., _] => self.resolve_from(import, path),
        };
        let Some(ns) = ns else {
            return Vec::new();
        };
        self.members_named(ns, leaf)
            .into_iter()
            .find(|&it| self.model.kind(it) == ElementKind::Membership)
            .map(|alias| self.member_names(alias))
            .unwrap_or_default()
    }
    /// The membership a member import names, where that is an alias: `import
    /// D::Car;` with `alias Car for Vehicle;` in `D` imports the alias, and
    /// reaches `Vehicle` only through it. [`import_of`](Self::import_of)
    /// answers with `Vehicle`, which is what a name imported this way
    /// resolves to, and which would say the import named `Vehicle`.
    pub fn imported_alias(&mut self, import: ElementId) -> Option<ElementId> {
        let imp = self.import_target(import)?;
        let leaf = imp.leaf?;
        let node = self.source.get(&import)?.clone();
        let qname = node
            .children()
            .find(|c| c.kind() == SyntaxKind::QUALIFIED_NAME)?;
        let segments = name_segments(&qname);
        let (_, path) = segments.split_last()?;
        let ns = match path {
            [] => self.model.owner(import)?,
            _ => self.resolve_from(import, path)?,
        };
        self.model.owned(ns).iter().copied().find(|&member| {
            self.model.kind(member) == ElementKind::Membership
                && self.model.name(member) == Some(leaf.as_str())
        })
    }
    /// The members the imports of `ns` bring into it, resolved and
    /// visibility-filtered, in import order: what the standard's derived
    /// `importedMembership` reaches beyond the owned members.
    ///
    /// A member import contributes the member; a namespace import the target's
    /// visible members (all of them under `import all`); a recursive import
    /// those of every namespace below the target as well.
    pub fn imported_members(&mut self, ns: ElementId) -> Vec<ElementId> {
        let mut out = Vec::new();
        let mut seen: HashSet<ElementId> = self.model.owned(ns).iter().copied().collect();
        let mut walked = HashSet::from([ns]);
        self.imported_into(ns, Access::Internal, &mut out, &mut seen, &mut walked);
        out
    }
    /// The members the imports of `ns` give a type that specializes it:
    /// what its public and protected imports bring in, and not what it
    /// imports privately (`nonPrivateMemberships`).
    pub fn inheritable_imported_members(&mut self, ns: ElementId) -> Vec<ElementId> {
        let mut out = Vec::new();
        let mut seen: HashSet<ElementId> = self.model.owned(ns).iter().copied().collect();
        let mut walked = HashSet::from([ns]);
        self.imported_into(ns, Access::Inherited, &mut out, &mut seen, &mut walked);
        out
    }
    /// What the imports of `ns` that `access` can see bring in, appended
    /// to `out`: all of them from inside `ns`, its public ones from
    /// outside, which is what `visibleMemberships` re-exports.
    fn imported_into(
        &mut self,
        ns: ElementId,
        access: Access,
        out: &mut Vec<ElementId>,
        seen: &mut HashSet<ElementId>,
        walked: &mut HashSet<ElementId>,
    ) {
        for import in self.imports_of(ns) {
            let shown = match access {
                Access::Internal => true,
                Access::Inherited => self.visibility(import) != Vis::Private,
                Access::External => self.visibility(import) == Vis::Public,
            };
            if !shown {
                continue;
            }
            let Some(imp) = self.import_target(import) else {
                continue;
            };
            let access = if imp.all {
                Access::Internal
            } else {
                Access::External
            };
            if imp.scope.brings_the_member()
                && self.admits(imp.target, &imp.filters)
                && seen.insert(imp.target)
            {
                out.push(imp.target);
            }
            if imp.scope.brings_its_members() {
                let mut from = vec![imp.target];
                if imp.scope.reaches_below() {
                    from.extend(
                        self.nested_visible(imp.target, access)
                            .into_iter()
                            .filter(|&below| self.model.kind(below).is_a(ElementKind::Namespace)),
                    );
                }
                for target in from {
                    self.visible_members_into(target, access, &imp.filters, out, seen);
                    // and what that namespace's own public imports bring
                    // it: `import Q::*` reaches the `Engine` that `Q`
                    // has through `public import Lib::*`, as a name
                    // written there resolves to
                    if walked.insert(target) {
                        let mut further = Vec::new();
                        self.imported_into(target, Access::External, &mut further, seen, walked);
                        out.extend(
                            further
                                .into_iter()
                                .filter(|&it| self.admits(it, &imp.filters)),
                        );
                    }
                }
            }
        }
    }
    /// Append the members of `ns` that `access` can see, each once.
    fn visible_members_into(
        &mut self,
        ns: ElementId,
        access: Access,
        filters: &[(SyntaxNode, ElementId)],
        out: &mut Vec<ElementId>,
        seen: &mut HashSet<ElementId>,
    ) {
        for child in self.model.owned(ns).to_vec() {
            if self.model.kind(child).is_a(ElementKind::Import)
                || self.model.kind(child).is_a(ElementKind::Relationship)
            {
                continue;
            }
            if self.visible(child, access) && self.admits(child, filters) && seen.insert(child) {
                out.push(child);
            }
        }
    }
    pub(crate) fn imports_of(&self, ns: ElementId) -> Vec<ElementId> {
        self.model
            .owned(ns)
            .iter()
            .copied()
            .filter(|c| self.model.kind(*c).is_a(ElementKind::Import))
            .collect()
    }
    /// The filter conditions an import has to satisfy, each with the element
    /// the names in it are resolved from.
    ///
    /// The language writes them in two places -- `import A::*[@Safety];` and
    /// `filter @Safety;` beside it -- and means the same by both: the grammar
    /// makes the bracketed form a `FilterPackage` owning the import, so either
    /// way the conditions belong to the namespace the names arrive in. Only
    /// the second is an element of the model, which is why both are read off
    /// the syntax here.
    fn filters_of(&self, import: ElementId) -> Vec<(SyntaxNode, ElementId)> {
        let mut out = Vec::new();
        let condition_of = |node: &SyntaxNode, at: ElementId, out: &mut Vec<_>| {
            if let Some(written) = node.children().find(|it| it.kind() != SyntaxKind::BODY) {
                out.push((written, at));
            }
        };
        let bracketed = self
            .source
            .get(&import)
            .into_iter()
            .flat_map(|node| node.children())
            .filter(|it| it.kind() == SyntaxKind::FILTER);
        for filter in bracketed {
            condition_of(&filter, import, &mut out);
        }
        let beside = self
            .model
            .owner(import)
            .map(|ns| self.model.owned(ns).to_vec())
            .unwrap_or_default();
        for member in beside {
            if !self
                .model
                .kind(member)
                .is_a(ElementKind::ElementFilterMembership)
            {
                continue;
            }
            if let Some(node) = self.source.get(&member) {
                condition_of(&node.clone(), member, &mut out);
            }
        }
        out
    }
    /// Whether an import may bring `member` in.
    ///
    /// "A Membership shall be imported into the Package if and only if every
    /// filterCondition evaluates to true either with no target Element, or
    /// with any MetadataFeature of the memberElement of the Membership as the
    /// target Element" (KerML 8.4.4.14).
    ///
    /// A condition past what is evaluated here answers yes: a filter says
    /// which of the names already there to keep, so one that is not understood
    /// must not leave a name the model declares resolving to nothing.
    ///
    /// A condition asked again while it is being answered -- `@Safety`
    /// where the only `Safety` there is would come in through this same
    /// filtered import -- answers no. A name found only by supposing the
    /// filter admits it is not found; without this, each round started
    /// a fresh lookup with a fresh guard, and the search, branching at
    /// every level down to the depth limit, never came back. The answer
    /// is the recursion's and not the model's, so it is counted the way
    /// the import guards count theirs, and nothing failed under it is
    /// cached.
    pub(crate) fn admits(
        &mut self,
        member: ElementId,
        filters: &[(SyntaxNode, ElementId)],
    ) -> bool {
        filters.iter().all(|(condition, at)| {
            if self.filtering.contains(condition) {
                self.blocked += 1;
                return false;
            }
            self.filtering.push(condition.clone());
            let holds = self.condition_holds(condition, member, *at);
            self.filtering.pop();
            holds != Some(false)
        })
    }
    /// What one filter condition comes to for one candidate member, or
    /// `None` where the condition reaches past the operators that can be
    /// answered from the model alone.
    fn condition_holds(
        &mut self,
        condition: &SyntaxNode,
        member: ElementId,
        at: ElementId,
    ) -> Option<bool> {
        let operator = condition
            .children_with_tokens()
            .filter_map(|part| part.into_token())
            .map(|token| token.kind())
            .find(|kind| !kind.is_trivia());
        let mut operands = condition
            .children()
            .filter(|child| child.kind() != SyntaxKind::QUALIFIED_NAME);
        match condition.kind() {
            // `(@A)` is the condition inside it; `(@A, @B)` is a
            // sequence, which is no condition at all, and reading its
            // first element alone made it filter by `@A`
            SyntaxKind::PAREN_EXPR => match (operands.next(), operands.next()) {
                (Some(inner), None) => self.condition_holds(&inner, member, at),
                _ => None,
            },
            // `@Safety` asks what the member is annotated with, and it
            // is the whole of what the published models filter by.
            SyntaxKind::UNARY_EXPR if operator == Some(SyntaxKind::AT) => {
                let name = condition
                    .children()
                    .find(|child| child.kind() == SyntaxKind::QUALIFIED_NAME)?;
                let wanted = self.resolve_from(at, &name_segments(&name))?;
                Some(self.classified_by(member, wanted))
            }
            SyntaxKind::UNARY_EXPR if operator == Some(SyntaxKind::NOT_KW) => {
                let inner = operands.next()?;
                Some(!self.condition_holds(&inner, member, at)?)
            }
            // `[true]` and `[false]` say outright whether anything passes
            SyntaxKind::LITERAL => match operator? {
                SyntaxKind::TRUE_KW => Some(true),
                SyntaxKind::FALSE_KW => Some(false),
                _ => None,
            },
            SyntaxKind::BINARY_EXPR => {
                // The operator is read before the operands because one
                // this cannot answer settles the condition whatever they
                // are.
                let operator = operator?;
                if let Some(holds) = comparison(operator) {
                    let (left, right) = (operands.next()?, operands.next()?);
                    let left = self.held(&left, member, at)?;
                    let right = self.held(&right, member, at)?;
                    return Some(holds(&left, &right));
                }
                if !matches!(
                    operator,
                    SyntaxKind::AND_KW
                        | SyntaxKind::AMP
                        | SyntaxKind::OR_KW
                        | SyntaxKind::PIPE
                        | SyntaxKind::XOR_KW
                ) {
                    return None;
                }
                let left = operands.next()?;
                let right = operands.next()?;
                let left = self.condition_holds(&left, member, at);
                let right = self.condition_holds(&right, member, at);
                // A side that cannot be answered leaves the condition
                // unanswered unless the other side settles it on its own:
                // `@Safety and x == 1` does not hold for a member that is
                // not annotated, whatever `x == 1` is. Answered as
                // unknown instead, the whole filter fell away and admitted
                // everything.
                match operator {
                    SyntaxKind::AND_KW | SyntaxKind::AMP => match (left, right) {
                        (Some(false), _) | (_, Some(false)) => Some(false),
                        (Some(true), Some(true)) => Some(true),
                        _ => None,
                    },
                    SyntaxKind::OR_KW | SyntaxKind::PIPE => match (left, right) {
                        (Some(true), _) | (_, Some(true)) => Some(true),
                        (Some(false), Some(false)) => Some(false),
                        _ => None,
                    },
                    _ => Some(left? != right?),
                }
            }
            // `S::isMandatory` and `(as S).isMandatory` ask what the
            // annotation says: "evaluates to true", and what says nothing
            // is not true
            SyntaxKind::NAME_REF | SyntaxKind::PATH_EXPR => {
                match self.held(condition, member, at)? {
                    Held::Written(value) => Some(value == "true"),
                    Held::Nothing => Some(false),
                    Held::Element(_) => None,
                }
            }
            _ => None,
        }
    }
    /// What an operand of a filter condition comes to for one candidate
    /// member, or `None` where that takes more than the model alone.
    fn held(&mut self, expr: &SyntaxNode, member: ElementId, at: ElementId) -> Option<Held> {
        match expr.kind() {
            SyntaxKind::LITERAL => Some(Held::Written(expr.text().to_string().trim().to_string())),
            SyntaxKind::PAREN_EXPR => {
                let mut inside = expr.children();
                match (inside.next(), inside.next()) {
                    (Some(inner), None) => self.held(&inner, member, at),
                    _ => None,
                }
            }
            SyntaxKind::NAME_REF => {
                let named = self.resolve_from(at, &operand_segments(expr))?;
                let owner = self.model.owner(named)?;
                if !self.model.kind(owner).is_a(ElementKind::Metaclass)
                    && self.model.kind(owner) != ElementKind::MetadataDefinition
                {
                    return Some(Held::Element(named));
                }
                let name = self.model.name(named)?.to_string();
                self.annotated(member, owner, &name)
            }
            // `(as S).isMandatory`
            SyntaxKind::PATH_EXPR => {
                let cast = expr.children().next()?;
                let cast = match cast.kind() {
                    SyntaxKind::PAREN_EXPR => cast.children().next()?,
                    _ => cast,
                };
                let casts = cast.kind() == SyntaxKind::UNARY_EXPR
                    && cast
                        .children_with_tokens()
                        .any(|it| it.kind() == SyntaxKind::AS_KW);
                let mut steps = expr
                    .children_with_tokens()
                    .filter_map(|it| it.into_token())
                    .filter(|it| {
                        matches!(it.kind(), SyntaxKind::IDENT | SyntaxKind::UNRESTRICTED_NAME)
                    });
                let (Some(step), None, true) = (steps.next(), steps.next(), casts) else {
                    return None;
                };
                let ty = cast
                    .descendants()
                    .find(|it| it.kind() == SyntaxKind::QUALIFIED_NAME)?;
                let ty = self.resolve_from(at, &name_segments(&ty))?;
                self.annotated(member, ty, &sysml_syntax::unquote(step.text()))
            }
            _ => None,
        }
    }
    /// The value the feature `name` of the metadata `ty` is given by what
    /// annotates `member`: where the annotation is written, or else where
    /// the metadata is defined.
    fn annotated(&mut self, member: ElementId, ty: ElementId, name: &str) -> Option<Held> {
        // what the abstract syntax says of an element -- `Element::name`,
        // `Type::isAbstract` -- no annotation holds
        if self.in_reflective_model(ty) {
            return None;
        }
        for child in self.model.owned(member).to_vec() {
            if !self.model.kind(child).is_a(ElementKind::MetadataFeature)
                || !self.reaches(child, ty)
            {
                continue;
            }
            let slot = self.lookup(child, name, Reach::all(Access::Internal))?;
            let node = self.source.get(&slot).cloned()?;
            let Some(value) = node
                .children()
                .find(|it| it.kind() == SyntaxKind::VALUE)
                .and_then(|clause| clause.children().next())
            else {
                return Some(Held::Nothing);
            };
            return match value.kind() {
                SyntaxKind::LITERAL => {
                    Some(Held::Written(value.text().to_string().trim().to_string()))
                }
                SyntaxKind::NAME_REF => self
                    .resolve_from(slot, &operand_segments(&value))
                    .map(Held::Element),
                _ => None,
            };
        }
        Some(Held::Nothing)
    }
    /// Is `member` classified by `wanted`?
    ///
    /// Two ways it can be. What has been said about it: `@Safety;` inside a
    /// body and `#Safety` in front of a declaration both leave a metadata
    /// feature typed by the definition they name. And what it *is*: the
    /// standard libraries carry a reflective model of the abstract syntax --
    /// `metaclass Structure specializes Class` -- so `@Structure` filters by
    /// the metaclass rather than by any annotation. The corpus writes both, in
    /// one file.
    fn classified_by(&mut self, member: ElementId, wanted: ElementId) -> bool {
        for child in self.model.owned(member).to_vec() {
            if !self.model.kind(child).is_a(ElementKind::MetadataFeature) {
                continue;
            }
            if self.reaches(child, wanted) {
                return true;
            }
        }
        // Only the reflective model's own definitions say what an element
        // is. A model's `metadata def Step;` is a keyword of its own that
        // happens to share a metaclass's name; read by that name, `[@Step]`
        // admitted every step in the package, annotated or not.
        let names_a_metaclass = matches!(
            self.model.kind(wanted),
            ElementKind::Metaclass | ElementKind::MetadataDefinition
        ) && self.in_reflective_model(wanted);
        names_a_metaclass
            && self
                .model
                .name(wanted)
                .and_then(ElementKind::from_name)
                .is_some_and(|kind| self.model.kind(member).is_a(kind))
    }
    /// Is `elem` declared in the standard library's reflective model of
    /// the abstract syntax -- the `KerML` and `SysML` library packages,
    /// where `metaclass Structure` and `metadata def PartUsage` stand for
    /// the metaclasses of those names?
    fn in_reflective_model(&self, elem: ElementId) -> bool {
        // the element under the root that `elem` is, or is inside
        std::iter::successors(Some(elem), |&at| self.model.owner(at))
            .find(|&at| self.model.owner(at) == Some(self.root))
            .is_some_and(|top| {
                self.model.kind(top).is_a(ElementKind::LibraryPackage)
                    && matches!(self.model.name(top), Some("KerML" | "SysML"))
            })
    }
    pub(crate) fn import_target(&mut self, import: ElementId) -> Option<ImportTarget> {
        if let Some(cached) = self.imports.get(&import) {
            return cached.clone();
        }
        if !self.in_progress.insert(import) {
            if self.resolving.last() != Some(&import) {
                self.blocked += 1;
            }
            return None; // import cycle
        }
        self.resolving.push(import);
        self.lookups += 1;
        let cut = self.blocked;
        let result = (|| {
            // `import A::*[@Safety];` imports the filter package it owns,
            // and that package imports `A::*` -- the import the text was
            // written for
            let Some(node) = self.source.get(&import).cloned() else {
                let package = self
                    .model
                    .owned(import)
                    .iter()
                    .copied()
                    .find(|&it| self.model.kind(it).is_a(ElementKind::Package))?;
                return Some(ImportTarget {
                    target: package,
                    scope: ImportScope::Members,
                    leaf: None,
                    also: Vec::new(),
                    all: self.model.flag(import, "isImportAll"),
                    filters: Vec::new(),
                });
            };
            let qname = node
                .children()
                .find(|c| c.kind() == SyntaxKind::QUALIFIED_NAME)?;
            let mut segments = name_segments(&qname);
            let scope = match segments.last().map(String::as_str) {
                Some("**") => {
                    segments.pop();
                    if segments.last().map(String::as_str) == Some("*") {
                        segments.pop();
                        ImportScope::Recursive
                    } else {
                        ImportScope::RecursiveMember
                    }
                }
                Some("*") => {
                    segments.pop();
                    ImportScope::Members
                }
                _ => ImportScope::Member,
            };
            // `expose P::*;` writes no `all` and means it: "An Expose
            // always imports all Elements, regardless of visibility
            // (isImportAll = true)". A view shows what it is pointed
            // at, and what a package keeps to itself is still part of
            // what it is.
            let all = node.kind() == SyntaxKind::EXPOSE
                || node
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .any(|t| t.kind() == SyntaxKind::ALL_KW);
            let target = self.resolve_from(import, &segments)?;
            let leaf = if scope.brings_the_member() {
                segments.last().cloned()
            } else {
                None
            };
            let also = match &leaf {
                Some(leaf) if !self.member_name_matches(target, leaf) => {
                    self.alias_names(import, &segments, leaf)
                }
                _ => Vec::new(),
            };
            Some(ImportTarget {
                target,
                scope,
                leaf,
                also,
                all,
                filters: self.filters_of(import),
            })
        })();
        self.resolving.pop();
        self.in_progress.remove(&import);
        // Resolving one import can ask for another -- `import A::B;` then `import
        // B::c;` -- and the guard above answers `None` for whichever is already
        // under way. That `None` says nothing about the import, so remembering it
        // would leave it dead for the session. Every other failure is the real
        // answer and must be remembered: re-searching every scope per reference
        // costs seconds on a forty-line file.
        self.imports.insert(import, result.clone());
        if result.is_none() && self.blocked != cut {
            self.provisional.insert(import);
        }
        result
    }
    pub(crate) fn resolve_alias(&mut self, alias: ElementId) -> Option<ElementId> {
        if let Some(cached) = self.aliases.get(&alias) {
            return *cached;
        }
        if self.alias_nesting >= MAX_ALIAS_NESTING {
            // Too deep to go on here: the alias is worked out later, from
            // the outermost one, and every answer that waited on it is
            // held back until then.
            if self.deferred_alias.is_none() {
                self.deferred_alias = Some(alias);
                self.deferred_waiting = self
                    .resolving
                    .iter()
                    .copied()
                    .filter(|&it| self.model.kind(it) == ElementKind::Membership)
                    .collect();
            }
            self.blocked += 1;
            return None;
        }
        if self.alias_nesting > 0 {
            return self.resolve_alias_once(alias);
        }
        // The outermost alias. Where one deep inside it was set aside, that
        // one is worked out first -- itself perhaps setting aside one
        // deeper still -- and then the one that waited on it again, so a
        // chain of any length resolves a bounded stretch at a time.
        let mut pending = vec![alias];
        let mut waiting = HashSet::new();
        while let Some(&next) = pending.last() {
            self.deferred_alias = None;
            self.resolve_alias_once(next);
            let Some(deeper) = self.deferred_alias.take() else {
                pending.pop();
                continue;
            };
            waiting.extend(std::mem::take(&mut self.deferred_waiting));
            // What waited on `deeper` is worked out again once it is
            // known, so the answers given in its absence are dropped.
            for id in std::mem::take(&mut self.provisional) {
                self.imports.remove(&id);
                self.aliases.remove(&id);
                self.supertypes.remove(&id);
                self.semantic_bases.remove(&id);
                self.redefined.remove(&id);
            }
            if waiting.contains(&deeper) || pending.contains(&deeper) {
                // Each alias waiting here leads to the next, and the last
                // leads back to one already waiting: a cycle, `alias A for
                // B; alias B for A;` written long, and nothing on it or
                // leading into it names anything. Every link is told so at
                // once; left to be found again from each of them, a long
                // ring was walked once per link.
                for id in pending.drain(..).chain(waiting.drain()) {
                    self.aliases.insert(id, None);
                }
                break;
            }
            pending.push(deeper);
        }
        self.aliases.get(&alias).copied().flatten()
    }
    /// One alias, worked out where it stands; a caller has already asked
    /// the cache, and an alias set aside is never put in it.
    fn resolve_alias_once(&mut self, alias: ElementId) -> Option<ElementId> {
        if !self.in_progress.insert(alias) {
            if self.resolving.last() != Some(&alias) {
                self.blocked += 1;
            }
            return None;
        }
        self.resolving.push(alias);
        self.lookups += 1;
        self.alias_nesting += 1;
        let cut = self.blocked;
        let set_aside = self.deferred_alias;
        let result = (|| {
            let node = self.source.get(&alias)?.clone();
            let qname = node
                .children()
                .find(|c| c.kind() == SyntaxKind::QUALIFIED_NAME)?;
            let segments = name_segments(&qname);
            self.resolve_from(alias, &segments)
        })();
        self.alias_nesting -= 1;
        self.resolving.pop();
        self.in_progress.remove(&alias);
        self.aliases.insert(alias, result);
        // An alias set aside below this one may be what the name meant,
        // and the lookup carried on past it to whatever else answers to
        // the name: an answer found that way is held back too.
        let waited = self.deferred_alias != set_aside;
        if (result.is_none() || waited) && self.blocked != cut {
            self.provisional.insert(alias);
        }
        result
    }
}
