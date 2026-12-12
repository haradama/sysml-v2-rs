//! Turning a resolved name into the relationship the model keeps.
//!
//! `part eng : Engine;` writes a typing, and the model holds it as an
//! owned `FeatureTyping` whose `type` is the element `Engine` resolved to.
//! Every declaration clause works that way, and so do the statements that
//! write their ends as plain names: `connect a to b`, `bind x = y`, `first
//! a then b`, `satisfy r by p`, `allocate one to other`.
//!
//! What is hard is not the reification but the ends: which operands are
//! ends at all, which the notation left for the neighbour to supply, and
//! what an end reached through a chain participates in.

use sysml_model::{ElementId, ElementKind, Value};
use sysml_syntax::{Dialect, SyntaxKind, SyntaxNode, TextRange, TextSize};

use crate::syntax::*;
use crate::{Reached, Reference, ResolveStats, Workspace};

impl Workspace {
    /// Resolve the metadata definition an `@name { ... }` usage is typed
    /// by, and reify the typing so the settings inside the body resolve
    /// against the definition's attributes.
    pub(crate) fn resolve_metadata_typing(
        &mut self,
        usage: ElementId,
        node: &SyntaxNode,
        stats: &mut ResolveStats,
    ) {
        let Some(target) = metadata_target(node) else {
            return;
        };
        match self.resolve_written(usage, &target.segments, true, Some(ElementKind::Type)) {
            Some(def) => {
                stats.resolved += 1;
                self.references.push(Reference {
                    file: self.file_of(usage),
                    range: target.range,
                    name_range: target.name_range,
                    target: def,
                    from: usage,
                });
                self.reify_through(
                    usage,
                    false,
                    SyntaxKind::TYPING,
                    (&target.segments, &target.chain),
                    def,
                );
            }
            None => {
                self.record_miss(self.file_of(usage), target.range, &target.segments, stats);
            }
        }
    }
    /// Put an element of `kind` with `props` under `owner`, taking the one an
    /// earlier pass made rather than making a second.
    ///
    /// Resolving the same file again is a thing callers do, and it does the
    /// same work over: made afresh each time, a feature would come to hold its
    /// type twice and everything reading the model would see it twice. What
    /// this pass has already taken is passed over, so `connect a to a`, which
    /// really does write one end twice, still gets two.
    pub(crate) fn reified(
        &mut self,
        owner: ElementId,
        kind: ElementKind,
        props: &[(&str, Value)],
    ) -> ElementId {
        let already = self.model.owned(owner).iter().copied().find(|&child| {
            self.model.kind(child) == kind
                && !self.claimed.contains(&child)
                && props
                    .iter()
                    .all(|(prop, value)| self.model.maybe(child, prop) == Some(value))
        });
        let made = match already {
            Some(child) => child,
            None => {
                let child = self.model.create(kind);
                self.model.add_owned(owner, child);
                for (prop, value) in props {
                    self.try_set(child, prop, value.clone());
                }
                child
            }
        };
        self.claimed.insert(made);
        made
    }
    /// What `elem` declares, for [`relationship_for`]: a definition is a
    /// classifier unless it is KerML's `type`.
    fn declares(&self, elem: ElementId, is_definition: bool) -> Declares {
        match (
            is_definition,
            self.model.kind(elem).is_a(ElementKind::Classifier),
        ) {
            (false, _) => Declares::Feature,
            (true, true) => Declares::Classifier,
            (true, false) => Declares::Type,
        }
    }
    /// Create the relationship element for one resolved target.
    pub(crate) fn reify(
        &mut self,
        elem: ElementId,
        is_definition: bool,
        part: SyntaxKind,
        target: ElementId,
    ) -> ElementId {
        // `port pt : ~PD;` types the port by the conjugate `PD`
        // owns, and the grammar writes that typing as a metaclass of
        // its own: `ConjugatedPortTyping : ConjugatedPortTyping = '~'
        // originalPortDefinition = ~[QualifiedName]`. It is a typing
        // still, and its `conjugatedPortDefinition` is its `type` by
        // another name -- the metamodel redefines the one as the
        // other -- so both are kept, and whatever reads the type of a
        // typing reads this one too.
        let (kind, source_prop, target_prop) =
            relationship_for(part, self.declares(elem, is_definition));
        if kind == ElementKind::FeatureTyping
            && self.model.kind(target) == ElementKind::ConjugatedPortDefinition
        {
            return self.reified(
                elem,
                ElementKind::ConjugatedPortTyping,
                &[
                    ("typedFeature", Value::Ref(elem)),
                    ("type", Value::Ref(target)),
                    ("conjugatedPortDefinition", Value::Ref(target)),
                ],
            );
        }
        self.reified(
            elem,
            kind,
            &[
                (source_prop, Value::Ref(elem)),
                (target_prop, Value::Ref(target)),
            ],
        )
    }
    /// What a dotted operand names: the chain, not the feature at the end.
    ///
    /// The published abstract syntax stands a `Feature` of its own for it,
    /// carrying each step as a `FeatureChaining` -- `Occurrences.kermlx` does
    /// exactly that -- because `b.f` is `f` of that `b` and not `f` wherever
    /// it is found. What features it is read off the chain, which is what
    /// makes the two ends of such a relationship differ at all.
    ///
    /// A single name is no chain: that is the feature the name reached.
    /// `owner` is the relationship the operand is an end of, which owns the
    /// chain as its `ownedRelatedElement` and is where the steps are looked
    /// up from.
    pub(crate) fn chained(
        &mut self,
        owner: ElementId,
        segments: &[String],
        steps: &[usize],
        target: ElementId,
    ) -> ElementId {
        if steps.len() < 2 {
            return target;
        }
        let chain = self.chain_steps(owner, SyntaxKind::SUBSETTING, segments, steps);
        self.chain_feature(owner, chain)
    }
    /// The relationship a declaration clause writes, where what it names is
    /// written as a chain: `feature sub subsets f.x;`, `crosses b.c1`.
    ///
    /// The relationship comes first and the chain is its own. Made ahead of
    /// it, as `chained` once made it, the chain `Feature` was owned
    /// by the declaring feature through a `FeatureMembership` -- so `sub` came
    /// to have a feature named `x` among its `ownedFeature`s, which nothing
    /// wrote -- and the relationship held a feature it did not own. The
    /// grammar has the operand as `ownedRelatedElement += FeatureChain`, and
    /// each step under it a `FeatureChaining`, as `chains f.x` writes.
    pub(crate) fn reify_through(
        &mut self,
        elem: ElementId,
        is_definition: bool,
        part: SyntaxKind,
        written: (&[String], &[usize]),
        target: ElementId,
    ) -> ElementId {
        let (segments, steps) = written;
        if steps.len() < 2 {
            return self.reify(elem, is_definition, part, target);
        }
        // the steps are named from where the declaration is, not from
        // inside the relationship that will hold them
        let chain = self.chain_steps(elem, part, segments, steps);
        let relationship = relationship_for(part, self.declares(elem, is_definition));
        self.refers_through_chain(elem, relationship, chain)
    }
    /// [`Workspace::reify_through`], of a chain already resolved: the
    /// relationship `elem` owns, and the chain it owns in turn.
    fn refers_through_chain(
        &mut self,
        elem: ElementId,
        relationship: (ElementKind, &'static str, &'static str),
        chain: Vec<ElementId>,
    ) -> ElementId {
        let (kind, source_prop, target_prop) = relationship;
        // the one an earlier pass made, as `reified` takes it:
        // the same declaring end, and a chain of its own through the same
        // steps
        let already = self.model.owned(elem).iter().copied().find(|&child| {
            self.model.kind(child) == kind
                && !self.claimed.contains(&child)
                && self.model.maybe(child, source_prop) == Some(&Value::Ref(elem))
                && self
                    .model
                    .maybe(child, target_prop)
                    .and_then(Value::as_id)
                    .is_some_and(|feature| {
                        self.model.owner(feature) == Some(child)
                            && self.model.chaining_feature(feature) == chain.as_slice()
                    })
        });
        let relationship = match already {
            Some(child) => child,
            None => {
                let child = self.model.create(kind);
                self.model.add_owned(elem, child);
                self.try_set(child, source_prop, Value::Ref(elem));
                child
            }
        };
        self.claimed.insert(relationship);
        let feature = self.chain_feature(relationship, chain);
        self.try_set(relationship, target_prop, Value::Ref(feature));
        relationship
    }
    /// What each step of a dotted operand resolved to, from `scope`, where
    /// the operand stands in a clause of the kind `part`.
    fn chain_steps(
        &mut self,
        scope: ElementId,
        part: SyntaxKind,
        segments: &[String],
        steps: &[usize],
    ) -> Vec<ElementId> {
        // the whole path already resolved, so every prefix of it does too
        steps
            .iter()
            .filter_map(|&depth| self.resolve_clause(scope, part, &segments[..depth], true, None))
            .collect()
    }
    /// Stand the `Feature` a chain is under `holder`, with a
    /// `FeatureChaining` for each step.
    ///
    /// `chainingFeature` is derived -- "the chainingFeatures of its
    /// ownedFeatureChainings" -- and kept as well, since that is where
    /// everything reading a chain looks.
    fn chain_feature(&mut self, holder: ElementId, chain: Vec<ElementId>) -> ElementId {
        let feature = self.reified(
            holder,
            ElementKind::Feature,
            &[("chainingFeature", Value::RefList(chain.clone()))],
        );
        self.chainings(feature, chain);
        feature
    }
    /// Give `feature` a `FeatureChaining` for each step of `chain`, which
    /// it owns: `ownedFeatureChaining` is what `chainingFeature` is derived
    /// from. Taken again on a later pass rather than made twice.
    pub(crate) fn chainings(&mut self, feature: ElementId, chain: Vec<ElementId>) {
        for step in chain {
            self.reified(
                feature,
                ElementKind::FeatureChaining,
                &[
                    ("featureChained", Value::Ref(feature)),
                    ("chainingFeature", Value::Ref(step)),
                ],
            );
        }
    }
    /// The two types a relationship written as its own statement relates.
    ///
    /// `feature g :> f;` reifies a `Subsetting` under `g` and gives it both
    /// ends from the declaration it hangs off. `subset g subsets f;` says the
    /// same with no declaration to hang off: the `Subsetting` is what was
    /// written, and it reaches the model with neither end until the name
    /// before the clause and the name inside it are read here.
    /// Resolve one operand a statement wrote and keep what it landed on under
    /// `property`, or record that it landed on nothing of the kind that
    /// property holds.
    pub(crate) fn resolve_operand_into(
        &mut self,
        id: ElementId,
        operand: &SyntaxNode,
        (property, expected): (&str, ElementKind),
        stats: &mut ResolveStats,
        chains: bool,
    ) {
        let file = self.file_of(id);
        let segments = operand_segments(operand);
        let range = operand.text_range();
        match self.resolve_written(id, &segments, false, Some(expected)) {
            Some(target) => {
                stats.resolved += 1;
                let name_range = last_name_range(operand);
                self.record(
                    id,
                    file,
                    range,
                    name_range,
                    &operand_ranges(operand),
                    target,
                );
                let reached = match chains {
                    true => self.chained(id, &segments, &operand_chain_steps(operand), target),
                    false => target,
                };
                self.model.set(id, property, Value::Ref(reached));
            }
            None => self.record_miss(file, range, &segments, stats),
        }
    }
    pub(crate) fn resolve_relation_ends(
        &mut self,
        id: ElementId,
        node: &SyntaxNode,
        stats: &mut ResolveStats,
    ) -> Option<()> {
        let (keyword, source_prop, target_prop) = relation_ends(self.model.kind(id))?;
        let (specific, general) = relation_end_kinds(self.model.kind(id));
        let (source, target) = ((source_prop, specific), (target_prop, general));
        // `subset a.b subsets c.d;` writes a chain on either side, and so
        // do the rest: `SpecificType`, `GeneralType`, `Conjugation`,
        // `Disjoining` and `FeatureInverting` each take a `[QualifiedName]`
        // or a feature chain they own. A subclassification relates
        // classifiers, and `TypeFeaturing` takes names alone.
        let chains = !matches!(
            self.model.kind(id),
            ElementKind::Subclassification | ElementKind::TypeFeaturing
        );
        let file = self.file_of(id);
        // `featuring f by T;` names the feature first, where `featuring fn
        // of f by T;` names the featuring
        let named = operand_after(node, keyword).or_else(|| match self.model.kind(id) {
            ElementKind::TypeFeaturing => operand_after(node, SyntaxKind::FEATURING_KW),
            _ => None,
        });
        if let Some(operand) = named {
            self.resolve_operand_into(id, &operand, source, stats, chains);
        }
        for (part, targets) in relationship_parts(node) {
            // What stands before `from` is what is disjoined, and what
            // stands after it is what it is disjoined from. `disjoint A
            // from B;` writes both bare; `disjoining d disjoint A from
            // B;` names the relationship first, which leaves `disjoint
            // A` a part of its own -- so the part is the end this one
            // relationship reads as its source rather than its target.
            // `inverting i inverse a of b;` is read the same way
            let (prop, expected) = match matches!(
                part,
                SyntaxKind::DISJOINT_KW | SyntaxKind::INVERSE_KW | SyntaxKind::CONJUGATE_KW
            ) {
                true => source,
                false => target,
            };
            for t in targets {
                match self.resolve_written(id, &t.segments, false, Some(expected)) {
                    Some(target) => {
                        stats.resolved += 1;
                        self.record(id, file, t.range, t.name_range, &t.at, target);
                        let reached = match chains {
                            true => self.chained(id, &t.segments, &t.chain, target),
                            false => target,
                        };
                        self.model.set(id, prop, Value::Ref(reached));
                    }
                    None => self.record_miss(file, t.range, &t.segments, stats),
                }
            }
        }
        // and the end after `from` has no part of its own in either
        // shape: only the keyword standing before it says where it is.
        let after = match self.model.kind(id) {
            ElementKind::Disjoining => Some(SyntaxKind::FROM_KW),
            ElementKind::FeatureInverting => Some(SyntaxKind::OF_KW),
            ElementKind::TypeFeaturing => Some(SyntaxKind::BY_KW),
            _ => None,
        };
        if let Some(keyword) = after {
            if let Some(operand) = operand_after(node, keyword) {
                self.resolve_operand_into(id, &operand, target, stats, chains);
            }
        }
        Some(())
    }
    /// Resolve the operands of a `connect`/`bind`/`allocate` statement and
    /// record what they point at as the connector's `relatedFeature`s, so a
    /// consumer can read the connected ends off the model.
    pub(crate) fn resolve_connector_ends(
        &mut self,
        id: ElementId,
        node: &SyntaxNode,
        stats: &mut ResolveStats,
    ) {
        let file = self.file_of(id);
        // What the connector relates, in the order it relates them, and
        // how each of them was reached. The ends are reified once that
        // order is settled: `connectorEnd->at(1)` is the one it runs
        // from and `->at(2)` the one it runs to, and the notation lets
        // the first go unwritten.
        let mut related = Vec::new();
        let mut reached: Vec<Reached> = Vec::new();
        // and where each was written, since an end the source declared
        // -- `connect a to x ::> b;` -- is the builder's, made before
        // any of these, and stands among them where the text has it
        let mut written_at: Vec<TextSize> = Vec::new();
        for operand in end_operands(node, self.model.kind(id)) {
            // an operand with no identifiers resolves to nothing, which the
            // `None` arm below reports like any other unresolved end
            let segments = operand_segments(&operand);
            let range = operand.text_range();
            let name_range = last_name_range(&operand);
            match self.resolve_feature(id, &segments) {
                Some(target) => {
                    stats.resolved += 1;
                    self.record(
                        id,
                        file,
                        range,
                        name_range,
                        &operand_ranges(&operand),
                        target,
                    );
                    related.push(target);
                    written_at.push(range.start());
                    let cross = self.cross_multiplicity(id, &operand);
                    reached.push(Reached::Written(
                        segments,
                        operand_chain_steps(&operand),
                        cross,
                    ));
                }
                None => {
                    self.record_miss(file, range, &segments, stats);
                }
            }
        }
        // `then action b;` writes no operand at all: what it flows into
        // is the declaration it wraps. That declaration belongs to the
        // enclosing scope rather than to the succession, so nothing an
        // operand search looks at holds it -- and a succession that
        // relates nothing is a step the model cannot say follows.
        //
        // `then q ::> b;` wraps a declaration too, and that one is the
        // end itself rather than what an end reaches: `SuccessionAsUsage
        // = ... 'then' ownedRelationship += ConnectorEndMember`, where
        // the builder stands whatever is declared after `then` in the
        // enclosing scope. It is the succession's own.
        let adopted = self
            .wrapped_declaration(id, node)
            .filter(|&it| self.model.flag(it, "isEnd"));
        let mut beside = None;
        if related.is_empty()
            && adopted.is_none()
            && self.model.kind(id).is_a(ElementKind::ConnectorAsUsage)
        {
            beside = self.declared_beside(id, node);
            if let Some(target) = self.wrapped_declaration(id, node).or(beside) {
                related.push(target);
                written_at.push(node.text_range().end());
                reached.push(Reached::Beside(target));
            }
        }
        // A succession relates two things and the notation lets one go unwritten.
        // `then b;` says where the flow goes and not where it comes from; `first
        // start;` says the other. The answer is its neighbour in the same body.
        // Without it the model says a step follows nothing, and
        // `validateConnectorRelatedFeatures` is the specification saying so.
        let named = related.len() + usize::from(adopted.is_some());
        if named == 1 && self.model.kind(id).is_a(ElementKind::SuccessionAsUsage) {
            let written = |wanted: &[SyntaxKind]| {
                node.children_with_tokens()
                    .filter_map(|it| it.into_token())
                    .any(|token| wanted.contains(&token.kind()))
            };
            // `then message m of T from a to b;` writes the succession's
            // own end with its leading keyword alone: the `from` and the
            // `to` say where the flow it declares runs, and are not this
            // relationship's to read.
            let ends = match beside {
                Some(_) => (
                    &[SyntaxKind::FIRST_KW][..],
                    &[SyntaxKind::THEN_KW, SyntaxKind::ELSE_KW][..],
                ),
                None => (
                    &[SyntaxKind::FIRST_KW, SyntaxKind::FROM_KW][..],
                    &[SyntaxKind::THEN_KW, SyntaxKind::TO_KW, SyntaxKind::ELSE_KW][..],
                ),
            };
            // Only the source can be the missing one. `first a;` says
            // which step comes first and writes no flow at all --
            // `InitialNodeMember` rather than a succession -- so a
            // succession that names one end names the one it runs to.
            if written(ends.1) && !written(ends.0) {
                if let Some(source) = self.step_before(id) {
                    related.insert(0, source);
                    written_at.insert(0, node.text_range().start());
                    reached.insert(0, Reached::Beside(source));
                } else if !self.model.kind(id).is_a(ElementKind::Flow) {
                    // `part q { then part r; }`: the end it runs from is
                    // there, and refers to nothing. Made of the one end,
                    // the succession ran from `r`.
                    written_at.insert(0, node.text_range().start());
                    reached.insert(0, Reached::Nothing);
                }
            }
        }
        // `accept Go then s2;` is a transition out of the state it is
        // written in. It says where it goes and not where it comes from,
        // and where it comes from is the state around it -- without
        // that, the succession it owns relates one thing, which
        // `validateConnectorRelatedFeatures` says a concrete connector
        // cannot do.
        if related.len() == 1
            && self.model.kind(id).is_a(ElementKind::TransitionUsage)
            && !has_leading(node, SyntaxKind::FIRST_KW)
        {
            // the state it follows, as a succession takes the step
            // before it; failing that the one it is written inside
            let leaves = self.step_before(id).or_else(|| {
                self.model
                    .owner(id)
                    .filter(|&owner| self.model.kind(owner).is_a(ElementKind::Step))
            });
            if let Some(state) = leaves {
                related.insert(0, state);
                written_at.insert(0, node.text_range().start());
                reached.insert(0, Reached::Beside(state));
            }
        }
        // A transition relates its source and target through the
        // `Succession` it owns rather than by being a connector itself,
        // so that is where the two ends belong.
        let holder = self
            .model
            .owned(id)
            .iter()
            .copied()
            .find(|&child| self.model.kind(child).is_a(ElementKind::SuccessionAsUsage))
            .filter(|_| self.model.kind(id).is_a(ElementKind::TransitionUsage))
            .unwrap_or(id);
        // An end the source declared -- `connect [1] e ::> a.p to [2] b;` --
        // is the builder's, and is not one to be made again here. Left
        // unclaimed, it was the `ReferenceUsage` end the `b` looked for, and
        // the connector came to relate `b` through `e` and to have one end
        // instead of two.
        if let Some(end) = adopted {
            self.model.add_owned(holder, end);
        }
        let declared: Vec<ElementId> = self
            .model
            .owned(holder)
            .iter()
            .copied()
            .filter(|&it| self.model.flag(it, "isEnd") && self.source.contains_key(&it))
            .collect();
        self.claimed.extend(declared.iter().copied());
        // the `Multiplicity` the builder gave an end written as a
        // declaration is one as well
        for &end in &declared {
            let unwritten: Vec<ElementId> = self
                .model
                .owned(end)
                .iter()
                .copied()
                .filter(|&it| self.model.kind(it) == ElementKind::Multiplicity)
                .collect();
            for one in unwritten {
                self.claimed.insert(one);
                self.subsets_exactly_one(one);
            }
        }
        let mut ends: Vec<(TextSize, ElementId)> = declared
            .iter()
            .map(|end| (self.source[end].text_range().start(), *end))
            .collect();
        // `then [1] occurrence c;` and `[1] then b;` count the end the
        // succession runs from: `SourceEnd : ReferenceUsage = (
        // ownedRelationship += OwnedMultiplicity )?`. The builder stood
        // the range up under the succession, the end not being there
        // yet; taken by its end on an earlier pass, it is under that end.
        let mut counted = self.source_end_count(holder);
        // `TransitionUsage = 'transition' ( UsageDeclaration 'first' )?
        // ownedRelationship += FeatureChainMember ...` and
        // `TransitionSuccession : Succession = ownedRelationship +=
        // EmptyEndMember ownedRelationship += ConnectorEndMember`: what a
        // transition leaves is named by a membership of the transition,
        // and the end its succession runs from is empty. So the source
        // is said there, first of what the transition owns, and that end
        // refers to it only by implication -- as in the library's own
        // `transition aTransition first start ... then done;`.
        let leaves = holder != id;
        // (both ends or neither: one that resolved to nothing leaves
        // which of the two this is unsaid)
        // -- the end it runs to may be one the source declared, `first a
        // if g then x ::> b;`
        let both = leaves && !reached.is_empty() && reached.len() + declared.len() == 2;
        if let (true, Some(Reached::Written(segments, steps, _))) = (both, reached.first()) {
            let (segments, steps) = (segments.clone(), steps.clone());
            self.names_its_source(id, &segments, &steps);
        }
        let mut first = true;
        for (step, at) in reached.into_iter().zip(written_at) {
            let empty = both && std::mem::take(&mut first);
            let end = match step {
                Reached::Written(segments, steps, cross) => {
                    let mut chain = Vec::new();
                    // the full path already resolved, so every prefix normally does too
                    for &depth in &steps {
                        if let Some(step) = self.resolve_from(holder, &segments[..depth]) {
                            chain.push(step);
                        }
                    }
                    self.end_reaching(holder, chain, cross, (!empty, counted.take()))
                }
                Reached::Beside(target) => {
                    self.end_reaching(holder, vec![target], None, (false, counted.take()))
                }
                Reached::Nothing => {
                    self.end_reaching(holder, Vec::new(), None, (false, counted.take()))
                }
            };
            ends.push((at, end));
        }
        // `ownedRelationship +=` once per end, in the order the ends are
        // written: `connectorEnd->at(1)` is the one a connector runs
        // from. The declared ones were all there first, whichever side
        // of the keyword they stand on, and `connect a to x ::> b;` ran
        // from `b` to `a`.
        ends.sort_by_key(|&(at, _)| at);
        let ends: Vec<ElementId> = ends.into_iter().map(|(_, end)| end).collect();
        self.model.reorder_owned(holder, &ends);
        // What a declared end refers to is resolved with the end, which
        // may be after this, so a connector with one is related once
        // both are: see `relate_named_ends`.
        if !related.is_empty() && declared.is_empty() {
            self.try_set(holder, "relatedFeature", Value::RefList(related));
        }
        // How many things it relates says which library type it
        // specializes, and the ends were not there to be counted when
        // anything asked earlier.
        self.supertypes.remove(&id);
    }
    /// What a succession runs from, where the statement left it unwritten: the
    /// nearest member of the same body before it that a succession can join.
    ///
    /// A step or an occurrence, since a sequence model writes `event
    /// occurrence e; then f;`. Another succession, or a conditional one, is
    /// passed over rather than followed: "the source of a succession
    /// represented using the then shorthand is ... the nearest occurrence
    /// lexically previous to the then, skipping over any intervening
    /// non-occurrence usages (and conditional successions)" (SysML 7.17.4),
    /// so `fork f; then a; then b;` runs f to a and f to b, and the branches
    /// written under a `decide` all leave the decision.
    fn step_before(&self, succession: ElementId) -> Option<ElementId> {
        let owner = self.model.owner(succession)?;
        let members = self.model.owned(owner);
        let at = members.iter().position(|&it| it == succession)?;
        for &member in members[..at].iter().rev() {
            let kind = self.model.kind(member);
            if kind.is_a(ElementKind::SuccessionAsUsage) || kind.is_a(ElementKind::TransitionUsage)
            {
                continue;
            }
            // A connector is passed over, as the pilot implementation's
            // `getPreviousFeature` does, unless it is a message with no ends
            // of its own: `flow from focus.image to shoot.image; then action
            // shoot` runs from `focus`. Read as running from where the flow
            // went, it ran from `Shoot::image`, the definition's feature and
            // no step of this body at all.
            if kind.is_a(ElementKind::ConnectorAsUsage) {
                let ends = self
                    .model
                    .owned(member)
                    .iter()
                    .any(|&it| self.model.flag(it, "isEnd"));
                if kind.is_a(ElementKind::FlowUsage) && !ends {
                    return Some(member);
                }
                continue;
            }
            // `first x;` says which step comes first without owning
            // it, so what it names is what a `then` after it follows
            if kind.is_a(ElementKind::Membership) {
                if let Some(Value::Ref(named)) = self.model.get(member, "memberElement") {
                    return Some(*named);
                }
                continue;
            }
            if kind.is_a(ElementKind::Step) || kind.is_a(ElementKind::OccurrenceUsage) {
                return Some(member);
            }
        }
        None
    }
    /// What a comment says it is about.
    ///
    /// `comment about A, B /* ... */` names what it annotates, and the
    /// standard reifies one `Annotation` per name -- without them the
    /// comment says something about nothing in particular.
    pub(crate) fn resolve_annotation(
        &mut self,
        id: ElementId,
        node: &SyntaxNode,
        stats: &mut ResolveStats,
    ) {
        let file = self.file_of(id);
        let Some(about) = node
            .children()
            .find(|child| child.kind() == SyntaxKind::ABOUT)
        else {
            return;
        };
        for operand in about
            .children()
            .filter(|child| child.kind() == SyntaxKind::TYPE_REF)
        {
            for qname in operand
                .children()
                .filter(|child| child.kind() == SyntaxKind::QUALIFIED_NAME)
            {
                let segments = name_segments(&qname);
                let range = operand.text_range();
                match self.resolve_from(id, &segments) {
                    Some(target) => {
                        stats.resolved += 1;
                        // the earlier steps of `a::b::c` are references too,
                        // and a rename has to reach every one of them
                        let at = segment_ranges(&qname);
                        self.record(id, file, range, last_name_range(&operand), &at, target);
                        self.reified(
                            id,
                            ElementKind::Annotation,
                            &[
                                ("annotatingElement", Value::Ref(id)),
                                ("annotatedElement", Value::Ref(target)),
                            ],
                        );
                    }
                    None => {
                        self.record_miss(file, range, &segments, stats);
                    }
                }
            }
        }
    }
    /// What a `#Safety` prefix is typed by.
    pub(crate) fn resolve_prefix_metadata(
        &mut self,
        id: ElementId,
        node: &SyntaxNode,
        stats: &mut ResolveStats,
    ) {
        for qname in node
            .children()
            .filter(|child| child.kind() == SyntaxKind::QUALIFIED_NAME)
        {
            let segments = name_segments(&qname);
            let file = self.file_of(id);
            let range = qname.text_range();
            match self.resolve_written(id, &segments, true, Some(ElementKind::Type)) {
                Some(target) => {
                    stats.resolved += 1;
                    let at = segment_ranges(&qname);
                    self.record(id, file, range, last_name_range(&qname), &at, target);
                    self.reify_through(
                        id,
                        false,
                        SyntaxKind::TYPING,
                        (&segments, &chain_steps(&qname)),
                        target,
                    );
                }
                // `#nope part x;` annotates `x` with nothing at all
                None => self.record_miss(file, range, &segments, stats),
            }
        }
    }
    /// The clients and suppliers of a `dependency a, b to c;`.
    ///
    /// `Dependency = 'dependency' ( Identification? 'from' )? client +=
    /// [QualifiedName] ( ',' client )* 'to' supplier += [QualifiedName]
    /// ( ',' supplier )*` -- so `to` divides the two, and a name before
    /// `from` is the dependency's own, not a client.
    pub(crate) fn resolve_dependency(
        &mut self,
        id: ElementId,
        node: &SyntaxNode,
        stats: &mut ResolveStats,
    ) {
        let file = self.file_of(id);
        let (mut clients, mut suppliers) = (Vec::new(), Vec::new());
        let mut supplying = false;
        for part in node.children_with_tokens() {
            if part.kind() == SyntaxKind::TO_KW {
                supplying = true;
                continue;
            }
            // `dependency Use from A to B` names itself before `from`;
            // without `from` there is no such name, and `dependency Z to
            // A` starts with a client
            let Some(operand) = part
                .into_node()
                .filter(|child| {
                    matches!(
                        child.kind(),
                        SyntaxKind::NAME_REF | SyntaxKind::PATH_EXPR | SyntaxKind::QUALIFIED_NAME
                    )
                })
                .filter(|operand| !before_from(node, operand))
            else {
                continue;
            };
            let segments = operand_segments(&operand);
            let range = operand.text_range();
            match self.resolve_from(id, &segments) {
                Some(target) => {
                    stats.resolved += 1;
                    let name_range = last_name_range(&operand);
                    self.record(
                        id,
                        file,
                        range,
                        name_range,
                        &operand_ranges(&operand),
                        target,
                    );
                    if supplying {
                        &mut suppliers
                    } else {
                        &mut clients
                    }
                    .push(target);
                }
                None => {
                    self.record_miss(file, range, &segments, stats);
                }
            }
        }
        if !clients.is_empty() {
            self.try_set(id, "client", Value::RefList(clients));
        }
        if !suppliers.is_empty() {
            self.try_set(id, "supplier", Value::RefList(suppliers));
        }
    }
    /// The declaration a control statement wraps, as the element the
    /// build hoisted it to.
    ///
    /// A wrapper keeps the name in the enclosing scope rather than one
    /// level in, so the declaration is a sibling of the statement --
    /// found by the syntax it was built from, which is the only thing
    /// that still tells the two apart.
    fn wrapped_declaration(&self, connector: ElementId, node: &SyntaxNode) -> Option<ElementId> {
        let declared = node
            .children()
            .find(|child| matches!(child.kind(), SyntaxKind::DEFINITION | SyntaxKind::USAGE))?;
        // beside the connector, or in it where it is one of its ends:
        // `then r ::> a3;`
        let owner = self.model.owner(connector)?;
        [owner, connector].into_iter().find_map(|holder| {
            self.model
                .owned(holder)
                .iter()
                .copied()
                .find(|member| self.source.get(member) == Some(&declared))
        })
    }
    /// What a `send`, an `accept` or an `assign` names.
    ///
    /// `send new S() via displayPort to screen;` says which port the message
    /// leaves by and who receives it, and `assign v := 1;` which feature it
    /// sets. None of the three was looked up at all, so the names stood for
    /// nothing -- and were not reported either, which is worse.
    ///
    /// The standard keeps the first two as arguments of the action, in the
    /// input parameters the builder laid out, and the last as a membership the
    /// assignment does not own.
    pub(crate) fn resolve_action_arguments(
        &mut self,
        id: ElementId,
        node: &SyntaxNode,
        stats: &mut ResolveStats,
    ) {
        // A transition carries its trigger and its effect as actions of
        // their own, each written in a clause of the statement: `accept s
        // via p` waits through `p`, and `do send x to q` sends to `q`.
        // Read as the transition's, neither was looked up at all.
        if self.model.kind(id) == ElementKind::TransitionUsage {
            for (role, opens) in [
                ("triggerAction", SyntaxKind::ACCEPT_KW),
                ("effectAction", SyntaxKind::DO_KW),
            ] {
                let carried: Vec<ElementId> = match self.model.maybe(id, role) {
                    Some(Value::RefList(actions)) => actions.clone(),
                    _ => Vec::new(),
                };
                let window = match opens {
                    SyntaxKind::ACCEPT_KW => sysml_model::trigger_clause(node),
                    _ => sysml_model::clause(node, opens),
                };
                if let Some(window) = window {
                    // `do action1` performs an action declared
                    // elsewhere: `TransitionPerformActionUsage :
                    // PerformActionUsage = PerformActionUsageDeclaration`,
                    // which is `ownedRelationship +=
                    // OwnedReferenceSubsetting`. The effect the builder
                    // stood up said nothing of which action it was, and
                    // `do nope` passed.
                    let performed = operand_after_in(node, SyntaxKind::DO_KW, window)
                        .filter(|_| opens == SyntaxKind::DO_KW);
                    for action in carried {
                        if let Some(operand) = &performed {
                            self.refer_to(action, operand, stats);
                        }
                        self.resolve_arguments_in(action, node, window, stats);
                    }
                }
            }
            return;
        }
        self.resolve_arguments_in(id, node, node.text_range(), stats);
    }
    /// What an action is handed by the clauses written within `window`.
    fn resolve_arguments_in(
        &mut self,
        id: ElementId,
        node: &SyntaxNode,
        window: TextRange,
        stats: &mut ResolveStats,
    ) {
        let kind = self.model.kind(id);
        let arguments: &[(usize, SyntaxKind)] = match kind {
            ElementKind::SendActionUsage => &[(1, SyntaxKind::VIA_KW), (2, SyntaxKind::TO_KW)],
            ElementKind::AcceptActionUsage => &[(1, SyntaxKind::VIA_KW)],
            ElementKind::TerminateActionUsage => &[(0, SyntaxKind::TERMINATE_KW)],
            ElementKind::AssignmentActionUsage => &[],
            _ => return,
        };
        let file = self.file_of(id);
        let mut resolve = |ws: &mut Self, operand: SyntaxNode| {
            let segments = operand_segments(&operand);
            let at = operand_ranges(&operand);
            let name_range = *at.last().expect("an operand spells a name");
            match ws.resolve_value(id, &segments) {
                Some(target) => {
                    stats.resolved += 1;
                    ws.record(id, file, operand.text_range(), name_range, &at, target);
                    Some(target)
                }
                None => {
                    ws.record_miss(file, operand.text_range(), &segments, stats);
                    None
                }
            }
        };
        let parameters: Vec<ElementId> = self
            .model
            .owned(id)
            .iter()
            .copied()
            .filter(|&child| self.model.kind(child) == ElementKind::ReferenceUsage)
            .collect();
        // `assign v := 1;` refers to `v` without owning it, which is the
        // one membership of an assignment that is not an owning one
        if kind == ElementKind::AssignmentActionUsage {
            let Some(operand) = operand_after_in(node, SyntaxKind::ASSIGN_KW, window)
                .or_else(|| operand_after(node, SyntaxKind::ASSIGN_KW))
            else {
                return;
            };
            // `assign a.b := 1` names `b`, and the `a` it is reached through
            // is the value the first parameter is bound to
            if let Some(target) = resolve(self, operand) {
                self.reified(
                    id,
                    ElementKind::Membership,
                    &[("memberElement", Value::Ref(target))],
                );
            }
            return;
        }
        for &(slot, keyword) in arguments {
            let Some(operand) = operand_after_in(node, keyword, window) else {
                continue;
            };
            let Some(target) = resolve(self, operand) else {
                continue;
            };
            // the expression the builder made of it stands for that
            // feature, the way `= ledPinNumber` does
            if let Some(reference) = parameters
                .get(slot)
                .and_then(|&p| self.reference_expression(p))
            {
                self.refers_to(reference, target);
            }
        }
    }
    /// Record what a `FeatureReferenceExpression` stands for.
    ///
    /// `= ledPinNumber` refers to a feature without owning it, and the
    /// standard reads the referent back off the membership that says so.
    /// Holding the answer and not the membership leaves the expression
    /// referring to something by a route the specification does not have.
    pub(crate) fn refers_to(&mut self, reference: ElementId, target: ElementId) {
        self.try_set(reference, "referent", Value::Ref(target));
        // The builder stood the membership there ahead of the text the
        // expression was written as, since the standard takes the first
        // one. What it relates is only known once the name is looked up.
        let standing = self
            .model
            .owned(reference)
            .iter()
            .copied()
            .find(|&child| self.model.kind(child).is_a(ElementKind::Membership));
        // `attribute simpleUnitSelf : SimpleUnit = self;` -- `self` names
        // the feature every occurrence has of itself, and this model
        // resolves it to the type it is written in because that is the
        // scope it means. Which feature it stands for is not something
        // this can say, so the membership is left relating nothing
        // rather than relating a type where the standard has a feature.
        if let Some(membership) =
            standing.filter(|_| self.model.kind(target).is_a(ElementKind::Feature))
        {
            self.try_set(membership, "memberElement", Value::Ref(target));
            self.results_in_what_it_names(reference, target);
        }
    }
    /// What a feature reference comes to is what it names.
    ///
    /// `checkFeatureReferenceExpressionResultSpecialization` --
    /// "result.owningType() = self and result.specializes(referent)". What the
    /// parameter the builder gives the expression stands for is only known
    /// once the name is looked up, and without it `[n]` says nothing about
    /// what kind of thing `n` counts.
    fn results_in_what_it_names(&mut self, reference: ElementId, referent: ElementId) {
        let result = self
            .model
            .owned(reference)
            .iter()
            .copied()
            .find(|&child| self.model.member_role(child) == Some(sysml_model::Role::Return))
            .expect("the builder gives every feature reference the result it comes to");
        self.reified(
            result,
            ElementKind::Subsetting,
            &[
                ("subsettingFeature", Value::Ref(result)),
                ("subsettedFeature", Value::Ref(referent)),
                ("isImplied", Value::Bool(true)),
            ],
        );
        self.model
            .set(result, "isImpliedIncluded", Value::Bool(true));
        // an index expression asks what its argument comes to before
        // the argument has been looked up, and the answer it got then
        // must not stand for this one
        self.supertypes.remove(&result);
    }
    /// What the statement a succession was built from declares.
    ///
    /// `then merge continue;` writes the node and the succession as one
    /// statement, so the two elements share the one syntax node and the
    /// declaration is the sibling that node also became. So what is looked for
    /// is what the statement declared, never the succession beside it.
    fn declared_beside(&self, succession: ElementId, node: &SyntaxNode) -> Option<ElementId> {
        let owner = self.model.owner(succession)?;
        self.model.owned(owner).iter().copied().find(|&member| {
            member != succession
                && !self.model.kind(member).is_a(ElementKind::SuccessionAsUsage)
                && self.source.get(&member) == Some(node)
        })
    }
    /// Stand the membership that names what a transition leaves at the
    /// head of what the transition owns: `FeatureChainMember : Membership
    /// = FeatureReferenceMember | OwnedFeatureChainMember`, a reference to
    /// the one feature `first a` names, or the chain `first a.b` writes,
    /// which the transition owns as a member and not as a feature.
    fn names_its_source(&mut self, transition: ElementId, segments: &[String], steps: &[usize]) {
        let chain = self.chain_steps(transition, SyntaxKind::SUBSETTING, segments, steps);
        let member = match chain.as_slice() {
            [] => return,
            [only] => self.reified(
                transition,
                ElementKind::Membership,
                &[("memberElement", Value::Ref(*only))],
            ),
            _ => {
                let feature = self.reified(
                    transition,
                    ElementKind::Feature,
                    &[("chainingFeature", Value::RefList(chain.clone()))],
                );
                self.model.set_owning_member(feature);
                self.chainings(feature, chain);
                feature
            }
        };
        let mut order = vec![member];
        order.extend(
            self.model
                .owned(transition)
                .iter()
                .copied()
                .filter(|&it| it != member),
        );
        self.model.reorder_owned(transition, &order);
    }
    /// The range a succession wrote of the end it runs from, where it
    /// wrote one: the builder's, built from the clause and held by the
    /// succession, or by the end that took it on an earlier pass.
    fn source_end_count(&self, succession: ElementId) -> Option<ElementId> {
        let counts = |it: &ElementId| {
            self.model.kind(*it) == ElementKind::MultiplicityRange
                && self
                    .source
                    .get(it)
                    .is_some_and(|clause| clause.kind() == SyntaxKind::MULTIPLICITY)
        };
        let owned = self.model.owned(succession);
        owned
            .iter()
            .chain(
                owned
                    .iter()
                    .filter(|&&end| self.model.flag(end, "isEnd"))
                    .flat_map(|&end| self.model.owned(end)),
            )
            .copied()
            .find(counts)
    }
    /// The cross multiplicity written before an end: the `[1]` of `connect
    /// [1] p1 to [0..*] p2`.
    ///
    /// The builder stands it up as the connector's, since the end it
    /// counts is only made here; the clause it was built from says which
    /// it is. Taken by its end on an earlier pass, it is under that end.
    fn cross_multiplicity(&self, connector: ElementId, operand: &SyntaxNode) -> Option<ElementId> {
        let clause = std::iter::successors(operand.prev_sibling_or_token(), |it| {
            it.prev_sibling_or_token()
        })
        .find(|it| !it.kind().is_trivia())?
        .into_node()
        .filter(|it| it.kind() == SyntaxKind::MULTIPLICITY)?;
        let owned = self.model.owned(connector);
        owned
            .iter()
            .chain(owned.iter().flat_map(|&end| self.model.owned(end)))
            .copied()
            .find(|it| self.source.get(it) == Some(&clause))
    }
    /// Stand a feature for one connector end, reaching what it names: a
    /// `ReferenceUsage` where SysML writes it and a `Feature` where KerML
    /// does.
    ///
    /// One name is not a chain: `validateFeatureChainingFeatureNotOne`
    /// gives a feature either no chaining features or more than one, so
    /// an end naming a single feature refers to it through a subsetting
    /// instead. Read either way by [`sysml_model::end_reaches`].
    ///
    /// `said` is whether the text named what the end reaches, and the
    /// multiplicity it wrote of the end where it wrote one. An end the
    /// notation left out -- the source of `then b;`, both ends of `then
    /// action b;`, the `EmptyEndMember` a transition's succession starts
    /// from -- refers to what it relates by implication, and the reference
    /// implementation's interchange files have its `ReferenceSubsetting`
    /// only among the implied relationships.
    fn end_reaching(
        &mut self,
        connector: ElementId,
        chain: Vec<ElementId>,
        cross: Option<ElementId>,
        said: (bool, Option<ElementId>),
    ) -> ElementId {
        let (written, counted) = said;
        if self.is_message(connector) {
            return self.message_event(connector, chain);
        }
        // What a connector relates it relates through ends of its own:
        // `EndFeatureMembership` is how the standard owns one, which is also what
        // tells such a feature from a member the source wrote as a reference.
        // An end, and only an end: a connector may own a feature the source wrote
        // -- `connector ps : P ([1] myCart, ...)` -- and taking one of those for
        // an end would give it a second multiplicity and the connector a third
        // thing to relate.
        // A flow relates its ends through `FlowEnd`s, where the last step of what
        // one names is not part of the path but the thing that flows.
        let flowing = self.model.kind(connector).is_a(ElementKind::Flow);
        // And the two languages stand a different element for an end
        // that is no flow's. KerML writes `ConnectorEnd : Feature`; SysML
        // writes `ConnectorEnd : ReferenceUsage`, since what a usage owns
        // is a usage, and an end refers to what it connects rather than
        // being part of the connection. Which one is the file's to say,
        // not the connector's: the grammar gives a SysML transition's
        // `Succession` its target end through `ConnectorEndMember` too.
        //
        // An interface's is a port: `InterfaceEnd : PortUsage`, where
        // every other SysML connector part writes `ConnectorEnd`.
        let sysml = Dialect::from_path(self.file_name(self.file_of(connector))) == Dialect::SysML;
        let interface = self.model.kind(connector) == ElementKind::InterfaceUsage;
        let end = self.reified(
            connector,
            match (flowing, sysml) {
                (true, _) => ElementKind::FlowEnd,
                (false, true) if interface => ElementKind::PortUsage,
                (false, true) => ElementKind::ReferenceUsage,
                (false, false) => ElementKind::Feature,
            },
            &[("isEnd", Value::Bool(true))],
        );
        // An end refers to what it relates and is no part of the
        // relationship: `validateFeatureEndNotDerivedAbstractCompositeOrPortion`
        // -- "a Feature with isEnd = true must have all of isDerived,
        // isAbstract, isComposite, and isPortion = false". The builder
        // says so of every feature the source declares, and an end only
        // named has no declaration to say it of.
        self.try_set(end, "isComposite", Value::Bool(false));
        match counted {
            Some(range) => {
                if self.model.owner(range) != Some(end) {
                    self.model.add_owned(end, range);
                }
                self.try_set(end, "multiplicity", Value::Ref(range));
            }
            None if sysml => self.counts_one(end),
            None => {}
        }
        // `ConnectorEnd = ( ownedRelationship +=
        // OwnedCrossMultiplicityMember )? ...`: how many at the far end go
        // with one here is the end's to say, through a feature of its own
        if let Some(cross) = cross.filter(|&it| self.model.owner(it) != Some(end)) {
            self.model.add_owned(end, cross);
        }
        let chain = match flowing {
            // an end is reified only for an operand that resolved, so
            // there is always a last step to be the thing that flows
            true => {
                let (&flows, path) = chain.split_last().expect("an end names something");
                let path = path.to_vec();
                self.flowing_feature(end, flows);
                path
            }
            false => chain,
        };
        match chain.as_slice() {
            // One name is not a chain: the standard gives a feature
            // either no chaining features or more than one, so an end
            // naming a single feature refers to it instead.
            [only] => {
                let only = *only;
                let mut props = vec![
                    ("referencingFeature", Value::Ref(end)),
                    ("referencedFeature", Value::Ref(only)),
                ];
                if !written {
                    props.push(("isImplied", Value::Bool(true)));
                    self.model.set(end, "isImpliedIncluded", Value::Bool(true));
                }
                self.reified(end, ElementKind::ReferenceSubsetting, &props);
            }
            [] => {}
            // `connect a.x to b;` refers to the chain of `a` and `x`:
            // `OwnedReferenceSubsetting = referencedFeature =
            // [QualifiedName] | ownedRelatedElement += OwnedFeatureChain`
            _ => {
                let relationship = (
                    ElementKind::ReferenceSubsetting,
                    "referencingFeature",
                    "referencedFeature",
                );
                let refers = self.refers_through_chain(end, relationship, chain);
                if !written {
                    self.model.set(refers, "isImplied", Value::Bool(true));
                    self.model.set(end, "isImpliedIncluded", Value::Bool(true));
                }
            }
        }
        end
    }
    /// Whether a flow usage is written `message`: `Message : FlowUsage =
    /// OccurrenceUsagePrefix 'message' MessageDeclaration DefinitionBody {
    /// isAbstract = true }`. An `abstract flow` is abstract as well, so it
    /// is the keyword that says which.
    fn is_message(&self, flow: ElementId) -> bool {
        self.model.kind(flow) == ElementKind::FlowUsage
            && self
                .source
                .get(&flow)
                .is_some_and(|node| has_leading(node, SyntaxKind::MESSAGE_KW))
    }
    /// Stand one of the two events a message runs between up, referring
    /// to what the notation named.
    ///
    /// `MessageEventMember : ParameterMembership = ownedRelatedElement +=
    /// MessageEvent` and `MessageEvent : EventOccurrenceUsage =
    /// ownedRelationship += OwnedReferenceSubsetting`: a message is handed
    /// its two events as parameters, and has no ends. Built with the ends
    /// a flow has -- a `FlowEnd` owning a feature that redefined `a` --
    /// `message m from a to b;` said something flows out of `a`, which is
    /// the one thing a message leaves unsaid. See
    /// [`sysml_model::message_event`], which is how a reader knows one.
    fn message_event(&mut self, message: ElementId, chain: Vec<ElementId>) -> ElementId {
        let event = self.reified(
            message,
            ElementKind::EventOccurrenceUsage,
            &[("direction", Value::EnumLit("in"))],
        );
        // `validateEventOccurrenceUsageIsReference`
        self.try_set(event, "isComposite", Value::Bool(false));
        match chain.as_slice() {
            [only] => {
                self.reified(
                    event,
                    ElementKind::ReferenceSubsetting,
                    &[
                        ("referencingFeature", Value::Ref(event)),
                        ("referencedFeature", Value::Ref(*only)),
                    ],
                );
            }
            _ => {
                let relationship = (
                    ElementKind::ReferenceSubsetting,
                    "referencingFeature",
                    "referencedFeature",
                );
                self.refers_through_chain(event, relationship, chain);
            }
        }
        event
    }
    /// Stand the last step of what a flow end names up as the feature that
    /// flows through it.
    ///
    /// `flow from tank.fuelOut to engine.fuelIn` runs from `tank`, and what
    /// flows is `fuelOut`. The standard keeps them apart -- the path is what
    /// the end refers to, the feature is the one thing it owns -- and
    /// [`sysml_model::end_reaches`] puts the two back together.
    ///
    /// Which element it is is the file's to say, as for an end: `FlowFeature
    /// : ReferenceUsage` in SysML, where what a usage owns is a usage, and
    /// `FlowFeature : Feature` in KerML.
    fn flowing_feature(&mut self, end: ElementId, flows: ElementId) {
        let kind = match Dialect::from_path(self.file_name(self.file_of(end))) {
            Dialect::SysML => ElementKind::ReferenceUsage,
            Dialect::KerML => ElementKind::Feature,
        };
        let feature = self.reified(end, kind, &[]);
        self.reified(
            feature,
            ElementKind::Redefinition,
            &[
                ("redefiningFeature", Value::Ref(feature)),
                ("redefinedFeature", Value::Ref(flows)),
            ],
        );
        // The standard says so in a note beside the grammar: "to ensure
        // that a FlowFeature passes the
        // validateRedefinitionDirectionConformance constraint, its
        // direction must be set to the direction of its
        // redefinedFeature". Written nowhere, `out fuelOut` flowed into
        // a feature with no direction at all, and the two are then not
        // the same way round.
        if let Some(direction) = self.model.maybe(flows, "direction").cloned() {
            self.try_set(feature, "direction", direction);
        }
    }
    /// An end is one thing.
    ///
    /// `validateFeatureEndMultiplicity` -- "if a Feature has isEnd = true,
    /// then it must have multiplicity 1..1" -- and the notation writes it
    /// nowhere. What stands before an end in `first [0..1] decide then [0..1]
    /// merge` is the cross multiplicity: how many at the far end go with one
    /// here. So an end SysML writes owns a `Multiplicity` with no bounds of
    /// its own that subsets `Base::exactlyOne` by implication, as the
    /// reference implementation's interchange files have it, and that is
    /// what the constraints counting what a control node is joined by read
    /// (`multiplicityHasBounds` looks through `allSuperTypes()`).
    fn counts_one(&mut self, end: ElementId) {
        let one = self.reified(end, ElementKind::Multiplicity, &[]);
        self.subsets_exactly_one(one);
    }
    /// Say of a multiplicity an end was given unwritten that it is
    /// `Base::exactlyOne`, where the library is there to name it.
    pub(crate) fn subsets_exactly_one(&mut self, multiplicity: ElementId) {
        let Some(exactly_one) = self.named_globally("Base::exactlyOne") else {
            return;
        };
        self.reified(
            multiplicity,
            ElementKind::Subsetting,
            &[
                ("subsettingFeature", Value::Ref(multiplicity)),
                ("subsettedFeature", Value::Ref(exactly_one)),
                ("isImplied", Value::Bool(true)),
            ],
        );
        self.model
            .set(multiplicity, "isImpliedIncluded", Value::Bool(true));
        self.supertypes.remove(&multiplicity);
    }
    /// A transition's `accept x : T` writes a typing that belongs to the
    /// trigger it declares, not to the transition itself.
    pub(crate) fn resolve_trigger_type(
        &mut self,
        transition: ElementId,
        node: &SyntaxNode,
        stats: &mut ResolveStats,
    ) {
        // `for n : Integer in xs` types the loop variable, which is the
        // first feature the loop owns and has no syntax of its own
        if self.model.kind(transition) == ElementKind::ForLoopActionUsage {
            if let Some(variable) = self.model.owned(transition).first().copied() {
                self.type_where_written(transition, variable, relationship_parts(node), stats);
            }
            return;
        }
        let declared = match self.model.maybe(transition, "triggerAction") {
            Some(Value::RefList(triggers)) => triggers.first().copied(),
            // `accept cl : CallGiveItems do action { ... }` is an accept
            // node rather than a transition, so what it waits for is its
            // own payload parameter instead of a trigger. The type is
            // written after the payload's name and belongs to it either
            // way: without it `cl.itms` names nothing.
            _ if self
                .model
                .kind(transition)
                .is_a(ElementKind::AcceptActionUsage) =>
            {
                Some(transition)
            }
            _ => None,
        };
        // `deriveAcceptActionUsagePayloadParameter` -- "the
        // payloadParameter of an AcceptActionUsage is its first
        // parameter", and the type written after the payload's name
        // belongs to it rather than to the node that waits for it.
        let within = match declared {
            Some(it) if it != transition => sysml_model::trigger_clause(node),
            _ => Some(node.text_range()),
        };
        // and what a transition accepts on its way across
        let effect = match self.model.maybe(transition, "effectAction") {
            Some(Value::RefList(effects)) => effects.first().copied(),
            _ => None,
        }
        .filter(|&it| self.model.kind(it) == ElementKind::AcceptActionUsage);
        for (accept, within) in [
            (declared, within),
            (effect, sysml_model::clause(node, SyntaxKind::DO_KW)),
        ] {
            let payload = accept.and_then(|it| sysml_model::payload_parameter(&self.model, it));
            if let (Some(payload), Some(within)) = (payload, within) {
                self.type_where_written(transition, payload, payload_parts(node, within), stats);
            }
        }
    }
    /// Type `typed` by what the typings among `parts` name, looked up from
    /// `written`, the element whose statement writes them.
    fn type_where_written(
        &mut self,
        written: ElementId,
        typed: ElementId,
        parts: Vec<(SyntaxKind, Vec<Target>)>,
        stats: &mut ResolveStats,
    ) {
        let file = self.file_of(written);
        for (part, targets) in parts {
            let typing = part == SyntaxKind::TYPING;
            let expected = match typing {
                true => ElementKind::Type,
                false => ElementKind::Feature,
            };
            for t in targets {
                match self.resolve_written(written, &t.segments, false, Some(expected)) {
                    Some(target) => {
                        stats.resolved += 1;
                        self.record(written, file, t.range, t.name_range, &t.at, target);
                        // `accept x :> sent` says as much of the payload
                        // as `accept x : Sent` does
                        if !typing {
                            let through = (&t.segments[..], &t.chain[..]);
                            self.reify_through(typed, false, part, through, target);
                            continue;
                        }
                        self.reified(
                            typed,
                            ElementKind::FeatureTyping,
                            &[
                                ("typedFeature", Value::Ref(typed)),
                                ("type", Value::Ref(target)),
                            ],
                        );
                    }
                    None => {
                        self.record_miss(file, t.range, &t.segments, stats);
                    }
                }
            }
        }
    }
    /// What `satisfy r by p;` relates: the requirement named after
    /// `satisfy` and the feature named after `by`.
    ///
    /// The requirement is the usage's reference subsetting, reified with
    /// every other adapter's. What satisfies it is the value its subject
    /// is bound to:
    ///
    /// ```text
    /// SatisfactionSubjectMember : SubjectMembership =
    ///     ownedRelatedElement += SatisfactionParameter
    /// SatisfactionParameter : ReferenceUsage =
    ///     ownedRelationship += SatisfactionFeatureValue
    /// SatisfactionFeatureValue : FeatureValue =
    ///     ownedRelatedElement += SatisfactionReferenceExpression
    /// SatisfactionReferenceExpression : FeatureReferenceExpression =
    ///     ownedRelationship += FeatureChainMember
    /// ```
    ///
    /// `satisfiedRequirement` and `satisfyingFeature` are derived from
    /// those, and kept beside them because that is where a drawing and
    /// a generator look.
    ///
    /// `satisfy requirement r : R by p;` declares the requirement inline, so
    /// only the `by` side is a reference there.
    pub(crate) fn resolve_satisfaction(
        &mut self,
        id: ElementId,
        node: &SyntaxNode,
        stats: &mut ResolveStats,
    ) {
        let file = self.file_of(id);
        match self.adapted(id) {
            Some(requirement) => self.try_set(id, "satisfiedRequirement", Value::Ref(requirement)),
            // `satisfy requirement req1 : Req1 by system;` declares the
            // requirement it satisfies rather than naming one, and that
            // requirement is the usage itself:
            // `deriveAssertConstraintUsageAssertedConstraint` -- "if
            // referencedFeatureTarget() = null then self" -- which
            // `satisfiedRequirement` redefines. `Req1` is what it is
            // typed by, and a definition is no `RequirementUsage` to be
            // satisfied.
            None if operand_after(node, SyntaxKind::SATISFY_KW).is_none() => {
                self.try_set(id, "satisfiedRequirement", Value::Ref(id));
            }
            // a name that resolved to nothing, and was reported where
            // the reference was read
            None => {}
        }
        let Some(operand) = operand_after(node, SyntaxKind::BY_KW) else {
            return;
        };
        let segments = operand_segments(&operand);
        let range = operand.text_range();
        // The name is the value of the subject parameter the satisfaction
        // owns, so it is read inside the satisfaction: `by that` names
        // the `that` a requirement usage inherits, as the reference
        // implementation's library files have `Views::View::
        // viewpointConformance` name `Base::things::that`.
        // The satisfied requirement's subject is no answer: the
        // satisfaction's own subject redefines it, and is the very
        // parameter whose value the name is. `satisfy r : R by boiler;`
        // where `R` has `subject boiler` names the `boiler` beside the
        // satisfaction, read as if the requirement had no subject.
        let outer = self.read_inside.replace(id);
        let inside = self
            .resolve_value(id, &segments)
            .filter(|&it| self.model.member_role(it) != Some(sysml_model::Role::Subject));
        self.read_inside = outer;
        let found = inside.or_else(|| self.resolve_value(id, &segments));
        match found {
            Some(target) => {
                stats.resolved += 1;
                self.record(id, file, range, range, &operand_ranges(&operand), target);
                self.try_set(id, "satisfyingFeature", Value::Ref(target));
                self.bind_subject(id, target);
            }
            None => {
                self.record_miss(file, range, &segments, stats);
            }
        }
    }
    /// What a usage written with an adapter keyword refers to: the
    /// feature its reference subsetting names, or the one a chain
    /// written there ends at -- `referencedFeatureTarget()`.
    fn adapted(&self, id: ElementId) -> Option<ElementId> {
        let referenced = self
            .model
            .owned(id)
            .iter()
            .copied()
            .find(|&it| self.model.kind(it) == ElementKind::ReferenceSubsetting)
            .and_then(|it| self.model.referenced_feature(it))?;
        Some(
            self.model
                .chaining_feature(referenced)
                .last()
                .copied()
                .unwrap_or(referenced),
        )
    }
    /// Stand the subject of a satisfaction up, bound to what satisfies
    /// it: `by p` is a subject parameter whose value is a reference to
    /// `p`, and `checkSatisfyRequirementUsageBindingConnector` reads the
    /// binding off exactly that.
    fn bind_subject(&mut self, satisfaction: ElementId, by: ElementId) {
        let subject = self.reified(
            satisfaction,
            ElementKind::ReferenceUsage,
            &[("direction", Value::EnumLit("in"))],
        );
        self.model
            .set_member_role(subject, sysml_model::Role::Subject);
        let value = self.reified(
            subject,
            ElementKind::FeatureValue,
            &[("featureWithValue", Value::Ref(subject))],
        );
        let reference = self.reified(value, ElementKind::FeatureReferenceExpression, &[]);
        self.model.set(value, "value", Value::Ref(reference));
        // the membership first, since the referent is read off the first
        // one that is not a parameter's, and then the result it comes to
        self.reified(reference, ElementKind::Membership, &[]);
        let result = self.reified(
            reference,
            ElementKind::Feature,
            &[("direction", Value::EnumLit("out"))],
        );
        self.model
            .set_member_role(result, sysml_model::Role::Return);
        self.refers_to(reference, by);
    }
    /// What `verify r;` names, hung on the case.
    ///
    /// The requirement a verification case answers for is written inside
    /// its objective, several levels down from the case itself, and
    /// `verifiedRequirement` is the case's own property. Recording it
    /// there is what lets a reader of the model ask what verifies a
    /// requirement without walking back down through the objective.
    ///
    /// The name is the usage's reference subsetting --
    /// `RequirementVerificationUsage : RequirementUsage =
    /// ownedRelationship += OwnedReferenceSubsetting` -- reified with
    /// every other adapter's, and read back from there. `verify
    /// requirement r : R;` names none and is the requirement itself.
    pub(crate) fn resolve_verification(&mut self, id: ElementId, node: &SyntaxNode) {
        let names_one = crate::syntax::adapter_target(node).is_some();
        let Some(target) = self.adapted(id).or((!names_one).then_some(id)) else {
            return;
        };
        let mut scope = self.model.owner(id);
        while let Some(current) = scope {
            if matches!(
                self.model.kind(current),
                ElementKind::VerificationCaseDefinition | ElementKind::VerificationCaseUsage
            ) {
                let mut verified = match self.model.maybe(current, "verifiedRequirement") {
                    Some(Value::RefList(already)) => already.clone(),
                    _ => Vec::new(),
                };
                if !verified.contains(&target) {
                    verified.push(target);
                }
                self.try_set(current, "verifiedRequirement", Value::RefList(verified));
                return;
            }
            scope = self.model.owner(current);
        }
    }
    pub(crate) fn try_set(&mut self, id: ElementId, prop: &str, value: Value) {
        if self.model.kind(id).feature(prop).is_some() {
            self.model.set(id, prop, value);
        }
    }
}

/// What a declaration with a relationship clause declares, as far as the
/// clause's metaclass turns on it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Declares {
    /// `classifier C`, `part def P`: a definition that is a classifier.
    Classifier,
    /// `type T`: a definition that is a type and no classifier.
    Type,
    /// A feature or a usage.
    Feature,
}

/// The relationship a declaration clause writes, and which of its ends is
/// the declaring element and which the one it names.
///
/// `:>` after a declaration is three relationships. `SuperclassingPart :
/// Classifier = SPECIALIZES ownedRelationship += OwnedSubclassification`
/// of a classifier; `SpecializationPart : Type = SPECIALIZES
/// ownedRelationship += OwnedSpecialization` of a type that is none --
/// KerML's `type T :> A;`, whose `OwnedSpecialization : Specialization =
/// GeneralType` has a `general` and no `superclassifier`, since neither
/// end need be a classifier; and a `Subsetting` of a feature.
fn relationship_for(
    part: SyntaxKind,
    declares: Declares,
) -> (ElementKind, &'static str, &'static str) {
    let is_definition = declares != Declares::Feature;
    match part {
        SyntaxKind::SUBSETTING if declares == Declares::Classifier => (
            ElementKind::Subclassification,
            "subclassifier",
            "superclassifier",
        ),
        SyntaxKind::SUBSETTING if is_definition => {
            (ElementKind::Specialization, "specific", "general")
        }
        SyntaxKind::SUBSETTING => (
            ElementKind::Subsetting,
            "subsettingFeature",
            "subsettedFeature",
        ),
        SyntaxKind::REDEFINITION => (
            ElementKind::Redefinition,
            "redefiningFeature",
            "redefinedFeature",
        ),
        SyntaxKind::REFERENCES => (
            ElementKind::ReferenceSubsetting,
            "referencingFeature",
            "referencedFeature",
        ),
        // `datatype N :> V, A intersects V, A;` -- a type written as
        // the union, intersection or difference of others, and
        // `feature chain chains source.target` a feature written as
        // the chain through them
        SyntaxKind::UNIONS_KW => (ElementKind::Unioning, "typeUnioned", "unioningType"),
        SyntaxKind::INTERSECTS_KW => (
            ElementKind::Intersecting,
            "typeIntersected",
            "intersectingType",
        ),
        SyntaxKind::DIFFERENCES_KW => (
            ElementKind::Differencing,
            "typeDifferenced",
            "differencingType",
        ),
        SyntaxKind::CHAINS_KW => (
            ElementKind::FeatureChaining,
            "featureChained",
            "chainingFeature",
        ),
        // `feature h2 ... disjoint from h1;` -- what a feature is
        // declared not to overlap. Written this way there is no
        // statement to hang it off, and until it was read the name
        // after `from` was looked at by nothing: a typo in one was a
        // model this toolchain called sound.
        SyntaxKind::DISJOINT_KW => (ElementKind::Disjoining, "typeDisjoined", "disjoiningType"),
        // `feature h inverse of g;` -- what `h` is the inverse of, which
        // fell through to the typing below and was read as `h : g`
        SyntaxKind::INVERSE_KW => (
            ElementKind::FeatureInverting,
            "featureInverted",
            "invertingFeature",
        ),
        // A cross subsetting is a subsetting, so the end that
        // declares it is its `subsettingFeature` like any other;
        // what it crosses to is the narrower name. Its
        // `crossingFeature` is derived from which feature owns it,
        // so nothing is stored for that.
        SyntaxKind::CROSSES_KW => (
            ElementKind::CrossSubsetting,
            "subsettingFeature",
            "crossedFeature",
        ),
        // `class B conjugates A;` -- the conjugation is owned by the
        // type that is conjugated, which is what tells it from
        // `conjugation c conjugate B conjugates A;`, where the
        // namespace owns it and B is not itself a conjugated type.
        SyntaxKind::CONJUGATES_KW => (ElementKind::Conjugation, "conjugatedType", "originalType"),
        // `member feature inCart : ShoppingCart featured by
        // Product_Account;` -- what features a feature, written
        // beside the declaration rather than as a statement of its
        // own. Without it the feature is featured by whatever owns
        // it, which is what it says the feature is *not*.
        SyntaxKind::FEATURED_KW => (ElementKind::TypeFeaturing, "featureOfType", "featuringType"),
        // relationship_parts only yields the kinds above plus TYPING
        _ => (ElementKind::FeatureTyping, "typedFeature", "type"),
    }
}
