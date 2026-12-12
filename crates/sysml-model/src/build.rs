//! Structural conversion from the syntax tree to model elements.
//!
//! Builds the ownership tree with element kinds and declared names for the
//! structural constructs (packages, definitions, usages, imports,
//! annotations). Relationships (typings, specializations, redefinitions) are
//! reified with resolved targets by `sysml-semantics`; expression trees are
//! not represented as elements.

use sysml_syntax::{unquote, Parse, SyntaxKind, SyntaxNode, TextRange};

use crate::{ElementId, ElementKind, Model, Role, Value, Vis};

/// Result of building one file into a model: the file's root elements and a
/// map from each created element back to the syntax node it came from.
pub struct Built {
    /// What the file declares at its top level, in the order it
    /// declares them.
    pub roots: Vec<ElementId>,
    /// The syntax node each element was built from, which is what puts a
    /// finding about an element back on the text that wrote it.
    pub source: Vec<(ElementId, SyntaxNode)>,
    /// The elements the expression builder stood up, in the order it
    /// made them. A `RequirementUsage` is a kind of `BooleanExpression`
    /// and a subject is a kind of parameter, so what an expression is
    /// cannot be told from the metaclass afterwards.
    pub expressions: Vec<ElementId>,
    /// Which notation the file was written in. The two share a syntax
    /// tree but not a set of metaclasses, so a node that names no kind
    /// becomes a different thing in each.
    dialect: sysml_syntax::Dialect,
}

/// Build a [`Model`] from a parsed source file. Returns the model and the
/// root elements (top-level members of the file).
pub fn build_model(parse: &Parse) -> (Model, Vec<ElementId>) {
    let mut model = Model::new();
    let built = build_into(&mut model, parse);
    (model, built.roots)
}

/// Build one parsed file into an existing model (multi-file workspaces).
pub fn build_into(model: &mut Model, parse: &Parse) -> Built {
    let mut built = Built {
        roots: Vec::new(),
        source: Vec::new(),
        expressions: Vec::new(),
        dialect: parse.dialect(),
    };
    let before = model.len();
    for child in parse.syntax().children() {
        build_node(model, &child, None, &mut built);
    }
    // what was kept of the text is in the language the file is in
    if built.dialect == sysml_syntax::Dialect::KerML {
        let kept: Vec<ElementId> = model
            .ids()
            .skip(before)
            .filter(|&it| {
                model.kind(it) == ElementKind::TextualRepresentation
                    && model.maybe(it, "language").and_then(Value::as_str) == Some("sysml")
                    && model.owner(it).is_some_and(|it| {
                        model.kind(it).is_a(ElementKind::Expression)
                            || model.kind(it).is_a(ElementKind::Import)
                    })
            })
            .collect();
        for it in kept {
            model.set(it, "language", Value::String("kerml".to_string()));
        }
    }
    built
}

/// Build one syntax node into the model, returning the element it became
/// where it became one.
fn build_node(
    model: &mut Model,
    node: &SyntaxNode,
    owner: Option<ElementId>,
    built: &mut Built,
) -> Option<ElementId> {
    use SyntaxKind::*;
    // `variant part optA;` parses as an anonymous usage carrying only the
    // prefix keywords, wrapped around the usage that carries the name.
    // The wrapper is nothing on its own: making an element of it puts a
    // nameless twin beside every variant and every directed occurrence.
    // What it says belongs to the declaration inside it, which reads it
    // back through `with_wrapper` and `usage_kind`.
    if is_prefix_wrapper(node) {
        for child in node.children() {
            if [DEFINITION, USAGE, CONNECTOR_STMT, CONTROL_STMT].contains(&child.kind()) {
                build_node(model, &child, owner, built);
            }
        }
        return None;
    }
    // `ResultExpressionMember : ResultExpressionMembership = MemberPrefix
    // ownedRelatedElement += OwnedExpression` -- `mass * speed` ending a
    // calculation body is the expression the body comes to, owned through
    // the one membership. `if c { ... }` structured control is not a
    // result.
    if node.kind() == EXPR_STMT && node.children().all(|child| child.kind() != BODY) {
        return result_expression(model, node, owner, built);
    }
    let kind = match node.kind() {
        PACKAGE => Some(package_kind(node)),
        DEFINITION => Some(definition_kind(node)),
        USAGE => Some(usage_kind(node, owner, model, built.dialect)),
        // `specialization s subtype A :> B;` and its kin relate two types
        // written elsewhere. They are relationships in their own right,
        // with names of their own, and nothing stood for them at all.
        RELATION_STMT => relation_kind(node),
        CONNECTOR_STMT => connector_kind(node),
        CONTROL_STMT => control_kind(node),
        IMPORT | EXPOSE => Some(import_kind(node)),
        // `dependency use from A to B;` -- a relationship in its own
        // right, with clients on one side of `to` and suppliers on the
        // other
        DEPENDENCY => Some(ElementKind::Dependency),
        // `flow f of Fuel from a to b` -- what the flow carries, which the
        // standard owns from the flow as a feature of its own
        PAYLOAD => Some(ElementKind::PayloadFeature),
        // an alias is a Membership whose memberElement is resolved later
        ALIAS => Some(ElementKind::Membership),
        // `ElementFilterMember : ElementFilterMembership = MemberPrefix
        // 'filter' ownedRelatedElement += OwnedExpression ';'` -- a
        // package that filters its members said so, and the model was
        // arriving with no sign of it
        FILTER => Some(ElementKind::ElementFilterMembership),
        DOCUMENTATION => Some(ElementKind::Documentation),
        COMMENT_ELEM => Some(ElementKind::Comment),
        REP => Some(ElementKind::TextualRepresentation),
        // `#Safety part def Boiler;` -- the prefix is a usage of its own and not
        // a spelling of the element it stands before.
        //
        // KerML writes the same thing and calls it a `MetadataFeature`, which is
        // what `MetadataUsage` specializes. Read as the usage, `#atom classifier
        // MyBike;` would be given the base the library states for a usage and so
        // have a second metaclass among its types beside the one it names, since
        // a `MetadataDefinition` is a `Metaclass`.
        METADATA_ANNOTATION | PREFIX_METADATA => Some(match built.dialect {
            sysml_syntax::Dialect::KerML => ElementKind::MetadataFeature,
            sysml_syntax::Dialect::SysML => ElementKind::MetadataUsage,
        }),
        _ => None,
    };

    let Some(kind) = kind else {
        // an `entry action a;` control statement wraps a declaration
        // without becoming an element of its own; what it wraps still
        // belongs to the owner
        if node.kind() == CONTROL_STMT {
            for child in node.children() {
                if matches!(child.kind(), DEFINITION | USAGE) {
                    build_node(model, &child, owner, built);
                }
            }
        }
        // other statements, filters, expressions: no structural element of
        // their own — their references are handled during name resolution
        return None;
    };
    let kind = in_dialect(kind, built.dialect);

    // `EnumerationUsageMember : VariantMembership = MemberPrefix
    // ownedRelatedElement += EnumeratedValue` -- every value written in an
    // enumeration body is one of its variants, whether or not it repeats
    // the `enum` keyword.
    let enumerated = kind.is_a(ElementKind::EnumerationUsage)
        && owner.is_some_and(|owner| model.kind(owner).is_a(ElementKind::EnumerationDefinition));
    // `then merge continue;` is one statement the abstract syntax makes two
    // elements of: the node the statement declares, and the succession its
    // leading `then` writes into it. `control_kind` answers with the
    // declaration, because that is what the rest of the flow refers to by
    // name -- so the succession is built here beside it, ahead of it in the
    // body.
    //
    // A leading `first` writes none: it names which step comes first and
    // nothing flows into it.
    if let Some(owner) = owner {
        if kind != ElementKind::SuccessionAsUsage
            && matches!(tokens(node).next(), Some(THEN_KW))
            && !leaves_a_state(node)
        {
            let flow = model.create(ElementKind::SuccessionAsUsage);
            model.add_owned(owner, flow);
            let composite = crate::membership_kind(model, flow)
                .is_a(ElementKind::FeatureMembership)
                && composes(ElementKind::SuccessionAsUsage, model.kind(owner));
            model.set(flow, "isComposite", Value::Bool(composite));
            built.source.push((flow, node.clone()));
            counts_source_end(model, flow, node, built);
        }
    }
    // `end owningEntities[1..*] feature owner : LegalEntity;` declares the
    // end `owner`, not `owningEntities`: the cross feature goes between the
    // `end` and the declaration, and the standard says where it lands --
    // "owned cross features are in the namespace of the owning association
    // ends, so their names are qualified by the name of the association
    // ends". So this element is the cross feature, and where it goes is not
    // known until the end it belongs to has been built.
    let crossed = crossing_declaration(node);
    let id = model.create(kind);
    built.source.push((id, node.clone()));
    if crossed.is_none() {
        match owner {
            Some(owner) => {
                // `RelationshipBody = ';' | '{' ( ownedRelationship +=
                // OwnedAnnotation )* '}'`: a relationship that is no
                // namespace is annotated rather than having members
                let relationship = model.kind(owner).is_a(ElementKind::Relationship)
                    && !model.kind(owner).is_a(ElementKind::Namespace);
                let holder = match relationship && kind.is_a(ElementKind::AnnotatingElement) {
                    true => {
                        let annotation = model.create(ElementKind::Annotation);
                        model.add_owned(owner, annotation);
                        model.set(annotation, "annotatedElement", Value::Ref(owner));
                        annotation
                    }
                    false => owner,
                };
                model.add_owned(holder, id);
            }
            None => built.roots.push(id),
        }
    }

    if let Some(name) = declared_name(node) {
        model.set(id, "declaredName", Value::String(name));
    }
    if let Some(visibility) = member_visibility(node)
        // `validateExposeVisibility` -- "an Expose always has protected
        // visibility", whether or not the source wrote one
        .or_else(|| kind.is_a(ElementKind::Expose).then_some(Vis::Protected))
    {
        model.set_member_visibility(id, visibility);
    }
    if let Some(role) = member_role(node).or_else(|| enumerated.then_some(Role::Variant)) {
        model.set_member_role(id, role);
        // A membership that is a parameter membership fixes the
        // direction of what it owns, and the notation writes it
        // nowhere: `subject s;` is what a requirement takes in.
        if let Some(direction) = crate::parameter_direction(role) {
            if kind.feature("direction").is_some() {
                model.set(id, "direction", Value::EnumLit(direction));
            }
        }
    }
    // `member feature g : B;` and the `[0..1]` of `end b2[0..1] feature b`
    // are members of the type they are written in without being features
    // of it: `TypeFeatureMember : OwningMembership` and
    // `OwnedCrossFeatureMember : OwningMembership`. The `member` is the
    // whole of the difference between the first and `feature g : B;`, so
    // it is kept here or nowhere.
    if crossed.is_some() || scope_has(node, MEMBER_KW) {
        model.set_owning_member(id);
    }
    if let Some(direction) = declared_direction(node) {
        if kind.feature("direction").is_some() {
            model.set(id, "direction", Value::EnumLit(direction));
        }
    }
    if let Some(short) = declared_short_name(node) {
        model.set(id, "declaredShortName", Value::String(short));
    }
    // `ref part r1 : Car;` in a package and `part myCar : Car;` beside
    // it are both referential, and only one of them said so
    if scope_has(node, REF_KW) {
        model.set_written_ref(id);
    }
    // The flags the notation writes as a keyword, and the standard
    // keeps as a property. Every one of these is a fact the source
    // stated: dropping it does not leave the model silent, it leaves it
    // saying `false` -- `variation part def` interchanged as one that
    // is not a variation.
    for (keyword, flag) in KEYWORD_FLAGS {
        if scope_has(node, keyword) && kind.feature(flag).is_some() {
            model.set(id, flag, Value::Bool(true));
        }
    }
    // Flags the specification states outright rather than leaving to a
    // keyword. A model carrying one of a pair without the other is one the
    // specification's own constraints reject:
    //
    // - `validateEnumerationDefinitionIsVariation` -- an enumeration
    //   definition is a variation, written `enum def` or not
    // - `validateDefinitionVariationIsAbstract` -- a variation is abstract
    // - `validateFeatureConstantIsVariable` -- a constant feature is a
    //   variable one whose value cannot change
    if kind.is_a(ElementKind::EnumerationDefinition) && kind.feature("isVariation").is_some() {
        model.set(id, "isVariation", Value::Bool(true));
    }
    for (stated, implied) in [("isVariation", "isAbstract"), ("isConstant", "isVariable")] {
        if model.flag(id, stated) && kind.feature(implied).is_some() {
            model.set(id, implied, Value::Bool(true));
        }
    }
    // `PortionUsage : OccurrenceUsage = ... portionKind = PortionKind ...
    // { isPortion = true }` -- `snapshot s : O;` says both which portion
    // it is and that it is one, and neither was arriving.
    for (keyword, portion) in [(SNAPSHOT_KW, "snapshot"), (TIMESLICE_KW, "timeslice")] {
        if scope_has(node, keyword) && kind.feature("portionKind").is_some() {
            model.set(id, "portionKind", Value::EnumLit(portion));
            model.set(id, "isPortion", Value::Bool(true));
        }
    }
    // `validateConnectionDefinitionIsSufficient` -- "a
    // ConnectionDefinition is always sufficient": everything that
    // connects the way it says is one of its connections, and the
    // specification states that rather than leaving it to a keyword.
    if kind.is_a(ElementKind::ConnectionDefinition) && kind.feature("isSufficient").is_some() {
        model.set(id, "isSufficient", Value::Bool(true));
    }
    // `nonunique` is the only one of these that turns a flag off: the
    // standard's default is that a feature's values are unique, and a
    // model saying they are not must not arrive saying they are.
    if scope_has(node, NONUNIQUE_KW) && kind.feature("isUnique").is_some() {
        model.set(id, "isUnique", Value::Bool(false));
    }
    // `not satisfy r by p;` asserts that it does not, which is the
    // opposite of what the drawing and the generated stub would say of
    // it otherwise. `assert not` negates in the same way.
    if scope_has(node, NOT_KW) && kind.feature("isNegated").is_some() {
        model.set(id, "isNegated", Value::Bool(true));
    }
    // `inv false { ... }` says the invariant never holds: `Invariant =
    // ... 'inv' ( 'true' | isNegated ?= 'false' )? ...`. Only the word
    // straight under the declaration says so; a `false` in its result is
    // an expression of its own.
    if has_token(node, FALSE_KW) && has_token(node, INV_KW) && kind.feature("isNegated").is_some() {
        model.set(id, "isNegated", Value::Bool(true));
    }
    // `end #original r1 : Req1;` -- what a connector relates, as opposed to
    // an ordinary feature it happens to own. A cross feature is written
    // after the same keyword and is not itself an end: what the `end`
    // says is an end is the declaration that follows it.
    if has_token(node, END_KW) && crossed.is_none() && kind.feature("isEnd").is_some() {
        model.set(id, "isEnd", Value::Bool(true));
        model.set_end_member(id);
    }
    // `part driver : Driver;` is something the owner is made of and
    // `ref part driver : Driver;` one it only refers to. The standard
    // keeps that on `isComposite`, with `isReference = not isComposite`
    // (KerML), and the graphical notation draws the two with the same
    // diamond -- filled for a composite feature membership, hollow for
    // a noncomposite one.
    if kind.feature("isComposite").is_some() {
        // `validateUsageIsReferential` -- "a Usage that is directed, an
        // end feature or has no featuringTypes must be referential".
        // `is_composite` reads the direction the source wrote; a
        // `subject` or a `return` is directed by the membership that
        // owns it instead, and is a parameter for the same reason.
        let directed = model.maybe(id, "direction").is_some();
        // Only a `FeatureMembership` features what it owns, and only
        // what is featured can be part of it. `variant action a1;` is
        // owned through a `VariantMembership`, so the variation is not
        // made of it -- `validateUsageIsReferential` says as much from
        // the other side, since a usage with no featuring type must be
        // referential.
        let composite = owner.is_some_and(|owner| {
            crate::membership_kind(model, id).is_a(ElementKind::FeatureMembership)
                && !directed
                && is_composite(node, kind, model.kind(owner))
        });
        // That rule is SysML's, of a `Usage`. A KerML feature is
        // composite where it says so and nowhere else --
        // `BasicFeaturePrefix = ... ( isComposite ?= 'composite' |
        // isPortion ?= 'portion' )? ...` -- and `in composite feature q;`
        // or a `composite feature p;` a package owns said so and arrived
        // saying it had not.
        let composite = match kind.is_a(ElementKind::Usage) {
            true => composite,
            false => scope_has(node, COMPOSITE_KW),
        };
        model.set(id, "isComposite", Value::Bool(composite));
    }
    // `port def P` defines two things. The standard has a
    // `PortDefinition` own exactly one `ConjugatedPortDefinition`,
    // named after it and related to it by a `PortConjugation`; the
    // notation writes `port p : ~P` to type a port by that one, so it
    // has to be an element of its own with that name rather than a
    // spelling of `P`.
    if kind == ElementKind::PortDefinition {
        if let Some(name) = model.name(id).map(str::to_string) {
            let conjugate = model.create(ElementKind::ConjugatedPortDefinition);
            model.add_owned(id, conjugate);
            model.set(conjugate, "declaredName", Value::String(format!("~{name}")));
            let conjugation = model.create(ElementKind::PortConjugation);
            model.add_owned(conjugate, conjugation);
            model.set(conjugation, "conjugatedType", Value::Ref(conjugate));
            model.set(conjugation, "originalType", Value::Ref(id));
            // the same pair under the names a port conjugation states
            // them by, which is what the constraints about one read
            model.set(conjugation, "originalPortDefinition", Value::Ref(id));
        }
    }
    if kind.is_a(ElementKind::Comment) {
        if let Some(body) = comment_body(node) {
            model.set(id, "body", Value::String(body));
        }
        // `comment C locale "en-GB" /* ... */` says which language its
        // prose is written in, and `Comment::locale` is where the
        // standard keeps that.
        if let Some(locale) = string_token(node) {
            model.set(id, "locale", Value::String(locale));
        }
    }
    // `import all P::*` brings in what is private as well, and `import
    // P::**` everything nested under what it names. Neither was
    // arriving, so both went out as the plain import they are not.
    if kind.is_a(ElementKind::Import) {
        // An import that does not say `all` brings in only what is
        // public, and saying nothing is not the same as not knowing.
        // `expose` says it either way: `validateExposeIsImportAll` --
        // "an Expose is always an import of everything" -- and a view
        // that showed only the public members of what it is pointed at
        // would leave the rest out of the drawing.
        let everything = has_token(node, ALL_KW) || kind.is_a(ElementKind::Expose);
        model.set(id, "isImportAll", Value::Bool(everything));
        // `import Lib::*[@Meta];` is not an import of `Lib`: "a filtered
        // import is equivalent to importing an implicit package that then
        // both imports the given imported membership or namespace and has
        // all the given filter conditions" (KerML 7.2.5.4). `FilterPackage
        // : Package = ownedRelationship += FilterPackageImport (
        // ownedRelationship += FilterPackageMember )+`, and the import
        // written is a `NamespaceImport` of that package, which it owns.
        // Written as the plain import of `Lib`, the export said every
        // member of `Lib` arrives, whatever the brackets kept out.
        let imports = match is_filtered(node) {
            true => filter_package(model, node, id, everything, built),
            false => id,
        };
        // in the name and not in the filter, where `**` is a power:
        // `import A::*[@M and M::n ** 2 > 4];`
        if node
            .children()
            .filter(|child| child.kind() == QUALIFIED_NAME)
            .any(|name| has_token(&name, STAR_STAR))
        {
            model.set(imports, "isRecursive", Value::Bool(true));
        }
    }
    if kind == ElementKind::TextualRepresentation {
        if let Some(lang) = string_token(node) {
            model.set(id, "language", Value::String(lang));
        }
        // `textual-representation-node` shows the language *and* the
        // text: a `rep` that says which language it is in and not what
        // it says is a representation of nothing.
        if let Some(body) = comment_body(node) {
            model.set(id, "body", Value::String(body));
        }
    }
    // `expose P::Thing;` says what it exposes and `filter @Safety;` what
    // it filters by, and a view listing neither says only that it exposes
    // and filters something. Both are kept as the text the author wrote,
    // which is what the compartment shows.
    if kind.is_a(ElementKind::Expose) {
        if let Some(qname) = node
            .children()
            .find(|child| child.kind() == SyntaxKind::QUALIFIED_NAME)
        {
            represent_textually(model, id, qname.text().to_string().trim());
        }
    }
    if kind == ElementKind::ElementFilterMembership {
        if let Some(written) = node.children().find(|child| child.kind() != BODY) {
            // `filter @Safety;` filters by what the expression comes to,
            // and the membership names it outright: without that the
            // model owns an expression and says nothing about what it is.
            // Built as the tree it is, `@Safety` invokes
            // `BaseFunctions::'@'` and comes to a boolean, which is what
            // `validateElementFilterMembershipConditionIsBoolean` reads.
            let condition = value_expression(model, id, &written, built);
            model.set(id, "condition", Value::Ref(condition));
        }
    }
    if kind == ElementKind::TransitionUsage {
        // What a transition waits for is an accept action of its own, and the
        // payload written after the keyword is that action's first parameter.
        //
        // `validateTransitionUsageParameters` -- "a TransitionUsage must have at
        // least one owned input parameter and, if it has a triggerAction, it must
        // have at least two". The first is the occurrence it transitions from;
        // the second is what the trigger accepted, which subsets the trigger's
        // own payload parameter.
        let occurrence = model.create(ElementKind::ReferenceUsage);
        model.add_owned(id, occurrence);
        model.set(occurrence, "direction", Value::EnumLit("in"));
        if let Some(window) = crate::trigger_clause(node) {
            let accepted = model.create(ElementKind::ReferenceUsage);
            model.add_owned(id, accepted);
            model.set(accepted, "direction", Value::EnumLit("in"));
            let trigger = model.create(ElementKind::AcceptActionUsage);
            model.add_owned(id, trigger);
            let payload = reify_accept_payload(model, node, window, trigger, built);
            reify_action_arguments(
                model,
                node,
                window,
                trigger,
                ElementKind::AcceptActionUsage,
                payload,
                built,
            );
            model.set(id, "triggerAction", Value::RefList(vec![trigger]));
            if let Some(payload) = payload {
                let subsetting = model.create(ElementKind::Subsetting);
                model.add_owned(accepted, subsetting);
                model.set(subsetting, "subsettingFeature", Value::Ref(accepted));
                model.set(subsetting, "subsettedFeature", Value::Ref(payload));
                // `checkTransitionUsagePayloadSpecialization` implies it; nothing
                // writes it
                model.set(subsetting, "isImplied", Value::Bool(true));
                model.set(accepted, "isImpliedIncluded", Value::Bool(true));
            }
        }
        reify_guard(model, node, id, built);
        reify_effect(model, node, id, built);
        // A transition is not a connector: what it relates it relates
        // through a `Succession` of its own, which is what
        // `validateTransitionUsageSuccession` asks for. Name resolution
        // fills in the two ends, which are the transition's own.
        //
        // `TransitionSuccessionMember : OwningMembership =
        // ownedRelatedElement += TransitionSuccession` -- a member of the
        // transition and no feature of it, which is how the library's
        // own interchange file owns the one in `aTransition`.
        let succession = model.create(ElementKind::SuccessionAsUsage);
        model.add_owned(id, succession);
        model.set_owning_member(succession);
    }
    let payload = (kind == ElementKind::AcceptActionUsage)
        .then(|| reify_accept_payload(model, node, node.text_range(), id, built))
        .flatten();
    reify_action_arguments(model, node, node.text_range(), id, kind, payload, built);
    // The condition is what an `if` or a loop node is about, and it was being
    // read and dropped.
    // A `for` loop's variable is written first and is the first feature the
    // loop owns, which is what `validateForLoopActionUsageLoopVariable` asks
    // of it.
    if kind == ElementKind::ForLoopActionUsage {
        reify_loop_variable(model, node, id);
    }
    if structured_node(kind) {
        reify_condition(model, node, id, built);
    }
    // `connect [1] lugNutPort ::> wheel.lugNutPort to ...` and `connect ([5]
    // p1, [6] p2)` write the ends themselves, and what is in brackets is
    // never the end's own: `ConnectorEnd = OwnedCrossMultiplicityMember? (
    // declaredName = NAME REFERENCES )? ownedReferenceSubsetting` has no
    // place for one. It is the cross multiplicity, as it is before an end
    // written as a plain name, and the end is one thing like every other.
    // Built as its own, the `[5]` said the end was five things, which no end
    // may be.
    if declares_an_end(model, node, owner) {
        if let Some(clause) = crossing_clause(node) {
            cross_multiplicity(model, id, &clause, built);
        }
        counts_one(model, id, built.dialect);
    } else if kind.feature("multiplicity").is_some() {
        reify_multiplicity(model, node, id, built);
    }
    if kind == ElementKind::SuccessionAsUsage {
        counts_source_end(model, id, node, built);
    }
    if counts_its_ends(kind) {
        reify_cross_multiplicities(model, node, id, built);
    }
    // every feature, not only the usages SysML layers on them: the
    // standard puts a `FeatureValue` on `Feature`, and KerML writes
    // `feature x = 5;` as readily as SysML writes `attribute x = 5;`
    //
    // An assignment is the exception: `assign x := 1;` gives the value to
    // `x`, and reading it as the assignment's own value says the action
    // itself is one. So is a binding: the `= a.m` of `bind w.h = a.m;` is
    // the second of the two features it binds, which name resolution
    // reifies as its end, and read as a value as well it gave the
    // connector a third thing to relate.
    //
    // And the `:= 0` of `transition first a do assign t := 0 then b;` is
    // what its effect assigns, not a value of the transition.
    let assigns_on_the_way = kind == ElementKind::TransitionUsage && has_token(node, ASSIGN_KW);
    if kind.is_a(ElementKind::Feature)
        && !kind.is_a(ElementKind::AssignmentActionUsage)
        && !kind.is_a(ElementKind::BindingConnector)
        && !assigns_on_the_way
    {
        reify_feature_value(model, node, id, built);
    }

    // recurse into the element's body, parameter list and nested
    // declarations (`end x [1..*] feature y : T;`)
    for child in node.children() {
        match child.kind() {
            BODY | PARAM_LIST => {
                // What a structured control node writes in braces is one parameter handed
                // to it, not members of the node itself: `inputParameters()->size() = 2`
                // counts a `for` loop's sequence and its body, however many statements
                // the body is written with.
                // And the body before the `then` of a transition is the
                // effect's.
                let carried = match model.maybe(id, "effectAction") {
                    Some(Value::RefList(all)) if goes_on(&child) => all.first().copied(),
                    _ => None,
                };
                let under = body_parameter(model, id, &child).or(carried).unwrap_or(id);
                for member in child.children() {
                    // `loop { ... } until c;` is one node written as two statements, and what
                    // the `until` asks belongs to the loop before it -- a second loop
                    // standing for it says the flow repeats twice over. That loop is the last
                    // thing built here: `then action aLoop while c { ... }` writes the
                    // succession as the statement and leaves the loop beside it.
                    if let Some(repeats) =
                        loop_before(model, under).filter(|_| closes_a_loop(&member))
                    {
                        reify_condition(model, &member, repeats, built);
                        continue;
                    }
                    let made = build_node(model, &member, Some(under), built);
                    // `connect ( cause1 ::> causer1, cause2 ::> causer2 )`
                    // writes each end in the list, named and referring
                    if child.kind() == PARAM_LIST
                        && kind.is_a(ElementKind::Connector)
                        && member.children().any(|it| it.kind() == REFERENCES)
                    {
                        if let Some(end) = made {
                            takes_the_end_role(model, end);
                        }
                    }
                }
            }
            PAYLOAD | PREFIX_METADATA => {
                build_node(model, &child, Some(id), built);
            }
            // `if c { ... } else if d { ... }` hands the second `if` to the
            // first as its else branch: `IfNodeParameterMember :
            // ParameterMembership = ownedRelatedElement += IfNode`. It is the
            // only statement the parser nests in another.
            // `end x bind a = b;`: the connector the end is, which owns
            // the cross feature written before its word
            CONNECTOR_STMT | CONTROL_STMT if crossed.as_ref().is_some_and(|it| *it == child) => {
                if let Some(end) = build_node(model, &child, owner, built) {
                    model.set(end, "isEnd", Value::Bool(true));
                    takes_the_cross_feature(model, end, id, node);
                }
            }
            CONTROL_STMT if kind == ElementKind::IfActionUsage => {
                if let Some(branch) = build_node(model, &child, Some(id), built) {
                    model.set(branch, "direction", Value::EnumLit("in"));
                    model.set(branch, "isComposite", Value::Bool(false));
                }
            }
            // `then action b;` writes the declaration inside the
            // succession it starts, but what it declares belongs to the
            // enclosing scope, not one level in. An anonymous prefix
            // wrapper does the same and never gets this far: it is not
            // an element, so its children were hoisted on the way in.
            DEFINITION | USAGE => {
                // The declaration after a cross feature is the end the
                // source declared: it stands where this element would
                // have, and owns the cross feature written before it.
                if crossed.as_ref().is_some_and(|it| *it == child) {
                    if let Some(end) = build_node(model, &child, owner, built) {
                        takes_the_cross_feature(model, end, id, node);
                    }
                    continue;
                }
                // `loop action charging { ... }` gives the body a name:
                // `ActionBodyParameter : ActionUsage = ( 'action'
                // UsageDeclaration? )? '{' ActionBodyItem* '}'`, and
                // `charging.monitor` is read through it. What a
                // structured node is handed belongs to it however it
                // was written; a step of the flow does not.
                let handed = handed_body(model.kind(id), &child);
                // `transition t first a do action beep : Beep then b;`
                // declares what the transition does on the way across,
                // and the transition owns it: `EffectBehaviorMember :
                // TransitionFeatureMembership = kind = 'effect'
                // ownedRelatedElement += EffectBehaviorUsage`. Hoisted
                // with a step of the flow, it read as a `do` of the
                // state around it, and two transitions doing `action D`
                // declared two members of one name there.
                let effect = kind == ElementKind::TransitionUsage && declares_effect(&child);
                // an end a succession declares is the succession's, however
                // the statement opens: `first [1] q ::> a then b;`
                // and so is one written with no keyword at all: `first d
                // ::> a then e ::> b;`, where `then action e ::> b;`
                // declares a step beside it
                // -- and the end a transition's succession runs to, `first a
                // if g then x ::> b;`: `TransitionSuccession = ...
                // ownedRelationship += ConnectorEndMember`
                let transition = kind == ElementKind::TransitionUsage;
                let ends = (kind.is_a(ElementKind::Connector) || transition)
                    && writes_an_end(&child)
                    && (crossing_clause(&child).is_some()
                        || !child
                            .children_with_tokens()
                            .filter_map(|it| it.into_token())
                            .any(|it| !it.kind().is_trivia()));
                let parent = if handed || effect || ends || node.kind() != CONTROL_STMT {
                    Some(id)
                } else {
                    owner
                };
                let made = build_node(model, &child, parent, built);
                if let Some(action) = made.filter(|_| effect) {
                    model.set(id, "effectAction", Value::RefList(vec![action]));
                }
                // `connect [1] lugNutPort ::> wheel.lugNutPort to ...`
                // writes the end itself: `ConnectorEnd : Feature = (
                // OwnedCrossMultiplicityMember )? ( declaredName = NAME
                // REFERENCES )? OwnedReferenceSubsetting`. The
                // declaration is the end the connector relates through,
                // and read as a member of it the connector related
                // nothing at all.
                // -- and only that: `then individual requirement r ::> q;`
                // declares a step beside the succession, as `then action
                // b;` does, for `ConnectorEnd` writes no kind
                if ends && child.children().any(|it| it.kind() == REFERENCES) {
                    if let Some(end) = made {
                        takes_the_end_role(model, end);
                    }
                }
                if let Some(parameter) = made.filter(|_| handed) {
                    model.set(parameter, "direction", Value::EnumLit("in"));
                    model.set(parameter, "isComposite", Value::Bool(false));
                }
            }
            _ => {}
        }
    }
    Some(id)
}

/// Whether the `then` of its statement is still to come after a body.
fn goes_on(body: &SyntaxNode) -> bool {
    std::iter::successors(body.next_sibling_or_token(), |it| {
        it.next_sibling_or_token()
    })
    .any(|it| it.kind() == SyntaxKind::THEN_KW)
}

/// The loop an `until` written next closes, where the statement before
/// it left one.
fn loop_before(model: &Model, under: ElementId) -> Option<ElementId> {
    model
        .owned(under)
        .last()
        .copied()
        .filter(|&it| model.kind(it) == ElementKind::WhileLoopActionUsage)
}

/// Whether a statement is the `until` clause that closes the loop written
/// before it, rather than a loop of its own.
fn closes_a_loop(node: &SyntaxNode) -> bool {
    node.kind() == SyntaxKind::CONTROL_STMT && tokens(node).next() == Some(SyntaxKind::UNTIL_KW)
}

/// Reify a `[4]` or `[0..*]` clause as the `MultiplicityRange` the
/// standard stores: an owned range whose bounds are literal expressions,
/// referenced from the element's `multiplicity`.
///
/// A single bound is recorded as the range's `bound`, two as `lowerBound`
/// and `upperBound` -- the shape the written text has, with the KerML
/// reading left to the consumer.
fn reify_multiplicity(model: &mut Model, node: &SyntaxNode, owner: ElementId, built: &mut Built) {
    use SyntaxKind::*;
    // `part x [0..*]` writes the clause as a node of its own. A control
    // statement writes the same thing where an index would go -- `then
    // timeslice ownership[0..*]`. Either way a two-ended range arrives
    // whole, as one `..` expression rather than as bounds either side of
    // it, so it is opened up to be read the one way; any other expression
    // is one bound.
    // A connector's own multiplicity is written with its declaration, and
    // what follows the keyword that introduces its ends counts an end:
    // `connect [1] p1 to [0..*] p2;` writes `ConnectorEnd = (
    // ownedRelationship += OwnedCrossMultiplicityMember )? ...` twice and
    // says nothing of how many connections there are. Read as the
    // connector's, the `[1]` made the connection one of exactly one.
    //
    // Nor is the `[3]` of `interface [3] p1 to [4] p2;`, which writes no
    // keyword before its first end: `InterfaceUsageDeclaration = ... |
    // InterfacePart`, and KerML's `connector [1] a to b;` likewise. What
    // stands right before an end's name counts that end.
    let connector = model.kind(owner).is_a(ElementKind::Connector);
    let counted = counts_its_ends(model.kind(owner));
    // nor is what an `accept` writes of its payload, nor the `[1]` of
    // `[1] then b;`, which counts the end the succession runs from:
    // `TargetSuccession = ownedRelationship += SourceEndMember 'then' ...`
    let of_payload = payload_clauses(node, node.text_range());
    let before_then = |clause: &SyntaxNode| {
        std::iter::successors(clause.next_sibling_or_token(), |it| {
            it.next_sibling_or_token()
        })
        .find(|it| !it.kind().is_trivia())
        .is_some_and(|it| it.kind() == THEN_KW)
    };
    // and nor the `[3]` of `then [3] merge m;`, which the statement that
    // declares the node writes of the end its succession runs from
    let after_then = |clause: &SyntaxNode| {
        node.kind() == CONTROL_STMT
            && std::iter::successors(clause.prev_sibling_or_token(), |it| {
                it.prev_sibling_or_token()
            })
            .find(|it| !it.kind().is_trivia())
            .is_some_and(|it| it.kind() == THEN_KW)
    };
    let own_clause = node
        .children_with_tokens()
        .take_while(|part| !(connector && introduces_connector_end(part.kind())))
        .filter_map(|part| part.into_node())
        .filter(|child| !(counted && counts_an_end(child)))
        .filter(|child| !of_payload.contains(child) && !before_then(child) && !after_then(child))
        .find(|child| child.kind() == MULTIPLICITY);
    let written: Vec<sysml_syntax::SyntaxElement> = match own_clause {
        Some(clause) => clause.children_with_tokens().collect(),
        None if connector => return,
        None if node.kind() == CONTROL_STMT => {
            // what counts a step is an index on its name; the unit of
            // `accept after 5 [s]`, and a bracket in a guard or a value,
            // belong to the expression they are written in
            let counts_a_step = |indexed: &SyntaxNode| {
                let named = indexed
                    .children()
                    .next()
                    .is_some_and(|base| base.kind() == NAME_REF);
                let after = std::iter::successors(indexed.prev_sibling_or_token(), |it| {
                    it.prev_sibling_or_token()
                })
                .find(|it| !it.kind().is_trivia())
                .map(|it| it.kind());
                named
                    && !matches!(
                        after,
                        Some(AT_KW | AFTER_KW | WHEN_KW | IF_KW | VIA_KW | EQ | COLON_EQ | TO_KW)
                    )
            };
            let Some(indexed) = node
                .children()
                .find(|child| child.kind() == INDEX_EXPR && counts_a_step(child))
            else {
                return;
            };
            indexed
                .children_with_tokens()
                .skip_while(|part| part.kind() != L_BRACKET)
                .collect()
        }
        None => return,
    };
    reify_range(model, written, owner, built);
}

/// Stand up the range a multiplicity clause writes, as `owner`'s.
fn reify_range(
    model: &mut Model,
    written: Vec<sysml_syntax::SyntaxElement>,
    owner: ElementId,
    built: &mut Built,
) {
    use SyntaxKind::*;
    let written: Vec<sysml_syntax::SyntaxElement> =
        written.into_iter().flat_map(opened_ranges).collect();
    // `multiplicity mm [1..*];` declares the range the brackets write,
    // which holds its bounds itself
    let range = if model.kind(owner).is_a(ElementKind::MultiplicityRange) {
        owner
    } else {
        let range = model.create(ElementKind::MultiplicityRange);
        model.add_owned(owner, range);
        model.set(owner, "multiplicity", Value::Ref(range));
        range
    };

    // How many bounds there are is what the brackets say, not how many
    // of them we could read. Dropping one changes what the others mean:
    // `[1..18446744073709551615]` would arrive as a lone `1` and be read
    // as exactly one, and so would `[-1]`. A bound with no shape here is
    // kept as the text it was written as, which every consumer already
    // treats as a bound it does not know.
    let mut segments: Vec<Vec<sysml_syntax::SyntaxElement>> = vec![Vec::new()];
    for part in written {
        match part.kind() {
            L_BRACKET | R_BRACKET | WHITESPACE | LINE_NOTE | BLOCK_NOTE => {}
            DOT_DOT => segments.push(Vec::new()),
            _ => segments.last_mut().expect("there is always one").push(part),
        }
    }
    let bounds: Vec<ElementId> = if segments.iter().all(Vec::is_empty) {
        Vec::new() // `[]`, which says nothing
    } else {
        segments
            .iter()
            .map(|segment| bound_expression(model, range, segment, built))
            .collect()
    };
    match bounds.as_slice() {
        [only] => {
            model.set(range, "bound", Value::Ref(*only));
        }
        [lower, upper] => {
            model.set(range, "lowerBound", Value::Ref(*lower));
            model.set(range, "upperBound", Value::Ref(*upper));
        }
        _ => {}
    }
}

/// Whether a connector's ends may each be counted where they are written.
///
/// `ConnectorEnd = ( ownedRelationship += OwnedCrossMultiplicityMember )?
/// ...` in either language; a flow's ends are `FlowEnd`s, which the grammar
/// gives no multiplicity, so what a flow writes in brackets is its own.
fn counts_its_ends(kind: ElementKind) -> bool {
    kind.is_a(ElementKind::Connector) && !kind.is_a(ElementKind::Flow)
}

/// The end a multiplicity clause is written right before: the `p1` of
/// `connect [1] p1 to [0..*] p2;`, or the declaration `lugNutPort ::>
/// wheel.lugNutPort` of `connect [1] lugNutPort ::> wheel.lugNutPort to
/// ...`.
fn end_counted(clause: &SyntaxNode) -> Option<SyntaxNode> {
    if clause.kind() != SyntaxKind::MULTIPLICITY {
        return None;
    }
    std::iter::successors(clause.next_sibling_or_token(), |it| {
        it.next_sibling_or_token()
    })
    .find(|it| !it.kind().is_trivia())?
    .into_node()
    .filter(|it| {
        matches!(it.kind(), SyntaxKind::NAME_REF | SyntaxKind::PATH_EXPR) || writes_an_end(it)
    })
}

/// Whether a multiplicity clause is written right before an end.
fn counts_an_end(clause: &SyntaxNode) -> bool {
    end_counted(clause).is_some()
}

/// Whether a declaration written among a connector's ends, rather than in
/// its body, is one of them: `( declaredName = NAME REFERENCES )?
/// ownedReferenceSubsetting`, which is the only declaration the grammar
/// lets an end be. `[5] p1` in an n-ary list is one as well -- the
/// subsetting written with no name before it.
fn writes_an_end(node: &SyntaxNode) -> bool {
    // -- not the declaration after `end` and a cross feature, `end [1]
    // feature s references src;`, which is a member of the body and whose
    // `[1]` is the cross feature's
    node.kind() == SyntaxKind::USAGE
        && node.parent().is_some_and(|it| {
            it.kind() != SyntaxKind::BODY && crossing_declaration(&it).as_ref() != Some(node)
        })
        && node
            .children()
            .any(|it| it.kind() == SyntaxKind::REFERENCES)
}

/// Whether `node` declares one of the ends of the connector it is built
/// under, counted where it is written.
fn declares_an_end(model: &Model, node: &SyntaxNode, owner: Option<ElementId>) -> bool {
    owner.is_some_and(|it| counts_its_ends(model.kind(it))) && writes_an_end(node)
}

/// The cross multiplicity written for an end its connector declares: inside
/// the declaration where the n-ary list puts it (`([5] p1, ...)`), and in
/// front of it where the binary form does (`connect [1] e ::> a to ...`).
fn crossing_clause(end: &SyntaxNode) -> Option<SyntaxNode> {
    end.children()
        .find(|it| it.kind() == SyntaxKind::MULTIPLICITY)
        .or_else(|| {
            std::iter::successors(end.prev_sibling_or_token(), |it| it.prev_sibling_or_token())
                .find(|it| !it.kind().is_trivia())?
                .into_node()
                .filter(|it| it.kind() == SyntaxKind::MULTIPLICITY)
        })
}

/// Stand up one cross multiplicity under `holder`: a feature of no name
/// owning the range, through a plain membership.
fn cross_multiplicity(
    model: &mut Model,
    holder: ElementId,
    clause: &SyntaxNode,
    built: &mut Built,
) {
    let cross = model.create(ElementKind::Feature);
    model.add_owned(holder, cross);
    model.set_owning_member(cross);
    built.source.push((cross, clause.clone()));
    reify_range(model, clause.children_with_tokens().collect(), cross, built);
}

/// An end is one thing, and SysML says so with a multiplicity of the
/// end's own that the notation writes nowhere.
///
/// `validateFeatureEndMultiplicity` -- "if a Feature has isEnd = true, then
/// it must have multiplicity 1..1". The reference implementation's
/// interchange files give every end a SysML connector writes a
/// `Multiplicity` with no bounds of its own, which subsets
/// `Base::exactlyOne` by implication; an end KerML writes owns none.
/// Name resolution says what this one subsets, and gives the ends it
/// makes for plain names the same; an end written as a declaration is
/// made here. A `MultiplicityRange` of two literal ones stood here, as
/// if the text had written `[1..1]`.
fn counts_one(model: &mut Model, end: ElementId, dialect: sysml_syntax::Dialect) {
    if dialect == sysml_syntax::Dialect::SysML {
        let one = model.create(ElementKind::Multiplicity);
        model.add_owned(end, one);
    }
}

/// The multiplicity a succession writes of the end it runs from, stood
/// up under the succession until name resolution makes that end.
///
/// `SourceEnd : ReferenceUsage = ( ownedRelationship += OwnedMultiplicity
/// )?` -- the `[1]` of `then [1] occurrence c;` (`SourceSuccessionMember`)
/// and of `[1] then b;` (`TargetSuccession = ownedRelationship +=
/// SourceEndMember 'then' ...`) is the source end's own multiplicity, a
/// range it owns outright, and no cross multiplicity: that is what stands
/// before an end that is named, `first [1] a then [0..1] b`.
fn counts_source_end(
    model: &mut Model,
    succession: ElementId,
    node: &SyntaxNode,
    built: &mut Built,
) {
    use SyntaxKind::*;
    let beside = |clause: &SyntaxNode, forward: bool| {
        let step = |it: &sysml_syntax::SyntaxElement| match forward {
            true => it.next_sibling_or_token(),
            false => it.prev_sibling_or_token(),
        };
        std::iter::successors(step(&clause.clone().into()), step)
            .find(|it| !it.kind().is_trivia())
            .map(|it| it.kind())
    };
    let Some(clause) = node.children().find(|clause| {
        clause.kind() == MULTIPLICITY
            && !counts_an_end(clause)
            && (beside(clause, true) == Some(THEN_KW) || beside(clause, false) == Some(THEN_KW))
    }) else {
        return;
    };
    let range = model.create(ElementKind::MultiplicityRange);
    model.add_owned(succession, range);
    built.source.push((range, clause.clone()));
    reify_range(model, clause.children_with_tokens().collect(), range, built);
}

/// Stand up the cross multiplicity written before each end a connector
/// names: `connect [1] p1 to [0..*] p2;` says that one `p1` goes with any
/// number of `p2`s, and nothing about how many connections there are.
///
/// `OwnedCrossMultiplicityMember : OwningMembership = ownedRelatedElement
/// += OwnedCrossMultiplicity` and `OwnedCrossMultiplicity : Feature =
/// ownedRelationship += OwnedMultiplicity`: a feature of no name that
/// holds the range, owned by the end through a plain membership. The end
/// it belongs to is only made once its name has resolved, so the feature
/// is the connector's until then -- the clause it was built from is what
/// says which end takes it.
fn reify_cross_multiplicities(
    model: &mut Model,
    node: &SyntaxNode,
    connector: ElementId,
    built: &mut Built,
) {
    // an end written as a declaration is built with the connector, and
    // takes the one written in front of it as it is built
    for clause in node
        .children()
        .filter(|clause| end_counted(clause).is_some_and(|end| !writes_an_end(&end)))
    {
        cross_multiplicity(model, connector, &clause, built);
    }
}

/// Whether a keyword written in a connector introduces the ends it
/// relates: `connect a to b`, `bind a = b`, `allocate a to b`, KerML's
/// `connector from a to b`, `succession first a then b`.
fn introduces_connector_end(kind: SyntaxKind) -> bool {
    use SyntaxKind::*;
    matches!(
        kind,
        CONNECT_KW | BIND_KW | ALLOCATE_KW | FROM_KW | TO_KW | FIRST_KW | THEN_KW | EQ
    )
}

/// A part of a multiplicity with every `..` in it laid out flat:
/// `[1..2..3]` reads as `(1..2)..3`, and is three bounds all the same,
/// which fit no range.
fn opened_ranges(part: sysml_syntax::SyntaxElement) -> Vec<sysml_syntax::SyntaxElement> {
    match part.as_node() {
        Some(range)
            if range.kind() == SyntaxKind::BINARY_EXPR && has_token(range, SyntaxKind::DOT_DOT) =>
        {
            range
                .children_with_tokens()
                .flat_map(opened_ranges)
                .collect()
        }
        _ => vec![part],
    }
}

/// One bound of a multiplicity range, as the element it denotes. A
/// bound of one plain token is the literal it spells, and one that names
/// something -- `count`, `count + 1` -- is the expression it is written
/// as, built like any other value so that its names are looked up.
/// Anything else -- a number too large for the model's integers, a
/// minus sign where a natural belongs, or nothing at all -- is an
/// expression kept as the text it was written as.
fn bound_expression(
    model: &mut Model,
    range: ElementId,
    segment: &[sysml_syntax::SyntaxElement],
    built: &mut Built,
) -> ElementId {
    use SyntaxKind::*;
    let written: String = segment.iter().map(|part| part.to_string()).collect();
    let node = match segment {
        [only] => only.as_node(),
        _ => None,
    };
    let single = match (segment, node) {
        ([only], None) => only.as_token().map(|token| token.kind()),
        (_, Some(literal)) if literal.kind() == LITERAL => {
            literal.first_token().map(|token| token.kind())
        }
        _ => None,
    };
    if let Some(expression) = node.filter(|_| single.is_none()) {
        if expression.descendants().any(|it| it.kind() == NAME_REF) {
            return value_expression(model, range, expression, built);
        }
    }
    // `[1.5]` and `["a"]` count nothing, which the rules say of the literal
    // they are
    let literal = node.and_then(|it| literal_value(it).map(|(kind, _)| (it, kind)));
    if let Some((literal, kind)) = literal {
        if kind != ElementKind::LiteralInteger && kind != ElementKind::LiteralInfinity {
            return value_expression(model, range, literal, built);
        }
    }
    let (kind, value) = match single {
        Some(DECIMAL) => match written.parse() {
            Ok(int) => (ElementKind::LiteralInteger, Value::Int(int)),
            Err(_) => (
                ElementKind::FeatureReferenceExpression,
                Value::String(written.clone()),
            ),
        },
        Some(STAR) => (ElementKind::LiteralInfinity, Value::Bool(true)),
        // `[count]` -- a named bound is an expression, kept as text the
        // way a transition guard is
        _ => (
            ElementKind::FeatureReferenceExpression,
            Value::String(written.clone()),
        ),
    };
    let bound = model.create(kind);
    model.add_owned(range, bound);
    match kind {
        ElementKind::LiteralInteger => {
            model.set(bound, "value", value);
        }
        ElementKind::FeatureReferenceExpression => {
            refers_through(model, bound, kind);
            if let Value::String(text) = value {
                represent_textually(model, bound, &text);
            }
        }
        // `LiteralInfinity` has no value of its own: being one says it all
        _ => {}
    }
    bound
}

/// Reify an `= 1200.0`, `default = x` or `:= "boot"` clause as the
/// `FeatureValue` membership the standard stores: it owns the value
/// expression and says whether the value is a default or an initial one.
fn reify_feature_value(model: &mut Model, node: &SyntaxNode, owner: ElementId, built: &mut Built) {
    let of_payload = payload_clauses(node, node.text_range());
    let Some(clause) = node
        .children()
        .find(|child| child.kind() == SyntaxKind::VALUE && !of_payload.contains(child))
    else {
        return;
    };
    reify_value_clause(model, &clause, owner, built);
}

/// [`reify_feature_value`], of one clause.
fn reify_value_clause(model: &mut Model, clause: &SyntaxNode, owner: ElementId, built: &mut Built) {
    use SyntaxKind::*;
    let membership = model.create(ElementKind::FeatureValue);
    model.add_owned(owner, membership);
    model.set(membership, "featureWithValue", Value::Ref(owner));
    if has_token(clause, DEFAULT_KW) {
        model.set(membership, "isDefault", Value::Bool(true));
    }
    if has_token(clause, COLON_EQ) {
        model.set(membership, "isInitial", Value::Bool(true));
        // And nothing more: `FeatureValue = ... | isInitial ?= ':=' ...`
        // sets nothing on the feature. Whether it may vary is its own
        // to say -- `var` in KerML, and of a SysML usage what
        // `deriveUsageMayTimeVary` works out from where it stands -- and
        // `validateFeatureValueIsInitial` is there to report the initial
        // value of one that may not.
    }

    let Some(written) = clause
        .children()
        .find(|child| !matches!(child.kind(), BODY))
    else {
        return;
    };
    let expression = value_expression(model, membership, &written, built);
    model.set(membership, "value", Value::Ref(expression));
}

/// The expression a feature value holds, as the tree of elements the
/// abstract syntax has.
///
/// A literal becomes the matching literal element and a bare name a
/// feature reference. Everything else the standard writes as an
/// invocation, so `a + b` invokes `DataFunctions::'+'` and hands it two
/// arguments. Kept as text, an expression said nothing about what it comes
/// to and every constraint about one was asked of nothing.
fn value_expression(
    model: &mut Model,
    membership: ElementId,
    written: &SyntaxNode,
    built: &mut Built,
) -> ElementId {
    expression_under(model, Some(membership), written, built)
}

/// Keep the text a result, a condition or a guard was written as, where
/// it wrote parentheses around what was built.
///
/// `( a + b )` is what is inside it and nothing more, so the expression
/// built is the sum and the text beside it says `a + b`. Where the whole
/// of what a statement asks is the parenthesised one -- `while (ready) {
/// ... }` -- the text a reader has it back as is the text that stood
/// there, parentheses and all.
fn kept_as_written(model: &mut Model, expression: ElementId, written: &SyntaxNode) {
    if written.kind() != SyntaxKind::PAREN_EXPR {
        return;
    }
    let text = written.text().to_string();
    let kept = model
        .owned(expression)
        .iter()
        .copied()
        .find(|&it| model.kind(it) == ElementKind::TextualRepresentation);
    match kept {
        Some(kept) => {
            model.set(kept, "body", Value::String(text.trim().to_string()));
        }
        None => represent_textually(model, expression, text.trim()),
    }
}

/// Stand `id` where an expression belongs: under what holds it, or at the
/// top of the file where nothing does.
fn place(model: &mut Model, owner: Option<ElementId>, id: ElementId, built: &mut Built) {
    match owner {
        Some(owner) => model.add_owned(owner, id),
        None => built.roots.push(id),
    }
}

/// The trailing expression of a body, as the expression it is written as.
///
/// The statement is what the element is written as, so that is the text
/// it answers for: the names in it are looked up from there, and a body
/// expression that declares it finds it by that text.
fn result_expression(
    model: &mut Model,
    node: &SyntaxNode,
    owner: Option<ElementId>,
    built: &mut Built,
) -> Option<ElementId> {
    let written = node.children().next()?;
    let result = expression_under(model, owner, &written, built);
    kept_as_written(model, result, &written);
    model.set_member_role(result, Role::Result);
    if let Some(visibility) = member_visibility(node) {
        model.set_member_visibility(result, visibility);
    }
    match built.source.iter().rposition(|(id, _)| *id == result) {
        Some(at) => built.source[at].1 = node.clone(),
        None => built.source.push((result, node.clone())),
    }
    Some(result)
}

/// [`value_expression`], wherever the expression stands.
fn expression_under(
    model: &mut Model,
    membership: Option<ElementId>,
    written: &SyntaxNode,
    built: &mut Built,
) -> ElementId {
    if let Some((kind, value)) = literal_value(written) {
        let literal = model.create(kind);
        place(model, membership, literal, built);
        model.set(literal, "value", value);
        return literal;
    }
    // `NullExpression = 'null' | '(' ')'` and `LiteralInfinity = '*'`
    // are each the whole of what they mean, and have no value to hold.
    // Falling through to the text-only expression at the end, they were
    // an expression of nothing in particular.
    if let Some(kind) = valueless_literal(written) {
        let literal = model.create(kind);
        place(model, membership, literal, built);
        return literal;
    }
    // `( a + b )` is what is inside it and nothing more; `(a, b, c)` is a
    // sequence, and every element of it is kept
    if written.kind() == SyntaxKind::PAREN_EXPR {
        let items: Vec<SyntaxNode> = written.children().collect();
        // the empty `()` was the null literal above
        return match items.as_slice() {
            [inner] => expression_under(model, membership, inner, built),
            _ => sequence_expression(model, membership, written, &items, built),
        };
    }
    // `= ledPinNumber` refers to a feature rather than computing
    // anything, and the standard has an expression kind for exactly
    // that. Name resolution fills in the `referent`, which is how a
    // reader of the model can follow the name to what it stands for
    // without resolving it again.
    // `x.u.v` chains from `x` through `u` to `v`: `FeatureChainExpression
    // = ownedRelationship += NonFeatureChainPrimaryArgumentMember '.'
    // ownedRelationship += FeatureChainMember`. What it chains from is
    // handed over, and what it chains to is named: by a `Membership`
    // where that is one feature (`FeatureReferenceMember`), and where it
    // is several by a `Feature` the expression owns through an
    // `OwningMembership` (`OwnedFeatureChainMember`), which chains
    // through them. Name resolution says what each name is -- the
    // member of the one, the `FeatureChaining`s of the other -- reading
    // each from what the step before it comes to. Read as a reference to
    // the last feature alone, `x.u.v` said nothing of `x`, and was the
    // `v` of anything.
    if let Some((base, names)) = sysml_syntax::chain_base(written) {
        let expression = model.create(ElementKind::FeatureChainExpression);
        place(model, membership, expression, built);
        built.source.push((expression, written.clone()));
        built.expressions.push(expression);
        model.set(expression, "operator", Value::String(".".to_string()));
        hands_over(model, expression, None, &base, Some("in"), built);
        let chains_to = match names.len() {
            1 => model.create(ElementKind::Membership),
            _ => {
                let chain = model.create(ElementKind::Feature);
                model.set_owning_member(chain);
                chain
            }
        };
        model.add_owned(expression, chains_to);
        // an expression to resolve and no text of its own: it is written
        // with the chain, after what the chain starts from
        built.expressions.push(chains_to);
        results_in(model, expression);
        represent_textually(model, expression, written.text().to_string().trim());
        return expression;
    }
    if sysml_syntax::is_name_chain(written) {
        let expression = model.create(ElementKind::FeatureReferenceExpression);
        place(model, membership, expression, built);
        built.source.push((expression, written.clone()));
        built.expressions.push(expression);
        refers_through(model, expression, ElementKind::FeatureReferenceExpression);
        represent_textually(model, expression, written.text().to_string().trim());
        return expression;
    }
    if let Some((kind, operator)) = invoked(written) {
        let expression = model.create(kind);
        place(model, membership, expression, built);
        built.source.push((expression, written.clone()));
        built.expressions.push(expression);
        // What an invocation invokes is a membership of its own, and first,
        // because `instantiatedType()` is "the first ownedMembership that is not
        // a FeatureMembership". An operator writes none:
        // `OperatorExpression::instantiatedType()` resolves the symbol against
        // the function library instead, and a feature chain expression uses that
        // one place for the name it chains to.
        let arrow = written.kind() == SyntaxKind::ARROW_EXPR;
        match &operator {
            // `FunctionOperationExpression = PrimaryArgumentMember '->'
            // InstantiatedTypeMember ...`: after the first argument
            None if arrow => {}
            // `InstantiatedTypeMember : Membership = memberElement =
            // InstantiatedTypeReference | OwnedFeatureChainMember`
            None if invokes_through_a_chain(written) => {
                let chain = model.create(ElementKind::Feature);
                model.set_owning_member(chain);
                model.add_owned(expression, chain);
            }
            None => {
                let names_it = model.create(ElementKind::Membership);
                model.add_owned(expression, names_it);
            }
            Some(operator) => {
                model.set(expression, "operator", Value::String(operator.clone()));
            }
        }
        // `ConstructorExpression = 'new' InstantiatedTypeMember
        // ConstructorResultMember` and `ConstructorResult : Feature =
        // ArgumentList` -- a constructor hands its arguments to the
        // thing it constructs, not to itself, and
        // `validateConstructorExpressionOwnedFeatures` holds it to
        // owning nothing else.
        match kind {
            // `MetadataAccessExpression = ownedRelationship +=
            // ElementReferenceMember '.' 'metadata'` -- unlike every other
            // expression the grammar gives it no `EmptyResultMember`
            ElementKind::MetadataAccessExpression => {}
            ElementKind::ConstructorExpression => {
                let result = results_in(model, expression);
                for (named, operand) in operands(written) {
                    hands_over(model, result, named, &operand, Some("in"), built);
                }
            }
            _ => {
                // `ClassificationExpression : OperatorExpression =
                // PrimaryArgumentMember operator TypeReferenceMember` --
                // `x as T` hands over `x` and names `T`; the type is not
                // an argument, and `BaseFunctions::as` takes one.
                let handed = hands_over_only(written);
                let mut cast_to = false;
                let mut operands = operands(written);
                // `IndexExpression = PrimaryArgumentMember '#' '('
                // SequenceExpressionListMember ')'`, and a bracket the
                // same: what is indexed and one sequence of indices,
                // however many are written -- not an argument apiece
                let indices: Vec<SyntaxNode> = match written.kind() {
                    SyntaxKind::INDEX_EXPR if operands.len() > 2 => {
                        operands.drain(1..).map(|(_, index)| index).collect()
                    }
                    _ => Vec::new(),
                };
                for (at, (named, operand)) in operands.into_iter().enumerate() {
                    match at < handed {
                        true => {
                            let takes = hands_over_as(written, at, &operand);
                            let parameter =
                                hands_over_as_it_is(model, expression, &operand, takes, built);
                            if let Some(named) = named {
                                built.source.push((parameter, named));
                            }
                            if arrow && at == 0 {
                                let names_it = model.create(ElementKind::Membership);
                                model.add_owned(expression, names_it);
                            }
                        }
                        // what `x as T` comes to is typed by `T`
                        // (`TypeResultMember`)
                        false if casts(written) => cast_to = true,
                        // `TypeReferenceMember : ParameterMembership =
                        // ownedMemberFeature = TypeReference` and
                        // `TypeReference : Feature = ownedRelationship +=
                        // ReferenceTyping`
                        false => {
                            let reference = model.create(ElementKind::Feature);
                            model.add_owned(expression, reference);
                            model.set(reference, "direction", Value::EnumLit("in"));
                            // no text of its own: one that had would be
                            // taken for a declaration
                            built.expressions.push(reference);
                        }
                    }
                }
                if !indices.is_empty() {
                    hands_over_sequence(model, expression, written, &indices, built);
                }
                let result = results_in(model, expression);
                if cast_to {
                    built.expressions.push(result);
                }
            }
        }
        represent_textually(model, expression, written.text().to_string().trim());
        return expression;
    }
    // `BodyExpression : FeatureReferenceExpression = ownedRelationship +=
    // ExpressionBodyMember`: `{ ... }` refers to the expression it writes
    let reference = (written.kind() == SyntaxKind::BODY_EXPR).then(|| {
        let reference = model.create(ElementKind::FeatureReferenceExpression);
        place(model, membership, reference, built);
        reference
    });
    let expression = model.create(ElementKind::Expression);
    place(model, reference.or(membership), expression, built);
    // `xs->select { in x; x > 0 }` -- a body expression declares the
    // parameters it is handed, and what it says names them. Kept as text
    // alone, `x` stood for nothing anywhere in the model.
    if written.kind() == SyntaxKind::BODY_EXPR {
        for member in written.children() {
            // `{in x : T; ...}` declares a parameter; what else the body
            // declares -- `private attribute lbcf = lugBolts#(i).frame;`
            // -- and the expression it ends with are members like any
            // other. Taken for parameters, they were handed in rather than
            // worked out, and what `lbcf` is was nowhere to be found.
            let direction = [
                (SyntaxKind::IN_KW, "in"),
                (SyntaxKind::OUT_KW, "out"),
                (SyntaxKind::INOUT_KW, "inout"),
            ]
            .into_iter()
            .find(|&(keyword, _)| has_token(&member, keyword))
            .map(|(_, direction)| direction);
            let declared = Some(member.clone())
                .filter(|it| it.kind() == SyntaxKind::USAGE)
                .and_then(|it| Some((declared_name(&it)?, direction?)));
            let Some((name, direction)) = declared else {
                build_node(model, &member, Some(expression), built);
                continue;
            };
            let parameter = model.create(match built.dialect {
                sysml_syntax::Dialect::KerML => ElementKind::Feature,
                sysml_syntax::Dialect::SysML => ElementKind::ReferenceUsage,
            });
            model.add_owned(expression, parameter);
            model.set(parameter, "declaredName", Value::String(name));
            model.set(parameter, "direction", Value::EnumLit(direction));
            // and what its own body says, `in ref a { doc /* ... */ }`,
            // is its own: `TradeStudies::TradeStudy` documents the
            // alternative its `selectOne` is handed that way
            for body in member.children().filter(|it| it.kind() == SyntaxKind::BODY) {
                for owned in body.children() {
                    build_node(model, &owned, Some(parameter), built);
                }
            }
            built.source.push((parameter, member));
        }
    }
    represent_textually(model, expression, written.text().to_string().trim());
    let Some(reference) = reference else {
        return expression;
    };
    results_in(model, reference);
    represent_textually(model, reference, written.text().to_string().trim());
    reference
}

/// How an operand is handed over.
#[derive(Clone, Copy, PartialEq)]
enum Handed {
    /// `ArgumentValue : FeatureValue = value = OwnedExpression`
    Value,
    /// `ArgumentExpressionValue : FeatureValue = value =
    /// OwnedExpressionReference`: the expression itself, to be evaluated
    /// where what it is handed to says so.
    Expression,
    /// `MetadataValue : FeatureValue = value = MetadataReference`
    Metadata,
    /// `FunctionReferenceArgumentValue : FeatureValue = value =
    /// FunctionReferenceExpression`
    Function,
}

/// How the `at`th operand of `written` is handed over.
fn hands_over_as(written: &SyntaxNode, at: usize, operand: &SyntaxNode) -> Handed {
    use SyntaxKind::*;
    let names = operand.kind() == NAME_REF;
    match written.kind() {
        // `'if' ArgumentMember '?' ArgumentExpressionMember 'else'
        // ArgumentExpressionMember`
        COND_EXPR if at > 0 => Handed::Expression,
        // `ArgumentMember ConditionalBinaryOperator
        // ArgumentExpressionMember`
        BINARY_EXPR if at == 1 => match wrote_any(written, &["??", "or", "and", "implies"]) {
            true => Handed::Expression,
            false => Handed::Value,
        },
        BINARY_EXPR if at == 0 && names && wrote_any(written, &["@@", "meta"]) => Handed::Metadata,
        // `xs->reduce '+'`: no list of arguments around it
        ARROW_EXPR if at == 1 && names && operand.parent().as_ref() == Some(written) => {
            Handed::Function
        }
        _ => Handed::Value,
    }
}

/// Hand `operand` over as `how` says.
fn hands_over_as_it_is(
    model: &mut Model,
    expression: ElementId,
    operand: &SyntaxNode,
    how: Handed,
    built: &mut Built,
) -> ElementId {
    if how == Handed::Value {
        return hands_over(model, expression, None, operand, Some("in"), built);
    }
    let parameter = model.create(ElementKind::Feature);
    model.add_owned(expression, parameter);
    model.set(parameter, "direction", Value::EnumLit("in"));
    let value = model.create(ElementKind::FeatureValue);
    model.add_owned(parameter, value);
    model.set(value, "featureWithValue", Value::Ref(parameter));
    let text = operand.text().to_string();
    let handed = model.create(match how {
        Handed::Metadata => ElementKind::MetadataAccessExpression,
        _ => ElementKind::FeatureReferenceExpression,
    });
    model.add_owned(value, handed);
    match how {
        Handed::Metadata => {
            built.source.push((handed, operand.clone()));
            built.expressions.push(handed);
            let names_it = model.create(ElementKind::Membership);
            model.add_owned(handed, names_it);
        }
        Handed::Function => {
            // `FunctionReference : Expression = ownedRelationship +=
            // ReferenceTyping`
            let function = model.create(ElementKind::Expression);
            model.add_owned(handed, function);
            built.source.push((handed, operand.clone()));
            built.expressions.push(function);
            results_in(model, handed);
        }
        _ => {
            value_expression(model, handed, operand, built);
            results_in(model, handed);
        }
    }
    represent_textually(model, handed, text.trim());
    model.set(value, "value", Value::Ref(handed));
    parameter
}

/// Whether `a.f(x)` is what is written: an invocation of what a chain of
/// features goes to.
fn invokes_through_a_chain(written: &SyntaxNode) -> bool {
    written.kind() == SyntaxKind::CALL_EXPR
        && written.children().next().is_some_and(|it| {
            it.kind() == SyntaxKind::PATH_EXPR && sysml_syntax::is_name_chain(&it)
        })
}

/// Whether an expression is written with one of these symbols.
fn wrote_any(written: &SyntaxNode, symbols: &[&str]) -> bool {
    written
        .children_with_tokens()
        .filter_map(sysml_syntax::SyntaxElement::into_token)
        .any(|token| symbols.contains(&token.text()))
}

/// Whether an expression comes to the type it names: `x as T`, and `x
/// meta T` of the metadata of `x`.
fn casts(written: &SyntaxNode) -> bool {
    wrote_any(written, &["as", "meta"])
}

/// `SequenceExpressionList : OperatorExpression = OwnedExpression ','
/// SequenceExpressionListMember` -- `(a, b, c)` invokes `BaseFunctions::','`
/// on `a` and on the sequence of the rest, nesting to the right.
fn sequence_expression(
    model: &mut Model,
    membership: Option<ElementId>,
    written: &SyntaxNode,
    items: &[SyntaxNode],
    built: &mut Built,
) -> ElementId {
    let expression = model.create(ElementKind::OperatorExpression);
    place(model, membership, expression, built);
    built.source.push((expression, written.clone()));
    built.expressions.push(expression);
    model.set(expression, "operator", Value::String(",".to_string()));
    hands_over(model, expression, None, &items[0], Some("in"), built);
    hands_over_sequence(model, expression, written, &items[1..], built);
    results_in(model, expression);
    represent_textually(model, expression, written.text().to_string().trim());
    expression
}

/// Hand `items` over as one argument: the one item where there is one,
/// else the sequence of them. A sequence written without parentheses --
/// the rest of `(a, b, c)`, the indices of `a#(1, 2)` -- has no node of
/// its own to hand over, so it is built in place.
fn hands_over_sequence(
    model: &mut Model,
    expression: ElementId,
    written: &SyntaxNode,
    items: &[SyntaxNode],
    built: &mut Built,
) {
    let parameter = model.create(ElementKind::Feature);
    model.add_owned(expression, parameter);
    model.set(parameter, "direction", Value::EnumLit("in"));
    let value = model.create(ElementKind::FeatureValue);
    model.add_owned(parameter, value);
    model.set(value, "featureWithValue", Value::Ref(parameter));
    let handed = match items {
        [only] => value_expression(model, value, only, built),
        more => sequence_expression(model, Some(value), written, more, built),
    };
    model.set(value, "value", Value::Ref(handed));
}

/// Which kind of invocation an expression is written as, and the
/// operator symbol that says which function it invokes.
///
/// A call writes the function's name instead of an operator, so it has
/// none; everything else is one of the symbols the specification's
/// operator table maps to a library function.
fn invoked(written: &SyntaxNode) -> Option<(ElementKind, Option<String>)> {
    use SyntaxKind::*;
    let symbol = |node: &SyntaxNode| {
        node.children_with_tokens()
            .filter_map(sysml_syntax::SyntaxElement::into_token)
            .find(|token| !token.kind().is_trivia() && !matches!(token.kind(), L_PAREN | R_PAREN))
            .map(|token| token.text().to_string())
    };
    match written.kind() {
        BINARY_EXPR | UNARY_EXPR => Some((ElementKind::OperatorExpression, symbol(written))),
        COND_EXPR => Some((ElementKind::OperatorExpression, Some("if".to_string()))),
        // `IndexExpression = PrimaryArgumentMember '#' ...` and
        // `BracketExpression : OperatorExpression = PrimaryArgumentMember
        // '[' SequenceExpressionListMember ']'` -- the two are written
        // alike and are not the same thing, and
        // `validateIndexExpressionOperator` holds an index to the `#`
        // it is written with.
        INDEX_EXPR => match has_token(written, HASH) {
            true => Some((ElementKind::IndexExpression, Some("#".to_string()))),
            false => Some((ElementKind::OperatorExpression, Some("[".to_string()))),
        },
        // `xs.{ in x; ... }` and `xs.?{ in x; ... }` are a collect and a
        // select written short: `CollectExpression = PrimaryArgumentMember
        // '.' BodyArgumentMember` and the same with `.?`. Read as a chain,
        // the body was a name the chain went to, and was never built.
        PATH_EXPR if written.children().any(|it| it.kind() == BODY_EXPR) => {
            match has_token(written, DOT_QUESTION) {
                true => Some((ElementKind::SelectExpression, Some("select".to_string()))),
                false => Some((ElementKind::CollectExpression, Some("collect".to_string()))),
            }
        }
        ARROW_EXPR => {
            // `FunctionOperationExpression : InvocationExpression =
            // PrimaryArgumentMember '->' InstantiatedTypeMember ...` --
            // `xs->select{ ... }` invokes the `select` it names, like any
            // other: it is `xs.?{ ... }` that is a `SelectExpression`.
            Some((ElementKind::InvocationExpression, None))
        }
        // `new Foo(1)` constructs one; anything else with an argument
        // list invokes what is named in front of it
        // `MetadataAccessExpression = ElementReferenceMember '.'
        // 'metadata'` -- what it reads the metadata of is named rather
        // than handed over, so the one membership it owns is that name.
        METADATA_ACCESS_EXPR => Some((ElementKind::MetadataAccessExpression, None)),
        CALL_EXPR => match written
            .children()
            .any(|child| child.kind() == UNARY_EXPR && has_token(&child, NEW_KW))
        {
            true => Some((ElementKind::ConstructorExpression, None)),
            false => Some((ElementKind::InvocationExpression, None)),
        },
        _ => None,
    }
}

/// How many of the operands are handed over; the rest are named.
///
/// The classification operators are written like any other binary one and
/// mean something else by their second half: `x istype T` asks whether `x`
/// is a `T`, and `T` is named rather than handed over. A feature chain
/// names the feature it reaches the same way, and `all T` names a type and
/// hands over nothing.
fn hands_over_only(written: &SyntaxNode) -> usize {
    let symbols: Vec<String> = written
        .children_with_tokens()
        .filter_map(sysml_syntax::SyntaxElement::into_token)
        .map(|token| token.text().to_string())
        .collect();
    let wrote = |symbol: &str| symbols.iter().any(|it| it == symbol);
    if wrote("all") {
        return 0;
    }
    let classifies = ["as", "meta", "istype", "hastype", "@", "@@"]
        .iter()
        .any(|symbol| wrote(symbol));
    match (classifies, written.kind() == SyntaxKind::UNARY_EXPR) {
        // `filter @Safety;` names a type and hands over nothing; the
        // thing being asked about is what the filter is applied to
        (true, true) => 0,
        (true, false) => 1,
        _ => usize::MAX,
    }
}

/// The operands an invocation hands over, in the order it hands them, each
/// with the parameter it was written against where one was.
///
/// A call names the function in front of its arguments, and that name is
/// what it invokes rather than something handed to it. `F(q = 1, p = a)`
/// names the parameters instead of relying on order, and the argument list
/// arrives flat, a name and a value apiece.
fn operands(written: &SyntaxNode) -> Vec<(Option<SyntaxNode>, SyntaxNode)> {
    use SyntaxKind::*;
    let mut out = Vec::new();
    let mut children = written.children().peekable();
    if written.kind() == CALL_EXPR {
        children.next();
    }
    for child in children {
        if child.kind() != ARG_LIST {
            out.push((None, child));
            continue;
        }
        match has_token(&child, EQ) {
            true => {
                let mut listed = child.children();
                while let (Some(named), Some(value)) = (listed.next(), listed.next()) {
                    out.push((Some(named), value));
                }
            }
            false => out.extend(child.children().map(|it| (None, it))),
        }
    }
    out
}

/// Hand one operand over as a parameter of the invocation.
///
/// `PrimaryArgumentMember` owns a `PrimaryArgument` owning a
/// `PrimaryArgumentValue` -- three elements deep, and
/// `deriveInvocationExpressionArgument` reads the operand back through all
/// three.
fn hands_over(
    model: &mut Model,
    expression: ElementId,
    named: Option<SyntaxNode>,
    operand: &SyntaxNode,
    direction: Option<&'static str>,
    built: &mut Built,
) -> ElementId {
    let parameter = model.create(ElementKind::Feature);
    model.add_owned(expression, parameter);
    // the parameter the argument was written against, where the
    // notation named one instead of relying on the order
    if let Some(named) = named {
        built.source.push((parameter, named));
    }
    if let Some(direction) = direction {
        model.set(parameter, "direction", Value::EnumLit(direction));
    }
    let value = model.create(ElementKind::FeatureValue);
    model.add_owned(parameter, value);
    model.set(value, "featureWithValue", Value::Ref(parameter));
    let inner = value_expression(model, value, operand, built);
    model.set(value, "value", Value::Ref(inner));
    parameter
}

/// Stand a `Membership` on a feature reference expression for what it will
/// turn out to refer to.
///
/// `deriveFeatureReferenceExpressionReferent` takes the *first* owned
/// membership that is not a parameter's, so the one holding the referent
/// has to come before whatever else the expression owns. Name resolution
/// fills in what it relates once the name has been looked up.
fn refers_through(model: &mut Model, expression: ElementId, kind: ElementKind) {
    if kind == ElementKind::FeatureReferenceExpression {
        let membership = model.create(ElementKind::Membership);
        model.add_owned(expression, membership);
        results_in(model, expression);
    }
}

/// Give an expression the parameter it comes to.
///
/// `deriveExpressionResult` reads the first `ReturnParameterMembership` an
/// expression owns, and `validateFeatureReferenceExpressionResult` holds
/// that parameter to being owned by the expression itself. The notation
/// writes it nowhere: `= ledPinNumber` says what the value is and nothing
/// about the parameter it is handed back through.
fn results_in(model: &mut Model, expression: ElementId) -> ElementId {
    let result = model.create(ElementKind::Feature);
    model.add_owned(expression, result);
    model.set_member_role(result, Role::Return);
    model.set(result, "direction", Value::EnumLit("out"));
    result
}

/// The literal a value clause holds when that literal has no value to
/// hold: `null` and `()`, which are both the empty sequence, and `*`.
fn valueless_literal(written: &SyntaxNode) -> Option<ElementKind> {
    use SyntaxKind::*;
    match written.kind() {
        PAREN_EXPR => written
            .children()
            .next()
            .is_none()
            .then_some(ElementKind::NullExpression),
        LITERAL => match written.first_token()?.kind() {
            NULL_KW => Some(ElementKind::NullExpression),
            STAR => Some(ElementKind::LiteralInfinity),
            _ => None,
        },
        _ => None,
    }
}

/// The literal a value clause holds, when it holds one this model reifies.
///
/// `-2` is not one: "DECIMAL_VALUE does not include a sign, because
/// negating a literal is an operator", and `UnaryOperatorExpression :
/// OperatorExpression = operator = UnaryOperator ownedRelationship +=
/// ArgumentMember` is what it is built as. A reader that wants the number
/// asks [`crate::literal_of`], which negates.
fn literal_value(written: &SyntaxNode) -> Option<(ElementKind, Value)> {
    use SyntaxKind::*;
    if written.kind() != LITERAL {
        return None;
    }
    let token = written
        .children_with_tokens()
        .find_map(sysml_syntax::SyntaxElement::into_token)?;
    match token.kind() {
        DECIMAL => token
            .text()
            .parse()
            .ok()
            .map(|int| (ElementKind::LiteralInteger, Value::Int(int))),
        REAL => token
            .text()
            .parse()
            .ok()
            .map(|real| (ElementKind::LiteralRational, Value::Real(real))),
        TRUE_KW => Some((ElementKind::LiteralBoolean, Value::Bool(true))),
        FALSE_KW => Some((ElementKind::LiteralBoolean, Value::Bool(false))),
        STRING => Some((
            ElementKind::LiteralString,
            Value::String(sysml_syntax::unquote_string(token.text())),
        )),
        _ => None,
    }
}

/// Attach the text an element was written as, the way a transition guard
/// keeps its condition: a `TextualRepresentation` in the `sysml` language.
fn represent_textually(model: &mut Model, element: ElementId, text: &str) {
    let written = model.create(ElementKind::TextualRepresentation);
    model.add_owned(element, written);
    model.set(written, "language", Value::String("sysml".to_string()));
    model.set(written, "body", Value::String(text.to_string()));
    model.set(written, "representedElement", Value::Ref(element));
}

/// The package a filtered import imports, built under `import`: the import
/// of what the source named, and one `ElementFilterMembership` for each
/// condition in brackets. Answers with the import the package owns, which
/// is the one that names what the source wrote -- so it is the one the
/// written text stands for, and the one a resolver reads it off.
fn filter_package(
    model: &mut Model,
    node: &SyntaxNode,
    import: ElementId,
    everything: bool,
    built: &mut Built,
) -> ElementId {
    let package = model.create(ElementKind::Package);
    model.add_owned(import, package);
    let named = model.create(filter_package_import_kind(node));
    model.add_owned(package, named);
    // `FilterPackageImport : Import = ImportDeclaration { visibility =
    // 'public' }` -- what the package imports is what it shows -- and
    // `import all A::*[@X]` still brings in what `A` keeps to itself
    model.set_member_visibility(named, Vis::Public);
    model.set(named, "isImportAll", Value::Bool(everything));
    // the text names what the package imports, and the import written
    // around it is reached through the package it owns
    if let Some(entry) = built.source.iter_mut().find(|(id, _)| *id == import) {
        entry.0 = named;
    }
    for filter in node
        .children()
        .filter(|child| child.kind() == SyntaxKind::FILTER)
    {
        // `FilterPackageMember : ElementFilterMembership = '['
        // ownedRelatedElement += OwnedExpression ']'`, private as the
        // pilot implementation has it: a condition is what the package
        // filters by, not a member it shows
        let membership = model.create(ElementKind::ElementFilterMembership);
        model.add_owned(package, membership);
        model.set_member_visibility(membership, Vis::Private);
        let Some(written) = filter.children().next() else {
            continue;
        };
        let condition = value_expression(model, membership, &written, built);
        model.set(membership, "condition", Value::Ref(condition));
    }
    named
}

/// Reify what an `accept x : T via p` clause waits for.
///
/// The parser leaves the clause flat, so the payload has nothing standing
/// for it. Its name is what the rest of the model refers to --
/// `subscribing.sub`, `trigger1.ignitionCmd`.
/// `deriveAcceptActionUsagePayloadParameter` -- "the payloadParameter of
/// an AcceptActionUsage is its first parameter" -- so what waits is a
/// parameter of the node and not an action of its own.
fn reify_accept_payload(
    model: &mut Model,
    node: &SyntaxNode,
    window: TextRange,
    owner: ElementId,
    built: &mut Built,
) -> Option<ElementId> {
    // `accept cmd : Cmd` names the payload; `accept Cmd` only types it,
    // and the payload is there all the same, with no name. What stands
    // after the `accept` up to the next keyword is where either is
    // written; anything else the parser hands over there is not the
    // payload and says nothing about it.
    let slot: Vec<SyntaxNode> = node
        .children_with_tokens()
        .filter(|element| window.contains_range(element.text_range()))
        .filter(|element| {
            element
                .as_token()
                .is_none_or(|token| !token.kind().is_trivia())
        })
        .skip_while(|element| {
            element
                .as_token()
                .is_none_or(|token| token.kind() != SyntaxKind::ACCEPT_KW)
        })
        .skip(1)
        // any other keyword closes the slot the payload name sits in
        .map_while(|element| element.into_node())
        .collect();
    let written = slot
        .iter()
        .find(|child| matches!(child.kind(), SyntaxKind::NAME | SyntaxKind::TYPING));
    let name = written.map(|child| match child.kind() {
        SyntaxKind::NAME => child.first_token().map(|t| unquote(t.text())),
        _ => None,
    });
    // no `accept` clause, nothing to stand for
    let name = name?;
    let payload = model.create(ElementKind::ReferenceUsage);
    model.add_owned(owner, payload);
    if let Some(name) = name {
        model.set(payload, "declaredName", Value::String(name));
    }
    // `accept <s> sig : Sig;` -- `PayloadFeature = Identification? ...`
    let short = slot
        .iter()
        .find(|child| child.kind() == SyntaxKind::SHORT_NAME)
        .and_then(short_name_of);
    if let Some(short) = short {
        model.set(payload, "declaredShortName", Value::String(short));
    }
    // `accept s : S [1] = v` counts the payload and gives it its value:
    // `PayloadFeature = Identification? PayloadFeatureSpecializationPart
    // ValuePart? | OwnedFeatureTyping OwnedMultiplicity? | OwnedMultiplicity
    // OwnedFeatureTyping`. Read as the action's own, the `[1]` said how
    // many times it waits.
    for clause in payload_clauses(node, window) {
        if clause.kind() == SyntaxKind::MULTIPLICITY {
            let written = clause.children_with_tokens().collect();
            reify_range(model, written, payload, built);
        } else {
            reify_value_clause(model, &clause, payload, built);
        }
    }
    Some(payload)
}

/// The multiplicity and the value an `accept` writes of its payload: what
/// stands between the keyword and the next one that is the statement's.
fn payload_clauses(node: &SyntaxNode, window: TextRange) -> Vec<SyntaxNode> {
    node.children_with_tokens()
        .filter(|element| window.contains_range(element.text_range()))
        .filter(|element| {
            element
                .as_token()
                .is_none_or(|token| !token.kind().is_trivia())
        })
        .skip_while(|element| element.kind() != SyntaxKind::ACCEPT_KW)
        .skip(1)
        .map_while(|element| element.into_node())
        .filter(|child| matches!(child.kind(), SyntaxKind::MULTIPLICITY | SyntaxKind::VALUE))
        .collect()
}

/// Reify what a `send` or an `accept` acts on.
///
/// Each clause writes an argument, which the standard keeps as an input
/// parameter holding what was written as its value and reads back by
/// position: `senderArgument = argument(2)`. The parameters stand there
/// whether or not the source wrote a clause for each, which
/// `validateSendActionParameters` says outright.
///
/// Without them the port a message goes out of is nowhere in the model, so
/// `via displayPort` named nothing and went unreported.
fn reify_action_arguments(
    model: &mut Model,
    node: &SyntaxNode,
    window: TextRange,
    action: ElementId,
    kind: ElementKind,
    payload: Option<ElementId>,
    built: &mut Built,
) {
    // in the order the standard declares the parameters, against the
    // keyword the notation writes each after. The payload is the first
    // of them and is written after the keyword naming the action itself,
    // so no keyword introduces it.
    let slots: &[Option<SyntaxKind>] = match kind {
        ElementKind::SendActionUsage => &[None, Some(SyntaxKind::VIA_KW), Some(SyntaxKind::TO_KW)],
        ElementKind::AcceptActionUsage => &[None, Some(SyntaxKind::VIA_KW)],
        // `terminate c1;` ends the occurrence it names, which the standard
        // hands the node as its one parameter: `TerminateNode = ...
        // 'terminate' ( ActionBodyParameterMember )?`. Without it what was
        // terminated was nowhere in the model, and `terminate nope;` passed
        ElementKind::TerminateActionUsage => &[Some(SyntaxKind::TERMINATE_KW)],
        // `assign x := new T();` -- "the `targetArgument` ... is its first
        // argument" and "the `valueExpression` ... is its second", the
        // value written after `:=`. Without them what was assigned was
        // nowhere in the model, and `new Nope()` passed.
        ElementKind::AssignmentActionUsage => &[None, Some(SyntaxKind::COLON_EQ)],
        _ => return,
    };
    let mut waits_through = None;
    for (at, slot) in slots.iter().enumerate() {
        // the payload the `accept` clause named is that first parameter
        // rather than one standing beside it
        let parameter = match (at, payload) {
            (0, Some(payload)) => payload,
            _ => {
                let made = model.create(ElementKind::ReferenceUsage);
                model.add_owned(action, made);
                made
            }
        };
        model.set(parameter, "direction", Value::EnumLit("in"));
        if at == 0 && kind == ElementKind::AcceptActionUsage {
            waits_through = Some(parameter);
        }
        // `send new Sig(1) to p` writes what it sends straight after the
        // keyword, as any expression at all: `SendNode = ... 'send' (
        // NodeParameterMember ...`. Left out, the payload parameter has no
        // value and what is sent is in the model nowhere.
        let written = match slot {
            Some(SyntaxKind::COLON_EQ) => node
                .children()
                .find(|it| it.kind() == SyntaxKind::VALUE)
                .and_then(|value| value.children().find(|it| it.kind().is_expression())),
            // a name, or `via 5` and `to (if a ? b else c)`
            Some(keyword) => operand_after_in(node, *keyword, window).or_else(|| {
                node_after_in(node, *keyword, window).filter(|it| it.kind().is_expression())
            }),
            // `assign a.b := 1;` assigns to the `b` of what `a` comes to:
            // `AssignmentTargetParameter = ( ownedRelationship +=
            // AssignmentTargetBinding '.' )?`
            None if kind == ElementKind::AssignmentActionUsage => {
                operand_after_in(node, SyntaxKind::ASSIGN_KW, window)
                    .filter(|operand| operand.kind() == SyntaxKind::PATH_EXPR)
                    .and_then(|chain| chain.children().find(|it| it.kind().is_expression()))
            }
            None if kind == ElementKind::SendActionUsage => {
                node_after_in(node, SyntaxKind::SEND_KW, window)
                    .filter(|it| it.kind().is_expression())
            }
            None => None,
        };
        let Some(written) = written else {
            continue;
        };
        let membership = model.create(ElementKind::FeatureValue);
        model.add_owned(parameter, membership);
        model.set(membership, "featureWithValue", Value::Ref(parameter));
        let expression = value_expression(model, membership, &written, built);
        model.set(membership, "value", Value::Ref(expression));
    }
    // `accept when ready;` names no payload, and the parameter it waits
    // through stands there all the same
    if let Some(payload) = waits_through {
        reify_trigger(model, node, window, payload, built);
    }
}

/// What an `accept` waits for, where it waits for a time or a change.
///
/// The payload of the accept takes the trigger expression as its value,
/// which is what `deriveAcceptActionUsagePayloadArgument` reads back.
/// Which of the three functions in the library's `Triggers` package it
/// invokes is what the `kind` says, so the keyword is the whole of it.
fn reify_trigger(
    model: &mut Model,
    node: &SyntaxNode,
    window: TextRange,
    payload: ElementId,
    built: &mut Built,
) -> Option<()> {
    let (keyword, kind) = [
        (SyntaxKind::AFTER_KW, "after"),
        (SyntaxKind::AT_KW, "at"),
        (SyntaxKind::WHEN_KW, "when"),
    ]
    .into_iter()
    .find(|&(keyword, _)| {
        node.children_with_tokens()
            .any(|part| part.kind() == keyword && window.contains_range(part.text_range()))
    })?;
    let written = node_after_in(node, keyword, window)?;
    let membership = model.create(ElementKind::FeatureValue);
    model.add_owned(payload, membership);
    model.set(membership, "featureWithValue", Value::Ref(payload));
    let trigger = model.create(ElementKind::TriggerInvocationExpression);
    model.add_owned(membership, trigger);
    built.source.push((trigger, written.clone()));
    built.expressions.push(trigger);
    // first, because `instantiatedType()` reads the first membership
    // that is not a feature's; which function it names is worked out
    // from the kind once the library is there to look in
    let names_it = model.create(ElementKind::Membership);
    model.add_owned(trigger, names_it);
    model.set(trigger, "kind", Value::EnumLit(kind));
    let argument = model.create(ElementKind::Feature);
    model.add_owned(trigger, argument);
    model.set(argument, "direction", Value::EnumLit("in"));
    let value = model.create(ElementKind::FeatureValue);
    model.add_owned(argument, value);
    model.set(value, "featureWithValue", Value::Ref(argument));
    // A change trigger waits on what an expression *is*, so what it is handed
    // is a reference to one and not the expression itself, which is what
    // `validateTriggerInvocationExpressionWhenArgument` reads. The expression
    // it refers to is owned through a feature membership, the first that is
    // not a parameter's -- where
    // `deriveFeatureReferenceExpressionReferent` reads it off.
    let held = match kind {
        "when" => {
            let reference = model.create(ElementKind::FeatureReferenceExpression);
            model.add_owned(value, reference);
            value_expression(model, reference, &written, built);
            results_in(model, reference);
            reference
        }
        _ => value_expression(model, value, &written, built),
    };
    model.set(value, "value", Value::Ref(held));
    results_in(model, trigger);
    model.set(membership, "value", Value::Ref(trigger));
    Some(())
}

/// The first node written after `keyword`, whatever kind it is.
///
/// `operand_after_in` takes only a name, since `via p` names a port and an
/// expression there would be something else; what a trigger waits for is
/// an expression of any shape -- `after 10[SI::s]`, `at new
/// Time::Iso8601DateTime(...)`, `when senseTemperature.temp > Tmax`.
fn node_after_in(node: &SyntaxNode, keyword: SyntaxKind, window: TextRange) -> Option<SyntaxNode> {
    let mut after = false;
    for element in node
        .children_with_tokens()
        .filter(|part| window.contains_range(part.text_range()))
    {
        match element.as_token() {
            Some(token) if token.kind().is_trivia() => {}
            Some(token) => after = token.kind() == keyword,
            None => {
                let child = element.into_node().expect("checked for a token above");
                if after {
                    return Some(child);
                }
            }
        }
    }
    None
}

/// The reference a keyword introduces, where the statement writes one
/// directly after it.
///
/// The node has to be the one right after the keyword: any other keyword
/// closes the slot the reference sits in, so a node that is not a name
/// is an answer of `None` rather than a reason to keep looking.
///
/// Only among what is written within `window`.
fn operand_after_in(
    node: &SyntaxNode,
    keyword: SyntaxKind,
    window: TextRange,
) -> Option<SyntaxNode> {
    node_after_in(node, keyword, window)
        .filter(|child| matches!(child.kind(), SyntaxKind::NAME_REF | SyntaxKind::PATH_EXPR))
}

/// Reify the condition a transition is guarded by.
///
/// `GuardExpressionMember : TransitionFeatureMembership = 'if' { kind =
/// 'guard' } ownedRelatedElement += OwnedExpression` -- the guard is the
/// expression written, owned by the transition and by nothing in between.
fn reify_guard(model: &mut Model, node: &SyntaxNode, transition: ElementId, built: &mut Built) {
    // `transition first a if g then b;` writes the guard as one node, and
    // `if g then b;` in an action body as the statement's own `if`:
    // `GuardedTargetSuccession = 'if' GuardExpressionMember 'then' ...`.
    // Looking only for the first, the guard of the second would be dropped
    // and the branch read as taken whatever held.
    let (text, asked) = match node
        .children()
        .find(|child| child.kind() == SyntaxKind::COND_EXPR)
    {
        Some(condition) => asked_after_if(&condition),
        // after its visibility, if any: `protected if g then b;`
        None if tokens(node).find(|it| !it.is_trivia() && !it.is_visibility_kw())
            == Some(SyntaxKind::IF_KW) =>
        {
            asked_after_if(node)
        }
        None => return,
    };
    let guard = written_or_kept(model, transition, &text, asked, built);
    model.set(transition, "guardExpression", Value::RefList(vec![guard]));
}

/// Keep what an `if` or a loop asks, as the text the author wrote it as.
///
/// `if hot > 100 then cool;` and `while hot > 0 { ... }` are about their
/// condition; a node holding only the body says a flow branches or
/// repeats without saying on what.
fn reify_condition(model: &mut Model, node: &SyntaxNode, id: ElementId, built: &mut Built) {
    use SyntaxKind::*;
    // `for i in xs` asks for `xs`: what comes before `in` is the variable
    // it binds, which `reify_loop_variable` declares. Kept whole, the
    // loop arrives asking for `i in xs`, which is a comparison.
    let mut asked = String::new();
    // What a node asks begins after the keyword that says which node
    // it is, and never before: `then while c { ... }` writes the flow
    // it continues first, and `action aLoop while c { ... }` its own
    // name. A `for` asks for what follows `in`.
    // `then if c { ... }` writes what it asks as the conditional
    // expression a guard is written as, all of it in one node.
    if let Some(written) = node.children().find(|it| it.kind() == COND_EXPR) {
        let (asked, expression) = asked_after_if(&written);
        return keep_condition(model, id, &asked, expression, built);
    }
    let mut started = false;
    let mut first = None;
    for part in node.children_with_tokens() {
        if !started {
            started = matches!(part.kind(), IN_KW | WHILE_KW | UNTIL_KW | LOOP_KW | IF_KW);
            continue;
        }
        match part.kind() {
            // what follows the condition is the body, and a declaration
            // is the body it is handed rather than part of what it asks
            // -- `loop action charging { ... }` asks nothing
            THEN_KW | ELSE_KW | L_BRACE | SEMICOLON | BODY | DEFINITION | USAGE => break,
            kind if kind.is_trivia() => continue,
            _ => {}
        }
        let written = part.to_string();
        let expression = part.into_node().filter(|it| it.kind().is_expression());
        first = first.or(expression);
        if !asked.is_empty() {
            asked.push(' ');
        }
        asked.push_str(written.trim());
    }
    let asked = asked.trim();
    if asked.is_empty() {
        // `WhileLoopNode = ... ( 'while' ExpressionParameterMember |
        // 'loop' EmptyParameterMember ) ...`: a bare `loop` asks
        // nothing and is handed an empty parameter all the same --
        // `EmptyUsage : ReferenceUsage = {}` -- which is what keeps it
        // the two the constraint counts.
        if has_token(node, LOOP_KW) {
            let empty = model.create(ElementKind::ReferenceUsage);
            model.add_owned(id, empty);
            model.set(empty, "direction", Value::EnumLit("in"));
        }
        return;
    }
    keep_condition(model, id, asked, first, built);
}

/// What stands between an `if` and the `then` after it: the words of it,
/// and the expression they begin with. A comment among them is no part
/// of what is asked.
fn asked_after_if(node: &SyntaxNode) -> (String, Option<SyntaxNode>) {
    let parts: Vec<_> = node
        .children_with_tokens()
        .skip_while(|part| part.kind() != SyntaxKind::IF_KW)
        .skip(1)
        // what a transition does on its way, `if c do a then b;`, is
        // nothing it asks
        .take_while(|part| !matches!(part.kind(), SyntaxKind::THEN_KW | SyntaxKind::DO_KW))
        .filter(|part| !part.kind().is_trivia())
        .collect();
    let words: Vec<String> = parts.iter().map(|it| it.to_string()).collect();
    let expression = parts.into_iter().filter_map(|it| it.into_node()).next();
    let expression = expression.filter(|it| it.kind().is_expression());
    (words.join(" ").trim().to_string(), expression)
}

/// Keep what a structured control node asks: the expression it is
/// written as, handed to the node.
///
/// `IfNode = 'if' ExpressionParameterMember ...` and its loop kin, and
/// `ExpressionParameterMember : ParameterMembership = ownedRelatedElement
/// += OwnedExpression`: what the node asks is the parameter itself, as
/// the `while index <= size(seq)` of the library's `Actions::forLoop` is
/// in its interchange file, and `inputParameters()` is what the
/// constraints about a structured control node count. A
/// `ResultExpressionMembership` is owned by a function or an expression,
/// which a loop node is neither.
fn keep_condition(
    model: &mut Model,
    id: ElementId,
    asked: &str,
    written: Option<SyntaxNode>,
    built: &mut Built,
) {
    // `ForLoopNode = ... 'in' ownedRelationship += NodeParameterMember`,
    // whose `NodeParameter : ReferenceUsage = ownedRelationship +=
    // FeatureBinding` has the sequence as its value
    if model.kind(id) == ElementKind::ForLoopActionUsage {
        let parameter = model.create(ElementKind::ReferenceUsage);
        model.add_owned(id, parameter);
        model.set(parameter, "direction", Value::EnumLit("in"));
        let value = model.create(ElementKind::FeatureValue);
        model.add_owned(parameter, value);
        model.set(value, "featureWithValue", Value::Ref(parameter));
        let sequence = written_or_kept(model, value, asked, written, built);
        model.set(value, "value", Value::Ref(sequence));
        return;
    }
    let condition = written_or_kept(model, id, asked, written, built);
    model.set(condition, "direction", Value::EnumLit("in"));
}

/// The expression `written` under `owner`, where it is the whole of what
/// `asked` says; else an expression holding `asked` as text.
///
/// `if x , y { ... }` is no condition the grammar has, and the parser
/// recovers it as several pieces: built from the first alone the branch
/// would ask about `x`, so what it holds is all of the text and no tree.
fn written_or_kept(
    model: &mut Model,
    owner: ElementId,
    asked: &str,
    written: Option<SyntaxNode>,
    built: &mut Built,
) -> ElementId {
    match written.filter(|it| it.text().to_string().trim() == asked) {
        Some(written) => {
            let expression = value_expression(model, owner, &written, built);
            kept_as_written(model, expression, &written);
            expression
        }
        None => {
            let kept = model.create(ElementKind::Expression);
            model.add_owned(owner, kept);
            represent_textually(model, kept, asked);
            kept
        }
    }
}

/// Declare the variable a `for` loop iterates with.
///
/// `ForVariableDeclarationMember : FeatureMembership = ownedRelatedElement
/// += ForVariableDeclaration` -- the loop owns it, and the body refers to
/// it by name, so a loop without it leaves `in power = vehiclePower;`
/// naming nothing.
fn reify_loop_variable(model: &mut Model, node: &SyntaxNode, id: ElementId) {
    use SyntaxKind::*;
    let mut named = None;
    for part in node.children_with_tokens() {
        match part.kind() {
            IN_KW => break,
            NAME | NAME_REF | QUALIFIED_NAME => {
                named = part.into_node().and_then(|child| {
                    child
                        .descendants_with_tokens()
                        .filter_map(|e| e.into_token())
                        .find(|t| matches!(t.kind(), IDENT | UNRESTRICTED_NAME))
                        .map(|t| unquote(t.text()))
                });
            }
            _ => {}
        }
    }
    // `for <k> kk in xs`: `ForVariableDeclaration : ReferenceUsage =
    // UsageDeclaration`, whose `Identification` has both names
    let short = node
        .children_with_tokens()
        .skip_while(|part| part.kind() != FOR_KW)
        .take_while(|part| part.kind() != IN_KW)
        .filter_map(|part| part.into_node())
        .find(|child| child.kind() == SHORT_NAME)
        .and_then(|child| short_name_of(&child));
    if named.is_none() && short.is_none() {
        return;
    }
    let variable = model.create(ElementKind::ReferenceUsage);
    model.add_owned(id, variable);
    if let Some(named) = named {
        model.set(variable, "declaredName", Value::String(named));
    }
    if let Some(short) = short {
        model.set(variable, "declaredShortName", Value::String(short));
    }
}

/// Reify the action a transition performs on its way across.
///
/// `transition t first a do send x to b then b;` writes the effect inline
/// and the parser leaves it as flat tokens, so nothing would otherwise
/// stand for it. The library declares that action as `TransitionAction::
/// effect`, which the inline one redefines, so it is reified under that
/// name -- `t.effect` then refers to what the transition actually does.
fn reify_effect(model: &mut Model, node: &SyntaxNode, transition: ElementId, built: &mut Built) {
    let mut after_do = false;
    let mut sends = false;
    let mut assigns = false;
    let mut accepts = false;
    for token in tokens(node) {
        match token {
            SyntaxKind::THEN_KW => break,
            SyntaxKind::DO_KW => after_do = true,
            SyntaxKind::SEND_KW if after_do => sends = true,
            SyntaxKind::ASSIGN_KW if after_do => assigns = true,
            SyntaxKind::ACCEPT_KW if after_do => accepts = true,
            _ => {}
        }
    }
    // `do action beep : Beep` declares the effect itself, and the
    // transition takes that declaration as it is built
    if !after_do || node.children().any(|child| declares_effect(&child)) {
        return;
    }
    // `do assign t := 0` is an assignment as `do send` is a send:
    // `EffectBehaviorUsage = ... | TransitionAssignmentActionUsage`.
    // Built as a plain action it kept neither what it assigns to nor
    // the value, which was read as the transition's own.
    let kind = if sends {
        ElementKind::SendActionUsage
    } else if assigns {
        ElementKind::AssignmentActionUsage
    } else if accepts {
        ElementKind::AcceptActionUsage
    } else {
        // `TransitionPerformActionUsage : PerformActionUsage`
        ElementKind::PerformActionUsage
    };
    let effect = model.create(kind);
    model.add_owned(transition, effect);
    // a name nobody wrote, and the one the published examples reach it by
    // (`delivering.effect.sentMessage`): it redefines the library's
    // `effect`, which the transition then does not inherit beside it
    model.set(effect, "declaredName", Value::String("effect".to_string()));
    model.set(transition, "effectAction", Value::RefList(vec![effect]));
    // `do send 1 to p` is a send action like any other, and
    // `validateSendActionParameters` counts the three parameters it is
    // handed whether the statement wrote a clause for each or not.
    let window = crate::clause(node, SyntaxKind::DO_KW).unwrap_or_else(|| node.text_range());
    let payload = accepts
        .then(|| reify_accept_payload(model, node, window, effect, built))
        .flatten();
    reify_action_arguments(model, node, window, effect, kind, payload, built);
}

/// Whether a declaration written in a transition statement is the effect
/// it carries across: the one written straight after its `do`.
fn declares_effect(child: &SyntaxNode) -> bool {
    matches!(child.kind(), SyntaxKind::DEFINITION | SyntaxKind::USAGE)
        && std::iter::successors(child.prev_sibling_or_token(), |it| {
            it.prev_sibling_or_token()
        })
        .find_map(|it| it.into_token().filter(|token| !token.kind().is_trivia()))
        .is_some_and(|token| token.kind() == SyntaxKind::DO_KW)
}

/// The connector a `CONNECTOR_STMT` reifies, keyed on its leading keyword.
///
/// `flow` and `message` are parsed as usages and already become elements
/// that way. The remaining connector statements the parser folds into this
/// node -- `first x then y` among them -- keep their pre-existing treatment
/// as plain statements with no element of their own.
fn connector_kind(node: &SyntaxNode) -> Option<ElementKind> {
    tokens(node).find_map(|token| match token {
        SyntaxKind::CONNECT_KW => Some(ElementKind::ConnectionUsage),
        SyntaxKind::BIND_KW => Some(ElementKind::BindingConnectorAsUsage),
        SyntaxKind::ALLOCATE_KW => Some(ElementKind::AllocationUsage),
        _ => None,
    })
}

/// The `CONTROL_STMT` forms that carry structure of their own: the two that
/// relate a source to a target (`transition [name] first x then y` and a
/// bare `first x then y`), and the named control nodes a succession can
/// point at (`merge continue;`, `join join1;`).
///
/// The node also covers `entry`/`exit`/`do`, loops and `then y` on its own,
/// which keep their pre-existing treatment as plain statements.
fn control_kind(node: &SyntaxNode) -> Option<ElementKind> {
    // `then merge continue;` is written as one statement but declares the
    // node; the declaration is what the rest of the flow refers to, so it
    // wins over the succession the leading `then` would otherwise make.
    // A portion keyword before the node's own is its prefix -- `snapshot
    // fork f;`, `ControlNodePrefix = RefPrefix ... ( portionKind =
    // PortionKind )?` -- so the node's keyword is asked for first.
    let portion = |kind: &ElementKind| *kind == ElementKind::OccurrenceUsage;
    let declared: Vec<ElementKind> = tokens(node).filter_map(control_node_kind).collect();
    if let Some(&declaration) = declared
        .iter()
        .find(|kind| !portion(kind))
        .or(declared.first())
    {
        return Some(declaration);
    }
    // `accept Go then s2;` in a state body is a transition out of the state
    // it is written in. Read as the succession its `then` would otherwise
    // make, the trigger has nothing standing for it and the transition
    // nothing to be found by.
    //
    // `if x then a;` after a decision node is the same shape. An `IfNode`
    // writes its branches in braces and no `then` at all, so the keyword is
    // what tells a branch of the flow from a structured node.
    if is_target_transition(node) || leaves_a_state(node) {
        return Some(ElementKind::TransitionUsage);
    }
    // `then if monitor.charge < 100 { ... }` declares the branch as much
    // as `then while c { ... }` declares the loop. The parser reads the
    // `if c` after a leading keyword as the conditional expression a
    // transition guard is written as, and what tells the two apart is
    // the braces: an `IfNode` writes its branches in them, and a guard
    // is followed by the `then` it guards.
    if node.children().any(|it| it.kind() == SyntaxKind::COND_EXPR)
        && node
            .children()
            .any(|it| it.kind() == SyntaxKind::BODY && has_token(&it, SyntaxKind::L_BRACE))
    {
        return Some(ElementKind::IfActionUsage);
    }
    // `then send new S() via p;` declares the action as much as `then merge
    // continue;` declares the node, and the declaration wins for the same
    // reason: read as the succession alone, the action the source wrote is
    // nowhere in the model. What the statement continues from is then the
    // step before it.
    // And only where the action is the statement's own: `transition t1 first
    // a do send 1 to p then b` writes one as the effect it carries across.
    let continues = (has_token(node, SyntaxKind::THEN_KW) || has_token(node, SyntaxKind::FIRST_KW))
        && !has_token(node, SyntaxKind::TRANSITION_KW)
        && !has_token(node, SyntaxKind::DO_KW);
    if continues {
        if let Some(declared) = tokens(node).find_map(|token| match token {
            SyntaxKind::SEND_KW => Some(ElementKind::SendActionUsage),
            SyntaxKind::ACCEPT_KW => Some(ElementKind::AcceptActionUsage),
            SyntaxKind::ASSIGN_KW => Some(ElementKind::AssignmentActionUsage),
            SyntaxKind::TERMINATE_KW => Some(ElementKind::TerminateActionUsage),
            // `then while c { ... }` and `then for i in xs { ... }`
            // declare the loop as much as `then merge continue;`
            // declares the node. Read in the order they are written the
            // leading `then` answers first, and the loop the source
            // wrote is in the model nowhere at all -- with the body it
            // was handed.
            SyntaxKind::WHILE_KW | SyntaxKind::UNTIL_KW | SyntaxKind::LOOP_KW => {
                Some(ElementKind::WhileLoopActionUsage)
            }
            SyntaxKind::FOR_KW => Some(ElementKind::ForLoopActionUsage),
            _ => None,
        }) {
            return Some(declared);
        }
    }
    let node_kind = tokens(node).find_map(|token| match token {
        SyntaxKind::TRANSITION_KW => Some(ElementKind::TransitionUsage),
        // `while x > 0 { ... }` and `for t in xs { ... }` are action
        // usages of their own (`WhileLoopActionUsage`,
        // `ForLoopActionUsage`). Without them the statement built
        // nothing, and what the loop body declared went with it.
        // `WhileLoopNode : WhileLoopActionUsage = ... ( 'while'
        // ExpressionParameterMember | 'loop' EmptyParameterMember ) ...`
        // -- a bare `loop { ... }` is the same node, asking nothing
        SyntaxKind::WHILE_KW | SyntaxKind::UNTIL_KW | SyntaxKind::LOOP_KW => {
            Some(ElementKind::WhileLoopActionUsage)
        }
        SyntaxKind::FOR_KW => Some(ElementKind::ForLoopActionUsage),
        SyntaxKind::IF_KW => Some(ElementKind::IfActionUsage),
        // `terminate c1;` -- unlike `merge m`, the name of a terminate
        // node comes before the keyword, so it is not one of the
        // declaring keywords a name is looked for after
        SyntaxKind::TERMINATE_KW => Some(ElementKind::TerminateActionUsage),
        // `send x via p;`, `accept sig : Sig;` and `assign x := 1;`
        // are action nodes of their own -- `SendNode :
        // SendActionUsage`, `AcceptNode : AcceptActionUsage`,
        // `AssignmentNode : AssignmentActionUsage` -- and each of them
        // was building nothing at all
        SyntaxKind::SEND_KW => Some(ElementKind::SendActionUsage),
        SyntaxKind::ACCEPT_KW => Some(ElementKind::AcceptActionUsage),
        SyntaxKind::ASSIGN_KW => Some(ElementKind::AssignmentActionUsage),
        // `first x;` on its own names which step comes first and writes no flow
        // at all. The flow is what a `then` writes, so `first a; then b;` is one
        // succession and not two. Read as a succession as well, the `first` took
        // the flow its `then` writes and left that one relating its own
        // declaration to itself.
        SyntaxKind::FIRST_KW if !has_token(node, SyntaxKind::THEN_KW) => {
            // A `Membership` rather than the `FeatureMembership` the
            // grammar names: this one refers to a member declared
            // elsewhere, the way an alias does, and the metaclasses
            // that fold into ownership are the ones an interchange
            // synthesizes rather than writes.
            Some(ElementKind::Membership)
        }
        SyntaxKind::FIRST_KW | SyntaxKind::THEN_KW => Some(ElementKind::SuccessionAsUsage),
        _ => None,
    });
    node_kind.or_else(|| {
        // `entry performSelfTest { ... }` and `do providePower;` are the
        // action itself, named as the one it performs
        // (`StatePerformActionUsage : PerformActionUsage`) rather than as
        // a wrapper around a declaration. Without this the subaction of
        // every state written that way is dropped, body and all.
        let subaction = matches!(
            tokens(node).next(),
            Some(SyntaxKind::ENTRY_KW | SyntaxKind::DO_KW | SyntaxKind::EXIT_KW)
        );
        let nests = node
            .children()
            .any(|child| matches!(child.kind(), SyntaxKind::DEFINITION | SyntaxKind::USAGE));
        let performs = node
            .children()
            .any(|child| child.kind() == SyntaxKind::NAME_REF);
        if subaction && !nests {
            // `entry;` on its own still declares an action -- an empty
            // one -- and `entry; then off;` is a succession out of it.
            // Building nothing left the succession relating one thing,
            // which `validateConnectorRelatedFeatures` says a concrete
            // connector cannot do.
            return Some(if performs {
                ElementKind::PerformActionUsage
            } else {
                ElementKind::ActionUsage
            });
        }
        None
    })
}

/// Whether a bare `then b;` is the transition out of the state, or of
/// whatever else that behaves, written before it: `StateBodyItem = ...
/// BehaviorUsageMember TargetTransitionUsageMember*`. After an `entry` it
/// is the succession of an `EntryTransitionMember`, and in the body of an
/// action a succession as well.
fn leaves_a_state(node: &SyntaxNode) -> bool {
    use SyntaxKind::*;
    let goes_on = |it: &SyntaxNode| tokens(it).next() == Some(THEN_KW);
    let declares = |it: &SyntaxNode| it.children().any(|child| child.kind() == USAGE);
    let bare = goes_on(node)
        && tokens(node).all(|it| it == THEN_KW || it.is_trivia())
        && node
            .children()
            .all(|it| matches!(it.kind(), NAME_REF | PATH_EXPR | BODY));
    let in_a_state = node
        .parent()
        .and_then(|body| body.parent())
        .is_some_and(|it| has_token(&it, STATE_KW) || has_token(&it, EXHIBIT_KW));
    // past the transitions out of the same one
    let before = std::iter::successors(node.prev_sibling(), |it| it.prev_sibling())
        .find(|it| !(is_target_transition(it) || goes_on(it) && !declares(it)));
    bare && in_a_state && before.is_some_and(|it| it.kind() == USAGE || goes_on(&it))
}

/// Whether a control statement is a transition rather than the succession
/// its `then` reads as.
///
/// `TargetTransitionUsage` puts a trigger, a guard or both before the
/// `then`; a bare `then b` outside a state and a `first a then b` are
/// successions. A guard alone is a transition too, and what tells `if hot
/// then cool;` from the
/// `if` node of a structured body is the `then`, which a node writing its
/// branches in braces does not have.
fn is_target_transition(node: &SyntaxNode) -> bool {
    // `else A3;` writes the branch a guard did not take, and writes no
    // `then` at all: `DefaultTargetSuccession : TransitionUsage =
    // 'else' TransitionSuccessionMember`. The `else` of a structured
    // `if c { ... } else { ... }` is a token of that one statement, so
    // a statement of its own that begins with the keyword is this.
    if matches!(tokens(node).next(), Some(SyntaxKind::ELSE_KW)) {
        return true;
    }
    tokens(node)
        .take_while(|token| *token != SyntaxKind::THEN_KW)
        .any(|token| matches!(token, SyntaxKind::ACCEPT_KW | SyntaxKind::IF_KW))
        && has_token(node, SyntaxKind::THEN_KW)
        || is_guarded_succession(node)
}

/// Whether a `first a if g then b` -- with or without `succession S` in
/// front -- guards the succession it writes, which makes it a transition:
/// `GuardedSuccession : TransitionUsage = ( 'succession' UsageDeclaration
/// )? 'first' FeatureChainMember GuardExpressionMember 'then'
/// TransitionSuccessionMember UsageBody`. Read as a plain succession, the
/// guard was in the model nowhere and the step ran unconditionally.
fn is_guarded_succession(node: &SyntaxNode) -> bool {
    let mut seen_first = false;
    for it in node.children_with_tokens() {
        match it.kind() {
            SyntaxKind::FIRST_KW => seen_first = true,
            SyntaxKind::THEN_KW => return false,
            SyntaxKind::COND_EXPR if seen_first => {
                return !it
                    .as_node()
                    .is_some_and(|cond| has_token(cond, SyntaxKind::QUESTION))
            }
            _ => {}
        }
    }
    false
}

/// The relationship a `RELATION_STMT` reifies, keyed on the keyword that
/// says which two things it relates.
///
/// `specialization s subtype A :> B;` writes as a statement of its own
/// what `classifier A :> B` writes as a clause, and KerML gives each form
/// the same metaclass. The leading `specialization`, `disjoining`,
/// `conjugation` and `inverting` only introduce a name for it, so the
/// keyword after them is what says which relationship it is.
fn relation_kind(node: &SyntaxNode) -> Option<ElementKind> {
    relation_tokens(node).find_map(|token| match token {
        SyntaxKind::SUBTYPE_KW => Some(ElementKind::Specialization),
        SyntaxKind::SUBCLASSIFIER_KW => Some(ElementKind::Subclassification),
        SyntaxKind::SUBSET_KW => Some(ElementKind::Subsetting),
        SyntaxKind::REDEFINITION_KW => Some(ElementKind::Redefinition),
        SyntaxKind::TYPING_KW => Some(ElementKind::FeatureTyping),
        SyntaxKind::CONJUGATE_KW => Some(ElementKind::Conjugation),
        SyntaxKind::DISJOINT_KW => Some(ElementKind::Disjoining),
        SyntaxKind::INVERSE_KW => Some(ElementKind::FeatureInverting),
        SyntaxKind::FEATURING_KW => Some(ElementKind::TypeFeaturing),
        _ => None,
    })
}

/// The keywords a relationship statement writes outside its body.
///
/// `disjoining d disjoint A from B;` puts `disjoint` and the first of the
/// two types it relates in a clause of their own, so the keyword that
/// says which relationship this is sits one level in.
fn relation_tokens(node: &SyntaxNode) -> impl Iterator<Item = SyntaxKind> {
    node.children_with_tokens()
        .flat_map(|part| match part {
            sysml_syntax::SyntaxElement::Token(token) => vec![token.kind()],
            sysml_syntax::SyntaxElement::Node(child) if child.kind() != SyntaxKind::BODY => {
                tokens(&child).collect()
            }
            sysml_syntax::SyntaxElement::Node(_) => Vec::new(),
        })
        .collect::<Vec<_>>()
        .into_iter()
}

/// The flags the notation writes as a keyword, and the property the
/// standard keeps each on.
///
/// `Message : FlowUsage = OccurrenceUsagePrefix 'message' ... {
/// isAbstract = true }` -- the specification has no metaclass of its own
/// for a message and marks it this way instead, which is what tells
/// `message m from a to b` from `flow f from a to b`.
const KEYWORD_FLAGS: [(SyntaxKind, &str); 13] = [
    (SyntaxKind::ABSTRACT_KW, "isAbstract"),
    // `class all C;`, `feature all f;`, `connector all from a to b;` --
    // `isSufficient ?= 'all'`. The same word in `import all P::*;` is
    // `isImportAll`, which an import carries and `isSufficient` it does not.
    (SyntaxKind::ALL_KW, "isSufficient"),
    (SyntaxKind::MESSAGE_KW, "isAbstract"),
    (SyntaxKind::CONSTANT_KW, "isConstant"),
    (SyntaxKind::CONST_KW, "isConstant"),
    (SyntaxKind::DERIVED_KW, "isDerived"),
    (SyntaxKind::INDIVIDUAL_KW, "isIndividual"),
    (SyntaxKind::ORDERED_KW, "isOrdered"),
    (SyntaxKind::PARALLEL_KW, "isParallel"),
    (SyntaxKind::PORTION_KW, "isPortion"),
    (SyntaxKind::STANDARD_KW, "isStandard"),
    (SyntaxKind::VAR_KW, "isVariable"),
    (SyntaxKind::VARIATION_KW, "isVariation"),
];

/// Every flag this builder reads off the source for any metaclass that
/// declares it.
///
/// The distinction this draws is what lets a reader tell one kind of
/// silence from another. An element of a metaclass that declares one of
/// these and carries no value for it is one whose source said nothing,
/// so what the specification declares as the property's default is the
/// answer. Any other property missing is this builder not building it,
/// which says nothing about the model at all.
pub const BUILT_FLAGS: [&str; 14] = [
    "isAbstract",
    "isConstant",
    "isDerived",
    "isEnd",
    "isIndividual",
    "isNegated",
    "isOrdered",
    "isParallel",
    "isPortion",
    "isStandard",
    "isSufficient",
    "isUnique",
    "isVariable",
    "isVariation",
];

/// The element a keyword declares when it appears inside a control
/// statement, if it declares one.
///
/// `then action b;` nests a `USAGE` the builder already descends into, but
/// `then merge continue;` and `then message m2 of T;` are parsed flat, so
/// the declaration only survives if this statement becomes it.
fn control_node_kind(token: SyntaxKind) -> Option<ElementKind> {
    match token {
        SyntaxKind::MERGE_KW => Some(ElementKind::MergeNode),
        SyntaxKind::DECIDE_KW => Some(ElementKind::DecisionNode),
        SyntaxKind::FORK_KW => Some(ElementKind::ForkNode),
        SyntaxKind::JOIN_KW => Some(ElementKind::JoinNode),
        SyntaxKind::MESSAGE_KW => Some(ElementKind::FlowUsage),
        // `then timeslice ownership[0..*] ordered { ... }` is written
        // flat the same way, and read as the succession alone it took
        // the portion's body with it: what the body declared came out
        // owned by the step rather than by the portion, which is what
        // `validateOccurrenceUsagePortionKind` -- a portion is owned by
        // an occurrence -- says of the result.
        SyntaxKind::SNAPSHOT_KW | SyntaxKind::TIMESLICE_KW => Some(ElementKind::OccurrenceUsage),
        _ => None,
    }
}

fn package_kind(node: &SyntaxNode) -> ElementKind {
    use SyntaxKind::*;
    if has_token(node, LIBRARY_KW) {
        ElementKind::LibraryPackage
    } else if has_token(node, NAMESPACE_KW) {
        ElementKind::Namespace
    } else {
        ElementKind::Package
    }
}

/// Does an import or an expose write filter conditions in brackets?
fn is_filtered(node: &SyntaxNode) -> bool {
    matches!(node.kind(), SyntaxKind::IMPORT | SyntaxKind::EXPOSE)
        && node
            .children()
            .any(|child| child.kind() == SyntaxKind::FILTER)
}

/// What a filtered import is written as, once its brackets are taken
/// off: the import its filter package owns.
fn filter_package_import_kind(node: &SyntaxNode) -> ElementKind {
    use SyntaxKind::*;
    let wildcard = node
        .children()
        .filter(|child| child.kind() == QUALIFIED_NAME)
        .flat_map(|qname| qname.descendants_with_tokens())
        .filter_map(|e| e.into_token())
        .any(|t| t.kind() == STAR);
    match wildcard {
        true => ElementKind::NamespaceImport,
        false => ElementKind::MembershipImport,
    }
}

fn import_kind(node: &SyntaxNode) -> ElementKind {
    use SyntaxKind::*;
    // `ImportedNamespace = QualifiedName '::' '*' ( '::' isRecursive ?=
    // '**' )?` and `ImportedMembership = QualifiedName ( '::' isRecursive
    // ?= '**' )?`: the `*` is what imports a namespace's members. `import
    // A::**;` imports `A` itself and everything under it; read as the
    // import of `A`'s members, it was `A::*::**` and `A` did not arrive.
    let wildcard = node
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .any(|t| t.kind() == STAR);
    // `expose` is not an import: a view exposes what it shows, and the
    // standard has metaclasses of its own for it
    // (`exposes-compartment-element = MembershipExpose | NamespaceExpose`).
    // `import A::Q[@Safety];` names one member and imports a namespace
    // all the same: `NamespaceImport = ... | importedNamespace =
    // FilterPackage`, the package that imports `A::Q` and filters it.
    let wildcard = wildcard || is_filtered(node);
    match (node.kind() == EXPOSE, wildcard) {
        (true, true) => ElementKind::NamespaceExpose,
        (true, false) => ElementKind::MembershipExpose,
        (false, true) => ElementKind::NamespaceImport,
        (false, false) => ElementKind::MembershipImport,
    }
}

fn definition_kind(node: &SyntaxNode) -> ElementKind {
    use SyntaxKind::*;
    let kws = kind_keywords(node);
    let name = match kws.first() {
        Some(PART_KW) => "PartDefinition",
        Some(ATTRIBUTE_KW) => "AttributeDefinition",
        Some(PORT_KW) => "PortDefinition",
        Some(ITEM_KW) => "ItemDefinition",
        Some(ACTION_KW) => "ActionDefinition",
        Some(CALC_KW) => "CalculationDefinition",
        Some(STATE_KW) => "StateDefinition",
        Some(CONSTRAINT_KW) => "ConstraintDefinition",
        Some(REQUIREMENT_KW) => "RequirementDefinition",
        Some(CONNECTION_KW) => "ConnectionDefinition",
        Some(INTERFACE_KW) => "InterfaceDefinition",
        Some(ALLOCATION_KW) => "AllocationDefinition",
        Some(ENUM_KW) => "EnumerationDefinition",
        Some(OCCURRENCE_KW) => "OccurrenceDefinition",
        Some(VIEW_KW) => "ViewDefinition",
        Some(VIEWPOINT_KW) => "ViewpointDefinition",
        Some(RENDERING_KW) => "RenderingDefinition",
        Some(METADATA_KW) => "MetadataDefinition",
        Some(CONCERN_KW) => "ConcernDefinition",
        Some(CASE_KW) => "CaseDefinition",
        Some(USE_KW) => "UseCaseDefinition",
        Some(ANALYSIS_KW) => "AnalysisCaseDefinition",
        Some(VERIFICATION_KW) => "VerificationCaseDefinition",
        Some(FLOW_KW) | Some(SUCCESSION_KW) => "FlowDefinition",
        // KerML classifiers
        Some(TYPE_KW) => "Type",
        Some(CLASSIFIER_KW) => "Classifier",
        Some(CLASS_KW) => "Class",
        Some(DATATYPE_KW) => "DataType",
        Some(STRUCT_KW) => "Structure",
        Some(ASSOC_KW) => {
            if kws.contains(&STRUCT_KW) {
                "AssociationStructure"
            } else {
                "Association"
            }
        }
        Some(BEHAVIOR_KW) => "Behavior",
        Some(FUNCTION_KW) => "Function",
        Some(PREDICATE_KW) => "Predicate",
        Some(INTERACTION_KW) => "Interaction",
        Some(METACLASS_KW) => "Metaclass",
        // `IndividualDefinition : OccurrenceDefinition =
        // BasicDefinitionPrefix? isIndividual ?= 'individual'
        // DefinitionExtensionKeyword* 'def' Definition` -- `individual
        // def IO1;` names no kind and is an occurrence definition all
        // the same, which is what `isIndividual` is declared on. Read as
        // a definition of unspecified kind it would not be individual at
        // all, and the usages typed by it would have no individual definition
        // to have.
        _ if has_token(node, INDIVIDUAL_KW) => "OccurrenceDefinition",
        // What is left is `#service def X`, which takes its kind from the
        // user-defined keyword rather than naming one: a SysML definition
        // of unspecified kind, not a bare KerML classifier. Every other
        // definition the parser builds carries one of the keywords above.
        _ => "Definition",
    };
    kind_or(name, ElementKind::Classifier)
}

fn usage_kind(
    node: &SyntaxNode,
    owner: Option<ElementId>,
    model: &Model,
    dialect: sysml_syntax::Dialect,
) -> ElementKind {
    use SyntaxKind::*;
    let kws = kind_keywords(node);
    let scope: Vec<SyntaxKind> = scope_tokens(node).chain(leading_keywords(node)).collect();
    // `assert not satisfy R by p;` asserts a satisfaction, which the
    // grammar makes a `SatisfyRequirementUsage`; `assert` says how
    // strongly it is claimed, not what kind of usage it is. Reading the
    // keywords in the order they were written answers with whichever came
    // first, and `assert` always comes first.
    if scope.contains(&SATISFY_KW) {
        return kind_or("SatisfyRequirementUsage", ElementKind::Usage);
    }
    let adapts = scope.iter().any(|token| {
        matches!(
            token,
            PERFORM_KW
                | EXHIBIT_KW
                | EVENT_KW
                | INCLUDE_KW
                | ASSERT_KW
                | ASSUME_KW
                | REQUIRE_KW
                | FRAME_KW
                | VERIFY_KW
        )
    });
    let acts = scope.iter().any(|token| {
        matches!(
            token,
            ACCEPT_KW | SEND_KW | ASSIGN_KW | TERMINATE_KW | WHILE_KW | LOOP_KW | FOR_KW
        )
    });
    // adapter keywords take precedence: `perform action a` is a
    // PerformActionUsage, not an ActionUsage
    for token in scope {
        let candidate = match token {
            PERFORM_KW => Some("PerformActionUsage"),
            EXHIBIT_KW => Some("ExhibitStateUsage"),
            EVENT_KW => Some("EventOccurrenceUsage"),
            INCLUDE_KW => Some("IncludeUseCaseUsage"),
            ASSERT_KW => Some("AssertConstraintUsage"),
            MESSAGE_KW => Some("FlowUsage"),
            // `action stop terminate;` -- `TerminateNode :
            // TerminateActionUsage = ... 'terminate' ...`, so the keyword
            // fixes the metaclass however the action was introduced
            TERMINATE_KW => Some("TerminateActionUsage"),
            // `action publish send ... via p` carries the library's payload
            // parameters (sentMessage, acceptedMessage)
            SEND_KW => Some("SendActionUsage"),
            ACCEPT_KW => Some("AcceptActionUsage"),
            // `action a1 assign x := 2;` assigns to `x`; it is not an
            // action that happens to have a value of its own
            // (`AssignmentNode : AssignmentActionUsage`)
            ASSIGN_KW => Some("AssignmentActionUsage"),
            // roles that fix the metaclass without a kind keyword of
            // their own: an actor or stakeholder is a part, an objective
            // a requirement
            ACTOR_KW | STAKEHOLDER_KW => Some("PartUsage"),
            // `render asTree : Tree;` is a rendering usage; without the
            // keyword it arrives as the bare reference a usage with no
            // kind keyword would
            RENDER_KW => Some("RenderingUsage"),
            // `PortionUsage : OccurrenceUsage = ... portionKind =
            // PortionKind ...` -- the portion keyword stands where a kind
            // keyword would, and without it `snapshot s : O;` arrives as
            // the bare reference a usage with no keyword at all would
            // `IndividualUsage : OccurrenceUsage = ... isIndividual ?=
            // 'individual' ...` the same way. Only where there is no kind
            // keyword: `individual part x : X;` is a part that is one
            // individual, and it says so before it says `part`.
            // And only where nothing after it says what kind of usage it
            // is: `individual event o;` is an event occurrence that is
            // one individual, the prefix being `OccurrenceUsagePrefix`.
            // So does `snapshot accept s;`, an action that is a portion.
            SNAPSHOT_KW | TIMESLICE_KW | INDIVIDUAL_KW if kws.is_empty() && !adapts && !acts => {
                Some("OccurrenceUsage")
            }
            OBJECTIVE_KW => Some("RequirementUsage"),
            // `RequirementConstraintUsage : ConstraintUsage`,
            // `FramedConcernUsage : ConcernUsage` and
            // `RequirementVerificationUsage : RequirementUsage` -- each
            // may be written as a bare reference to what it names, and
            // read as one it arrived as the plain reference a usage
            // with no keyword would. A reference is not composite, and
            // `validateRequirementConstraintMembershipIsComposite` says
            // what a requirement frames or assumes must be.
            ASSUME_KW | REQUIRE_KW => Some("ConstraintUsage"),
            FRAME_KW => Some("ConcernUsage"),
            VERIFY_KW => Some("RequirementUsage"),
            _ => None,
        };
        if let Some(name) = candidate {
            return kind_or(name, ElementKind::Usage);
        }
    }
    // `action aLoop while c { ... }` names the loop it declares:
    // `WhileLoopNode : WhileLoopActionUsage = ActionNodePrefix ( 'while'
    // ... ) ...`, where the `action` before it introduces a name rather
    // than a plain action. Read as one, the loop is in the model
    // nowhere and the `until` after it stands for a second.
    if let Some(loops) = tokens(node).find_map(|token| match token {
        WHILE_KW | UNTIL_KW | LOOP_KW => Some(ElementKind::WhileLoopActionUsage),
        FOR_KW => Some(ElementKind::ForLoopActionUsage),
        _ => None,
    }) {
        return loops;
    }
    // `action i if c { ... } else { ... }` names the branch it declares
    // the same way: `IfNode : IfActionUsage = ActionNodePrefix 'if'
    // ExpressionParameterMember ActionBodyParameterMember ( 'else' ... )?`.
    // The `if c` with no `?` is what a node asks, and a value's
    // conditional is written inside the value.
    if matches!(kws.first(), None | Some(ACTION_KW))
        && node.children().any(|it| {
            it.kind() == COND_EXPR && tokens(&it).next() == Some(IF_KW) && !has_token(&it, QUESTION)
        })
    {
        return ElementKind::IfActionUsage;
    }
    let name = match kws.first() {
        Some(PART_KW) => "PartUsage",
        Some(ATTRIBUTE_KW) => "AttributeUsage",
        Some(PORT_KW) => "PortUsage",
        Some(ITEM_KW) => "ItemUsage",
        // `entry action e;`, `do action d;`, `exit action x;` and the `do
        // action d` of a transition perform the action they declare:
        // `StatePerformActionUsage : PerformActionUsage =
        // PerformActionUsageDeclaration ActionBody` and
        // `TransitionPerformActionUsage : PerformActionUsage` the same,
        // with `PerformActionUsageDeclaration = ( OwnedReferenceSubsetting
        // ... | 'action' UsageDeclaration ) ValuePart?`. The library's own
        // interchange file has `entryAction`, `doAction` and `exitAction`
        // of `States::StateAction` as the three it is.
        Some(ACTION_KW)
            if leading_keywords(node).any(|it| matches!(it, ENTRY_KW | DO_KW | EXIT_KW)) =>
        {
            "PerformActionUsage"
        }
        Some(ACTION_KW) => "ActionUsage",
        Some(CALC_KW) => "CalculationUsage",
        Some(STATE_KW) => "StateUsage",
        Some(CONSTRAINT_KW) => "ConstraintUsage",
        Some(REQUIREMENT_KW) => "RequirementUsage",
        Some(CONNECTION_KW) => "ConnectionUsage",
        Some(INTERFACE_KW) => "InterfaceUsage",
        Some(ALLOCATION_KW) => "AllocationUsage",
        Some(ENUM_KW) => "EnumerationUsage",
        Some(OCCURRENCE_KW) => "OccurrenceUsage",
        Some(VIEW_KW) => "ViewUsage",
        Some(VIEWPOINT_KW) => "ViewpointUsage",
        Some(RENDERING_KW) => "RenderingUsage",
        // `metadata Classified { ... }` declares one rather than
        // annotating with one, and KerML calls what it declares a
        // `MetadataFeature` -- the same distinction the prefix
        // annotation makes above.
        Some(METADATA_KW) if dialect == sysml_syntax::Dialect::KerML => "MetadataFeature",
        Some(METADATA_KW) => "MetadataUsage",
        // `@m : M;` declares the same thing under the other spelling:
        // `MetadataUsage = ... ( '@' | 'metadata' ) MetadataUsageDeclaration`
        // whatever stands in front of the `@`, a visibility or a `#M`
        _ if has_token(node, AT) => match dialect {
            sysml_syntax::Dialect::KerML => "MetadataFeature",
            sysml_syntax::Dialect::SysML => "MetadataUsage",
        },
        Some(CONCERN_KW) => "ConcernUsage",
        Some(CASE_KW) => "CaseUsage",
        Some(USE_KW) => "UseCaseUsage",
        Some(ANALYSIS_KW) => "AnalysisCaseUsage",
        Some(VERIFICATION_KW) => "VerificationCaseUsage",
        Some(FLOW_KW) => "FlowUsage",
        // `succession flow x from a to b` is a SuccessionFlowUsage; a
        // bare `succession a then b` is a SuccessionAsUsage. The keyword
        // that follows is what tells them apart.
        Some(SUCCESSION_KW) if kws.get(1) == Some(&FLOW_KW) => "SuccessionFlowUsage",
        Some(SUCCESSION_KW) if is_guarded_succession(node) => "TransitionUsage",
        Some(SUCCESSION_KW) => "SuccessionAsUsage",
        // KerML features
        Some(FEATURE_KW) => "Feature",
        Some(STEP_KW) => "Step",
        Some(EXPR_KW) => "Expression",
        Some(BOOL_KW) => "BooleanExpression",
        Some(INV_KW) => "Invariant",
        Some(CONNECTOR_KW) => "Connector",
        Some(BINDING_KW) => "BindingConnector",
        // `MultiplicitySubset : Multiplicity = 'multiplicity' Identification
        // Subsets TypeBody` and `MultiplicityRange = 'multiplicity'
        // Identification MultiplicityBounds TypeBody`: written with bounds,
        // the declaration is the range itself and not a multiplicity
        // owning one.
        Some(MULTIPLICITY_KW) if node.children().any(|it| it.kind() == MULTIPLICITY) => {
            "MultiplicityRange"
        }
        Some(MULTIPLICITY_KW) => "Multiplicity",
        // `EnumeratedValue : EnumerationUsage = 'enum'? Usage` -- a value
        // written in an enumeration body names no kind, and reading it as
        // a plain reference leaves the enumeration with no values at all.
        _ if owner
            .is_some_and(|owner| model.kind(owner).is_a(ElementKind::EnumerationDefinition)) =>
        {
            "EnumerationUsage"
        }
        // KerML lets a feature leave out the `feature` keyword where a
        // modifier stands in front of it -- `composite tanks : Tank;`,
        // `in test : Boolean;`, `end guardedLink [0..1]` -- and it is a
        // plain feature. `ReferenceUsage` is SysML's, and reading one
        // into a KerML file makes every such declaration referential
        // whatever it says.
        _ if dialect == sysml_syntax::Dialect::KerML => "Feature",
        // What an interface connects is ports, and an end of one that
        // names no kind is a port: `DefaultInterfaceEnd : PortUsage =
        // isEnd ?= 'end' Usage` in a body, and `InterfaceEnd : PortUsage
        // = ... ( declaredName = NAME REFERENCES )?
        // ownedRelationship += OwnedReferenceSubsetting` after `connect`.
        _ if owner.is_some_and(|owner| {
            matches!(
                model.kind(owner),
                ElementKind::InterfaceDefinition | ElementKind::InterfaceUsage
            )
        }) && (has_token(node, END_KW) || writes_an_end(node)) =>
        {
            "PortUsage"
        }
        // A usage that names no kind is a reference: `ref x;` spells it
        // out, and `subject s;` or a bare `x : T;` mean the same thing.
        _ => "ReferenceUsage",
    };
    kind_or(name, ElementKind::Usage)
}

/// The metaclass each notation gives the connectors both write alike.
///
/// KerML and SysML share `flow`, `succession flow`, `succession` and
/// `binding`, and each builds its own metaclass from them: KerML's `Flow`,
/// `SuccessionFlow`, `Succession` and `BindingConnector` are steps and
/// features, and SysML's `FlowUsage`, `SuccessionFlowUsage`,
/// `SuccessionAsUsage` and `BindingConnectorAsUsage` the usages that
/// specialize them (`Flow : FlowUsage = ...`, `BindingConnector :
/// BindingConnectorAsUsage = ...` in the SysML grammar). The keywords say
/// which connector; the file says which of the pair. SysML's `bind` is
/// no KerML keyword, so a KerML file writes no `BindingConnectorAsUsage`
/// to be turned back.
fn in_dialect(kind: ElementKind, dialect: sysml_syntax::Dialect) -> ElementKind {
    match dialect {
        sysml_syntax::Dialect::KerML => match kind {
            ElementKind::FlowUsage => ElementKind::Flow,
            ElementKind::SuccessionFlowUsage => ElementKind::SuccessionFlow,
            ElementKind::SuccessionAsUsage => ElementKind::Succession,
            other => other,
        },
        sysml_syntax::Dialect::SysML => match kind {
            ElementKind::BindingConnector => ElementKind::BindingConnectorAsUsage,
            other => other,
        },
    }
}

fn kind_or(name: &str, fallback: ElementKind) -> ElementKind {
    ElementKind::from_name(name).unwrap_or(fallback)
}

fn tokens(node: &SyntaxNode) -> impl Iterator<Item = SyntaxKind> + '_ {
    node.children_with_tokens()
        .filter_map(|e| e.into_token())
        .map(|t| t.kind())
}

/// The visibility written before a member, when the default was overridden.
fn member_visibility(node: &SyntaxNode) -> Option<Vis> {
    use SyntaxKind::*;
    with_wrapper(node).find_map(|scope| {
        tokens(&scope).find_map(|token| match token {
            PRIVATE_KW => Some(Vis::Private),
            PROTECTED_KW => Some(Vis::Protected),
            PUBLIC_KW => Some(Vis::Public),
            _ => None,
        })
    })
}

/// The syntactic role a member was declared in, when it has one: what
/// makes `subject veh : Vehicle;` a subject rather than a plain feature.
fn member_role(node: &SyntaxNode) -> Option<Role> {
    use SyntaxKind::*;
    // `entry action a;` puts its keyword before the usage, not inside it
    let mut before = node.prev_sibling_or_token();
    while let Some(part) = before {
        match &part {
            sysml_syntax::SyntaxElement::Token(token) if token.kind().is_trivia() => {
                before = part.prev_sibling_or_token();
            }
            sysml_syntax::SyntaxElement::Token(token) => {
                // ... unless the keyword sits in the middle of a
                // statement: the `do` of `accept s do action D then S2`
                // says what a transition does, not what the state does
                let leads = node.parent().is_none_or(|parent| {
                    parent.kind() != CONTROL_STMT
                        || matches!(tokens(&parent).next(), Some(ENTRY_KW | DO_KW | EXIT_KW))
                });
                let role = match token.kind() {
                    ENTRY_KW => Some(Role::Entry),
                    DO_KW if leads => Some(Role::Do),
                    EXIT_KW => Some(Role::Exit),
                    _ => None,
                };
                if role.is_some() {
                    return role;
                }
                break;
            }
            _ => break,
        }
    }
    // `do providePower;` is the subaction itself rather than a wrapper
    // around one, so its keyword is on the statement. It only says which
    // subaction it is when it leads: the `do` in `transition ... do send
    // x then b` says what that transition does on the way across.
    if node.kind() == CONTROL_STMT {
        match tokens(node).next() {
            Some(ENTRY_KW) => return Some(Role::Entry),
            Some(DO_KW) => return Some(Role::Do),
            Some(EXIT_KW) => return Some(Role::Exit),
            _ => {}
        }
    }
    with_wrapper(node).find_map(|scope| {
        // Every one of these leads the declaration it is the role of:
        // `subject veh : Vehicle;`, `frame concern c;`, `return x;`.
        // Only visibility may come before -- prefix metadata is a node
        // of its own and no token of this scope at all, and a modifier
        // cannot, since a member that opens with one is read as a
        // declaration before any of these is looked for. Not the
        // modifiers in general, at any rate: `variant` is one of them
        // and is a role itself.
        //
        // Asked of every token instead, the answer was whichever role
        // keyword turned up anywhere in the declaration -- and a
        // declaration collects loose keywords, because a reserved word
        // written as a name is swept up into it. `part frame : R;` came
        // out as a framed concern, which the standard makes a kind of
        // requirement constraint, so two of the specification's
        // constraints about requirements were violated by a file that
        // declares none.
        let lead = tokens(&scope).find(|token| !token.is_trivia() && !token.is_visibility_kw())?;
        match lead {
            SUBJECT_KW => Some(Role::Subject),
            ACTOR_KW => Some(Role::Actor),
            STAKEHOLDER_KW => Some(Role::Stakeholder),
            OBJECTIVE_KW => Some(Role::Objective),
            VARIANT_KW => Some(Role::Variant),
            RETURN_KW => Some(Role::Return),
            // a requirement's constraints and concerns; a state's
            // subactions never reach here -- their keyword sits before
            // the usage and is caught above
            ASSUME_KW => Some(Role::Assume),
            REQUIRE_KW => Some(Role::Require),
            FRAME_KW => Some(Role::Frame),
            VERIFY_KW => Some(Role::Verify),
            // `ViewRenderingMembership` -- how a view is drawn is a
            // member of it, and the standard has a membership of its own
            // for saying so
            RENDER_KW => Some(Role::Render),
            _ => None,
        }
    })
}

/// Whether a feature is part of what its owner is, rather than something
/// the owner only refers to.
///
/// The rules are the standard's own. `ref` says reference outright, and
/// KerML makes a reference of anything with a direction, anything that is
/// a connector end, and anything with no featuring type. Everything else a
/// type owns is composite: `port def P { part x; }` too, which is how
/// `validatePortDefinitionOwnedUsagesNotComposite` has something to refuse.
fn is_composite(node: &SyntaxNode, kind: ElementKind, owning: ElementKind) -> bool {
    if scope_has(node, SyntaxKind::REF_KW)
        || kind == ElementKind::ReferenceUsage
        || has_token(node, SyntaxKind::END_KW)
        || declared_direction(node).is_some()
    {
        return false;
    }
    // `validateAttributeUsageIsReference: isReference` -- "An
    // AttributeUsage is always referential", and the same of an
    // `EventOccurrenceUsage`. A value is not something its owner is made
    // of, whether or not the source wrote `ref`.
    if kind.is_a(ElementKind::AttributeUsage) || kind.is_a(ElementKind::EventOccurrenceUsage) {
        return false;
    }
    // The two notations default the other way about. KerML writes
    // `composite feature ...` where it means one, and the metamodel
    // declares `isComposite = false` for everything else; SysML's `part
    // wheel;` is what its owner is made of unless it says `ref`. So a
    // feature declared in KerML is composite only where it says so,
    // and a usage is composite unless it says otherwise.
    if !kind.is_a(ElementKind::Usage) {
        return has_token(node, SyntaxKind::COMPOSITE_KW);
    }
    composes(kind, owning)
}

/// Whether what `owning` owns of kind `kind` is part of it, where the
/// notation says nothing of it.
fn composes(kind: ElementKind, owning: ElementKind) -> bool {
    // `validateAttributeDefinitionFeatures` and its usage twin --
    // "the features of an attribute are all referential". A data value
    // has no parts, so nothing declared inside one is something it is
    // made of, whatever kind that thing is: `attribute def
    // SampledFunction { assert constraint { ... } }` asserts something
    // about a sampled function rather than adding a part to it.
    if owning.is_a(ElementKind::DataType) || owning.is_a(ElementKind::AttributeUsage) {
        return false;
    }
    // `validatePortUsageIsReference` -- a port owned by anything that is
    // not itself a port is referential. `part def P { port p; }` says
    // where a P connects, not what one is made of.
    // In a port it is what a succession and a binding are: the standard's
    // own files have neither composite, and Annex A writes one there.
    let in_a_port = owning.is_a(ElementKind::PortDefinition) || owning.is_a(ElementKind::PortUsage);
    let refers = match in_a_port {
        true => &[
            ElementKind::SuccessionAsUsage,
            ElementKind::BindingConnectorAsUsage,
        ][..],
        false => &[ElementKind::PortUsage],
    };
    !refers.iter().any(|&it| kind.is_a(it))
}

/// Stand the declaration after a cross feature up as the end, and give
/// it the cross feature written in front of it.
///
/// `validateFeatureEndNotDerivedAbstractCompositeOrPortion` -- an end is
/// what a link relates, not something its association is made of, and
/// `end inCart[0..1] item cart : Cart;` would otherwise leave `cart`
/// composite for having been written as a usage.
///
/// And what stands before the `end` is the end's as well: `FeaturePrefix
/// = ( EndFeaturePrefix ( ownedRelationship += OwnedCrossFeatureMember
/// )? ...`, with `EndFeaturePrefix : Feature = ( isConstant ?= 'const' {
/// isVariable = true } )? isEnd ?= 'end'`. Read off the statement the
/// cross feature was built from, `const end [1] feature a;` made the
/// `[1]` constant and left `a` as it was. (SysML has nothing before its
/// `end`, and the `constant` of `end constant x part a;` is `x`'s.)
fn takes_the_cross_feature(model: &mut Model, end: ElementId, cross: ElementId, node: &SyntaxNode) {
    takes_the_end_role(model, end);
    model.set_end_member(end);
    // `const end abstract flow f;`, not `end const x feature f;`
    let words: Vec<SyntaxKind> = node
        .children_with_tokens()
        .filter_map(|it| it.into_token())
        .map(|it| it.kind())
        .filter(|it| !it.is_trivia())
        .collect();
    let at = |word| words.iter().position(|&it| it == word);
    let before = at(SyntaxKind::CONST_KW).is_some_and(|it| Some(it) < at(SyntaxKind::END_KW));
    for flag in ["isConstant", "isVariable"] {
        if before && model.flag(cross, flag) && model.kind(end).feature(flag).is_some() {
            model.set(end, flag, Value::Bool(true));
            model.set(cross, flag, Value::Bool(false));
        }
    }
    if let Some(visibility) = model.member_visibility(cross) {
        // and so is the visibility: the cross feature is no member of
        // what the end is one of
        model.set_member_visibility(end, visibility);
        model.set_member_visibility(cross, Vis::Public);
    }
    model.add_owned(end, cross);
}

/// Say that a declaration is one of the ends its connector relates.
///
/// `validateFeatureEndNotDerivedAbstractCompositeOrPortion` -- an end is
/// what a link relates, not something its connector is made of.
fn takes_the_end_role(model: &mut Model, end: ElementId) {
    if model.kind(end).feature("isEnd").is_some() {
        model.set(end, "isEnd", Value::Bool(true));
    }
    if model.kind(end).feature("isComposite").is_some() {
        model.set(end, "isComposite", Value::Bool(false));
    }
}

/// The end declaration a cross feature was written in front of.
///
/// `end owningEntities[1..*] feature owner : LegalEntity;` -- what
/// stands between the `end` and the declaration after it is the cross
/// feature (`EndFeaturePrefix ( ownedRelationship +=
/// OwnedCrossFeatureMember )? FeatureDeclaration`), and the declaration
/// is the end itself. Written without one, `end feature owner :
/// LegalEntity;` puts the keyword in this node and declares no nested
/// element at all.
fn crossing_declaration(node: &SyntaxNode) -> Option<SyntaxNode> {
    if node.kind() != SyntaxKind::USAGE || !has_token(node, SyntaxKind::END_KW) {
        return None;
    }
    // `end connector from e ::> a to b;` is an end of its own kind, and
    // `e` one of its ends
    if node
        .children_with_tokens()
        .filter_map(|it| it.into_token())
        .any(|it| it.kind().is_def_kind_kw())
    {
        return None;
    }
    // and `end x bind a = b;` is a binding with the cross feature `x`
    node.children().find(|it| {
        matches!(
            it.kind(),
            SyntaxKind::DEFINITION
                | SyntaxKind::USAGE
                | SyntaxKind::CONNECTOR_STMT
                | SyntaxKind::CONTROL_STMT
        )
    })
}

/// Whether a node writes its flow in braces rather than in the
/// statement itself.
pub fn structured_node(kind: ElementKind) -> bool {
    matches!(
        kind,
        ElementKind::IfActionUsage
            | ElementKind::WhileLoopActionUsage
            | ElementKind::ForLoopActionUsage
    )
}

/// Whether a declaration written inside a control statement is the body
/// the node is handed rather than a step beside it.
///
/// `ActionBodyParameter : ActionUsage = ( 'action' UsageDeclaration? )?
/// '{' ActionBodyItem* '}'` -- the braces are what make it a body, so a
/// declaration ending in `;` is a step of the flow whatever it is
/// written after.
fn handed_body(kind: ElementKind, child: &SyntaxNode) -> bool {
    structured_node(kind)
        && child
            .children()
            .any(|it| it.kind() == SyntaxKind::BODY && has_token(&it, SyntaxKind::L_BRACE))
}

/// The one parameter a structured control node's braces stand for.
///
/// `if c { a; b; }` hands the node a single body, not two members of
/// its own, and the same of a loop's. A body written as `;` rather than
/// in braces stands for nothing and is not one.
fn body_parameter(model: &mut Model, id: ElementId, body: &SyntaxNode) -> Option<ElementId> {
    if !structured_node(model.kind(id)) || !has_token(body, SyntaxKind::L_BRACE) {
        return None;
    }
    let parameter = model.create(ElementKind::ActionUsage);
    model.add_owned(id, parameter);
    // Handed to the node rather than part of it:
    // `ActionBodyParameterMember : ParameterMembership`, and
    // `validateUsageIsReferential` says what is handed to a behaviour is
    // not something it is made of.
    model.set(parameter, "direction", Value::EnumLit("in"));
    model.set(parameter, "isComposite", Value::Bool(false));
    Some(parameter)
}

/// The direction a feature was declared with (`in`, `out`, `inout`).
fn declared_direction(node: &SyntaxNode) -> Option<&'static str> {
    use SyntaxKind::*;
    // `for i in xs { ... }` writes `in` to say what it iterates over, not
    // which way anything is passed. What a control statement has is
    // written in front of all of it, `out first a then b;`.
    if node.kind() == CONTROL_STMT {
        return tokens(node)
            .take_while(|it| it.is_trivia() || it.is_modifier_kw() || it.is_visibility_kw())
            .find_map(direction_word);
    }
    with_wrapper(node).find_map(|scope| {
        tokens(&scope)
            // nor does the `in` of a loop that has a name of its own,
            // `action a for i in xs { ... }`
            .take_while(|&token| token != FOR_KW)
            .find_map(direction_word)
    })
}

/// The direction a keyword gives a feature.
fn direction_word(token: SyntaxKind) -> Option<&'static str> {
    match token {
        SyntaxKind::INOUT_KW => Some("inout"),
        SyntaxKind::IN_KW => Some("in"),
        SyntaxKind::OUT_KW => Some("out"),
        _ => None,
    }
}

/// The keywords a statement wrote immediately before the declaration it
/// wraps.
///
/// `then event occurrence b;` leaves `event` on the succession and
/// `occurrence b` one level in, so the declaration cannot see the keyword
/// that says what it is. Only the run directly before it counts: in
/// `accept x then send y;` what precedes `y` is `send`, not `accept`.
fn leading_keywords(node: &SyntaxNode) -> impl Iterator<Item = SyntaxKind> {
    let mut leading = Vec::new();
    if let Some(parent) = node
        .parent()
        .filter(|p| p.kind() == SyntaxKind::CONTROL_STMT)
    {
        for part in parent.children_with_tokens() {
            if part.as_node() == Some(node) {
                break;
            }
            match part {
                sysml_syntax::SyntaxElement::Node(_) => leading.clear(),
                sysml_syntax::SyntaxElement::Token(token) if !token.kind().is_trivia() => {
                    leading.push(token.kind())
                }
                _ => {}
            }
        }
    }
    leading.into_iter()
}

/// Whether this node is an anonymous prefix wrapper: a declaration
/// carrying only the keywords written before another declaration, which is
/// its one child.
///
/// `variant part optA;` and `in event occurrence ieo;` parse this way. The
/// wrapper names nothing; what it says describes the declaration it wraps.
/// A connector end really does own what it nests, so `end` is never a
/// wrapper.
///
/// Nor is a declaration that says anything of its own besides:
/// `connection : C connect x references t.a to y references w.b;` is
/// nameless and nests its two ends, and taken for a wrapper the connection
/// would be built as nothing -- its ends would become members of what owns
/// it, and its type would never be looked up.
fn is_prefix_wrapper(node: &SyntaxNode) -> bool {
    use SyntaxKind::*;
    // `variant bind a = b;` wraps a connector the same way: `variant`
    // may lead any `VariantUsageElement`, a `BindingConnectorAsUsage` or
    // a `SuccessionAsUsage` among them
    let leads_variant = tokens(node).next() == Some(VARIANT_KW);
    let wrapped = |kind: SyntaxKind| {
        matches!(kind, DEFINITION | USAGE)
            || (leads_variant && matches!(kind, CONNECTOR_STMT | CONTROL_STMT))
    };
    matches!(node.kind(), DEFINITION | USAGE)
        && !has_token(node, END_KW)
        && declared_name(node).is_none()
        && node.children().any(|child| wrapped(child.kind()))
        && node
            .children()
            .all(|child| wrapped(child.kind()) || matches!(child.kind(), BODY | PREFIX_METADATA))
        && !tokens(node).any(|token| {
            matches!(
                token,
                CONNECT_KW | ALLOCATE_KW | BIND_KW | FROM_KW | TO_KW | FIRST_KW | THEN_KW
            )
        })
}

/// The node and, when the node was hoisted out of an anonymous wrapper
/// (`variant part optA;` parses as a wrapper around `part optA`), the
/// wrapper too -- the keywords that describe the member sit on it.
fn with_wrapper(node: &SyntaxNode) -> impl Iterator<Item = SyntaxNode> {
    let wrapper = node.parent().filter(is_prefix_wrapper);
    std::iter::once(node.clone()).chain(wrapper)
}

/// Every keyword that describes this declaration, wherever it was
/// written: on the declaration itself or on the wrapper around it.
fn scope_tokens(node: &SyntaxNode) -> impl Iterator<Item = SyntaxKind> {
    with_wrapper(node)
        .flat_map(|scope| tokens(&scope).collect::<Vec<_>>())
        .collect::<Vec<_>>()
        .into_iter()
}

/// Whether one of those keywords is `kind`. Asked once per flag a
/// keyword can set, of every declaration, so it reads the tokens where
/// they are and gathers nothing.
fn scope_has(node: &SyntaxNode, kind: SyntaxKind) -> bool {
    with_wrapper(node).any(|scope| has_token(&scope, kind))
}

fn kind_keywords(node: &SyntaxNode) -> Vec<SyntaxKind> {
    tokens(node).filter(|k| k.is_def_kind_kw()).collect()
}

fn has_token(node: &SyntaxNode, kind: SyntaxKind) -> bool {
    tokens(node).any(|k| k == kind)
}

fn declared_name(node: &SyntaxNode) -> Option<String> {
    // `connector eng to tanks.main1;` names no connector.
    // `BinaryConnectorDeclaration : Connector = ( FeatureDeclaration?
    // 'from' | isSufficient ?= 'all' 'from'? )? ConnectorEndMember 'to'
    // ConnectorEndMember` writes a declaration only in front of a
    // `from`, so what follows the keyword without one is the end the
    // connector runs from. Read as a name, `Vehicle1` came to have two
    // members called `eng`, and the connector related one thing.
    if names_an_end(node) {
        return None;
    }
    // `accept s : Sig;` and `for i in xs { ... }` declare a name, and it
    // is the payload's and the loop variable's rather than the action's:
    // past the keyword that opens either, a name is not the statement's
    let name = node
        .children_with_tokens()
        .take_while(|part| !matches!(part.kind(), SyntaxKind::ACCEPT_KW | SyntaxKind::FOR_KW))
        .filter_map(|part| part.into_node())
        .find(|c| c.kind() == SyntaxKind::NAME)?
        .first_token()?;
    Some(unquote(name.text()))
}

/// Whether the name after `connector` or `binding` is an end rather than a
/// name of the element's own.
///
/// Both write their declaration only in front of the keyword that
/// introduces the first end, so `connector eng to tanks.main1;` and
/// `binding a = b;` name nothing. The n-ary form writes its ends in
/// parentheses and may be named without a `from`, and a binding may write
/// a declaration and no ends at all, so the `to` and the `=` tell those
/// apart.
fn names_an_end(node: &SyntaxNode) -> bool {
    has_token(node, SyntaxKind::CONNECTOR_KW)
        && has_token(node, SyntaxKind::TO_KW)
        && !has_token(node, SyntaxKind::FROM_KW)
        // `InterfaceUsageDeclaration = UsageDeclaration ValuePart? (
        // 'connect' InterfacePart )? | InterfacePart` -- a declaration
        // only in front of a `connect`: `interface b to c;` connects `b`
        // and `c`, and read as an interface called `b` it would have one end
        || has_token(node, SyntaxKind::INTERFACE_KW)
            && has_token(node, SyntaxKind::TO_KW)
            && !has_token(node, SyntaxKind::CONNECT_KW)
        || has_token(node, SyntaxKind::BINDING_KW)
            && !has_token(node, SyntaxKind::BIND_KW)
            && !has_token(node, SyntaxKind::OF_KW)
            // an `=` before an end that names itself is in no value
            && (has_token(node, SyntaxKind::EQ)
                || node.children().any(|it| it.kind() == SyntaxKind::VALUE))
}

fn declared_short_name(node: &SyntaxNode) -> Option<String> {
    // as with the name: past `for`, a short name is the loop variable's
    let short = node
        .children_with_tokens()
        .take_while(|part| !matches!(part.kind(), SyntaxKind::ACCEPT_KW | SyntaxKind::FOR_KW))
        .filter_map(|part| part.into_node())
        .find(|c| c.kind() == SyntaxKind::SHORT_NAME)?;
    short_name_of(&short)
}

/// The name a `<short>` clause writes.
fn short_name_of(short: &SyntaxNode) -> Option<String> {
    let text: String = short
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| {
            !matches!(
                t.kind(),
                SyntaxKind::LT | SyntaxKind::GT | SyntaxKind::WHITESPACE
            )
        })
        .map(|t| unquote(t.text()))
        .collect();
    (!text.is_empty()).then_some(text)
}

fn comment_body(node: &SyntaxNode) -> Option<String> {
    let token = node
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == SyntaxKind::COMMENT_BODY)?;
    Some(sysml_syntax::comment_text(token.text()))
}

fn string_token(node: &SyntaxNode) -> Option<String> {
    let token = node
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == SyntaxKind::STRING)?;
    Some(sysml_syntax::unquote_string(token.text()))
}

#[cfg(test)]
mod tests {
    /// A role keyword is the role of the declaration it leads, and of no
    /// other.
    ///
    /// A declaration collects loose keywords -- a reserved word written
    /// as a name is swept into it -- so the role is not whichever role
    /// keyword turns up anywhere among them. `part frame : R;` would
    /// come out as a framed concern, which the standard makes a kind of
    /// requirement constraint, so two of the specification's constraints
    /// about requirements were violated by a file that declares none.
    #[test]
    fn a_role_keyword_is_the_role_of_what_it_leads() {
        let leading = [
            ("requirement def R { subject v : V; }", Role::Subject),
            ("requirement def R { actor a : V; }", Role::Actor),
            ("requirement def R { frame concern c; }", Role::Frame),
            ("requirement def R { require constraint c; }", Role::Require),
            ("requirement def R { assume constraint c; }", Role::Assume),
            ("calc def C { return x; }", Role::Return),
            // and still the role where visibility comes before it
            (
                "requirement def R { private subject v : V; }",
                Role::Subject,
            ),
        ];
        for (text, role) in leading {
            let (model, roots) = build_model(&sysml_syntax::parse(text));
            let member = model.owned(roots[0])[0];
            assert_eq!(model.member_role(member), Some(role), "for {text}");
        }

        // the same words swept up in the middle of a declaration, where
        // they are the name somebody forgot to quote and nothing else
        for text in [
            "part def Q { part frame : R; }",
            "part def Q { part subject : R; }",
            "part def Q { item render : R; }",
        ] {
            let (model, roots) = build_model(&sysml_syntax::parse(text));
            let member = model.owned(roots[0])[0];
            assert_eq!(model.member_role(member), None, "for {text}");
        }
    }

    #[test]
    fn a_named_bound_is_kept_as_the_expression_it_denotes() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "part def V {\n\tattribute count;\n\tpart wheels : Wheel[count];\n}\n",
        ));
        let wheels = model.owned(roots[0])[1];
        let range = reference(&model, wheels, "multiplicity").unwrap();
        let bound = reference(&model, range, "bound").unwrap();
        // one bound was written, so the pair of them was not
        assert_eq!(reference(&model, range, "lowerBound"), None);
        assert_eq!(model.kind(bound), ElementKind::FeatureReferenceExpression);
        // the membership it refers through stands first, because the
        // standard takes the first one an expression owns; the text it
        // was written as follows
        assert_eq!(model.kind(model.owned(bound)[0]), ElementKind::Membership);
        let written = model
            .owned(bound)
            .iter()
            .copied()
            .find(|&it| model.kind(it) == ElementKind::TextualRepresentation)
            .expect("the text it was written as is kept");
        assert_eq!(
            model.maybe(written, "body").and_then(Value::as_str),
            Some("count")
        );
    }

    /// `[count * 2]` and `[1..count + 1]` are expressions over a name, and
    /// are built as the invocations they are -- the name inside reified as
    /// a reference -- rather than kept as text, which name resolution
    /// could not look into.
    #[test]
    fn a_bound_over_a_name_is_built_as_the_expression_it_is() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "part def V {\n\tattribute count;\n\tpart wheels[count * 2];\n\tpart spares[1..count + 1];\n}\n",
        ));
        let operator = |id: ElementId| model.maybe(id, "operator").and_then(Value::as_str);
        let wheels = model.owned(roots[0])[1];
        let range = reference(&model, wheels, "multiplicity").unwrap();
        let bound = reference(&model, range, "bound").unwrap();
        assert_eq!(model.kind(bound), ElementKind::OperatorExpression);
        assert_eq!(operator(bound), Some("*"));
        let spares = model.owned(roots[0])[2];
        let range = reference(&model, spares, "multiplicity").unwrap();
        let lower = reference(&model, range, "lowerBound").unwrap();
        let upper = reference(&model, range, "upperBound").unwrap();
        assert_eq!(model.maybe(lower, "value"), Some(&Value::Int(1)));
        assert_eq!(operator(upper), Some("+"));
        let references = model
            .descendants(upper)
            .into_iter()
            .filter(|&it| model.kind(it) == ElementKind::FeatureReferenceExpression)
            .count();
        assert_eq!(references, 1);
    }

    /// `null` and `()` are the empty sequence and `*` the infinite literal,
    /// none of them with a value to hold. Left to the text-only expression
    /// every unread value falls to, each was an expression of nothing in
    /// particular, and `check` said nothing about it.
    #[test]
    fn null_the_empty_sequence_and_infinity_are_the_literals_they_are() {
        for (written, kind) in [
            ("null", ElementKind::NullExpression),
            ("()", ElementKind::NullExpression),
            ("*", ElementKind::LiteralInfinity),
        ] {
            let (model, roots) =
                build_model(&sysml_syntax::parse(&format!("attribute x = {written};\n")));
            let membership = model.owned(roots[0])[0];
            let value = reference(&model, membership, "value").expect(written);
            assert_eq!(model.kind(value), kind, "{written}");
            assert!(model.owned(value).is_empty(), "{written}");
        }

        // a literal no reification exists for -- an integer too large
        // for the model's -- stays an expression kept as text
        let (model, roots) = build_model(&sysml_syntax::parse(
            "attribute n = 99999999999999999999;\n",
        ));
        let membership = model.owned(roots[0])[0];
        let kept = reference(&model, membership, "value").unwrap();
        assert_eq!(model.kind(kept), ElementKind::Expression);
    }

    /// `a#(1, 2)` and `a[1, 2]` hand over what is indexed and one
    /// sequence of indices -- two arguments, as the grammar has them --
    /// rather than an argument apiece; `a#(1)` hands its one index over
    /// as it is.
    #[test]
    fn an_index_of_several_is_one_sequence_of_them() {
        for (written, arguments, commas) in
            [("a#(1, 2)", 2, 1), ("a[1, 2, 3]", 2, 2), ("a#(1)", 2, 0)]
        {
            let (model, roots) =
                build_model(&sysml_syntax::parse(&format!("attribute x = {written};\n")));
            let membership = model.owned(roots[0])[0];
            let index = reference(&model, membership, "value").expect(written);
            let handed = model
                .owned(index)
                .iter()
                .filter(|&&it| model.maybe(it, "direction") == Some(&Value::EnumLit("in")))
                .count();
            assert_eq!(handed, arguments, "{written}");
            let sequences = model
                .descendants(index)
                .into_iter()
                .filter(|&it| model.maybe(it, "operator").and_then(Value::as_str) == Some(","))
                .count();
            assert_eq!(sequences, commas, "{written}");
        }
    }

    /// How many bounds a multiplicity has is what the brackets say. A
    /// bound this builder cannot read must still take up its place: drop
    /// it and `[1..18446744073709551615]` arrives as a lone `1`, which
    /// every consumer reads as exactly one -- a wrong answer with
    /// nothing to show that anything is lost.
    #[test]
    fn a_bound_it_cannot_read_still_takes_up_its_place() {
        let cases = [
            // written, lower, upper, single
            ("[1..10]", Some("1"), Some("10"), None),
            ("[4]", None, None, Some("4")),
            // too large for the model's integers, and a sign where a
            // natural belongs: neither is a number, and neither leaves
            // the other one alone in the brackets
            ("[1..18446744073709551615]", Some("1"), Some(""), None),
            ("[-1]", None, None, Some("")),
            ("[..3]", Some(""), Some("3"), None),
            ("[]", None, None, None),
        ];
        for (written, lower, upper, single) in cases {
            let (model, roots) = build_model(&sysml_syntax::parse(&format!(
                "part def V {{\n\tattribute xs : Real{written};\n}}\n"
            )));
            let xs = model.owned(roots[0])[0];
            let range = reference(&model, xs, "multiplicity").expect(written);
            let spelled = |name: &str| -> Option<String> {
                let bound = reference(&model, range, name)?;
                Some(match model.maybe(bound, "value") {
                    Some(Value::Int(int)) => int.to_string(),
                    // what it could not read is kept as written, and an
                    // empty answer here means "a bound, but not a number"
                    _ => String::new(),
                })
            };
            assert_eq!(spelled("lowerBound").as_deref(), lower, "{written}");
            assert_eq!(spelled("upperBound").as_deref(), upper, "{written}");
            assert_eq!(spelled("bound").as_deref(), single, "{written}");
        }
    }

    /// `then action { ... }` names no action, but it is one: the flow
    /// runs into it and its body is the action's, not the enclosing
    /// statement's. After `do` the same shape means the opposite --
    /// there the body belongs to the statement that performs it.
    #[test]
    fn a_nameless_action_a_flow_runs_into_is_an_action_of_its_own() {
        let owner_of = |model: &Model, roots: &[ElementId], name: &str| {
            let elem = model
                .ids()
                .find(|&id| model.name(id) == Some(name))
                .unwrap_or_else(|| panic!("`{name}` is declared: {roots:?}"));
            model
                .ids()
                .find(|&id| model.owned(id).contains(&elem))
                .expect("something owns it")
        };

        let (model, roots) = build_model(&sysml_syntax::parse(
            "attribute def E;\n\
             action def A {\n\
             \tloop {\n\
             \t\taccept e : E;\n\
             \t\tthen action {\n\t\t\taction g;\n\t\t}\n\
             \t}\n}\n",
        ));
        let holder = owner_of(&model, &roots, "g");
        assert_eq!(model.kind(holder), ElementKind::ActionUsage);
        assert_eq!(model.name(holder), None);

        let (model, roots) = build_model(&sysml_syntax::parse(
            "attribute def E;\n\
             action def A {\n\
             \taccept e : E do action {\n\t\taction g;\n\t}\n}\n",
        ));
        let holder = owner_of(&model, &roots, "g");
        assert_eq!(model.kind(holder), ElementKind::PerformActionUsage);
    }

    /// One statement, two elements: `then merge m;` writes the node the
    /// rest of the flow names *and* the succession into it, and the
    /// abstract syntax has both. Built as the node alone, the model says
    /// the flow arrives there from nowhere.
    #[test]
    fn a_statement_that_declares_a_step_still_writes_the_succession_into_it() {
        for (source, declared) in [
            (
                "action def A {\n\taction x;\n\tthen merge m;\n}\n",
                ElementKind::MergeNode,
            ),
            (
                "attribute def S;\naction def A {\n\taction x;\n\tthen accept s : S;\n}\n",
                ElementKind::AcceptActionUsage,
            ),
        ] {
            let (model, roots) = build_model(&sysml_syntax::parse(source));
            let action = roots
                .iter()
                .copied()
                .find(|&root| model.name(root) == Some("A"))
                .expect("`A` is declared");
            let inside: Vec<ElementKind> = model
                .owned(action)
                .iter()
                .map(|&it| model.kind(it))
                .collect();
            let at = inside
                .iter()
                .position(|&kind| kind == declared)
                .unwrap_or_else(|| panic!("{declared:?} is built: {inside:?}"));
            // ahead of the declaration, where what it continues from is
            // the step written above
            assert_eq!(inside[at - 1], ElementKind::SuccessionAsUsage, "{inside:?}");
        }

        // but a statement that is only the succession stays the one
        // element it has always been
        let (model, roots) = build_model(&sysml_syntax::parse(
            "action def A {\n\taction x;\n\tthen y;\n\taction y;\n}\n",
        ));
        let action = roots
            .iter()
            .copied()
            .find(|&root| model.name(root) == Some("A"))
            .expect("`A` is declared");
        let inside: Vec<ElementKind> = model
            .owned(action)
            .iter()
            .map(|&it| model.kind(it))
            .collect();
        assert_eq!(
            inside
                .iter()
                .filter(|&&kind| kind == ElementKind::SuccessionAsUsage)
                .count(),
            1,
            "{inside:?}"
        );
    }

    /// `then send new S() via p;` declares the action as much as `then
    /// merge continue;` declares the node. Read as the succession its
    /// leading keyword would otherwise make, the action the source wrote
    /// `port def P` defines two things. The standard has a
    /// `PortDefinition` own exactly one `ConjugatedPortDefinition`,
    /// named after it and related to it by a `PortConjugation` -- and
    /// the notation writes `port p : ~P` to type a port by that one,
    /// so it has to be an element of its own with that name.
    #[test]
    fn a_port_definition_defines_its_conjugate_as_well() {
        let (model, roots) = build_model(&sysml_syntax::parse("part def V {\n\tport def P;\n}\n"));
        let port = model.owned(roots[0])[0];
        assert_eq!(model.kind(port), ElementKind::PortDefinition);
        let owned = model.owned(port);
        assert_eq!(owned.len(), 1, "the conjugate and nothing else");
        let conjugate = owned[0];
        assert_eq!(model.kind(conjugate), ElementKind::ConjugatedPortDefinition);
        assert_eq!(model.name(conjugate), Some("~P"));
        // and the conjugation that says what it is the conjugate of
        let conjugation = model.owned(conjugate)[0];
        assert_eq!(model.kind(conjugation), ElementKind::PortConjugation);
        assert_eq!(
            model.get(conjugation, "conjugatedType"),
            Some(&Value::Ref(conjugate))
        );
        assert_eq!(
            model.get(conjugation, "originalType"),
            Some(&Value::Ref(port))
        );
        // the conjugate has no conjugate of its own, which is what
        // `validatePortDefinitionConjugatedPortDefinition` asks
        assert!(model
            .owned(conjugate)
            .iter()
            .all(|&it| model.kind(it) != ElementKind::ConjugatedPortDefinition));
    }

    /// What a structured control node writes in braces is one parameter handed
    /// to it, not members of the node itself:
    /// `validateForLoopActionUsageParameters` counts a loop's sequence and its
    /// body as two, however many statements the body holds.
    ///
    /// A bare `loop` asks nothing and is handed an empty parameter all the
    /// same -- `'loop' EmptyParameterMember`.
    #[test]
    fn a_control_node_is_handed_one_body_however_much_it_holds() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "action def A {\n\
             \tattribute i;\n\
             \tif i > 0 { action b; action c; } else { action d; }\n\
             \tloop { action e; }\n\
             }\n",
        ));
        let shape = |of: ElementId| -> Vec<(ElementKind, usize)> {
            model
                .owned(of)
                .iter()
                .map(|&it| (model.kind(it), model.owned(it).len()))
                .collect()
        };
        let members = model.owned(roots[0]);
        // the two branches are one parameter each, whatever they hold; the
        // condition is the expression written -- its two operands, what
        // it comes to and its text -- and nothing stands around it
        let branch = ElementKind::ActionUsage;
        assert_eq!(
            shape(members[1]),
            [
                (ElementKind::OperatorExpression, 4),
                (branch, 2),
                (branch, 1),
            ]
        );
        // and a bare loop is handed an empty parameter beside its body
        assert_eq!(
            shape(members[2]),
            [(ElementKind::ReferenceUsage, 0), (branch, 1)]
        );
    }

    /// A loop written after a `then`, and one given a name, are still the loop
    /// they declare.
    ///
    /// `then while c { ... }` writes the flow it continues *and* the loop;
    /// read in keyword order the leading `then` answered first and the loop
    /// was nowhere in the model. `action aLoop while c { ... }` introduces a
    /// name rather than a plain action, and what the loop asks begins after
    /// the keyword that says which loop it is.
    #[test]
    fn a_loop_after_a_then_or_under_a_name_is_still_a_loop() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "action def A {\n\
             \tattribute i;\n\
             \tthen while i > 0 { action d; }\n\
             \tthen action aLoop while i > 0 { action e; }\n\
             \tthen for t in 1..3 { action f; }\n\
             \taction aFor for u in 1..3 { action g; }\n\
             \tthen if i > 0 { action h; }\n\
             }\n",
        ));
        let loops: Vec<(ElementKind, Vec<ElementKind>)> = model
            .owned(roots[0])
            .iter()
            .filter(|&&it| {
                matches!(
                    model.kind(it),
                    ElementKind::WhileLoopActionUsage | ElementKind::ForLoopActionUsage
                )
            })
            .map(|&it| {
                (
                    model.kind(it),
                    model.owned(it).iter().map(|&c| model.kind(c)).collect(),
                )
            })
            .collect();
        // each asks something and is handed a body: a `while` its
        // condition, a `for` the variable it binds and what it runs over
        let while_loop = ElementKind::WhileLoopActionUsage;
        let for_loop = ElementKind::ForLoopActionUsage;
        assert_eq!(
            loops,
            [
                (
                    while_loop,
                    vec![ElementKind::OperatorExpression, ElementKind::ActionUsage]
                ),
                (
                    while_loop,
                    vec![ElementKind::OperatorExpression, ElementKind::ActionUsage]
                ),
                (
                    for_loop,
                    vec![
                        ElementKind::ReferenceUsage,
                        ElementKind::ReferenceUsage,
                        ElementKind::ActionUsage
                    ]
                ),
                (
                    for_loop,
                    vec![
                        ElementKind::ReferenceUsage,
                        ElementKind::ReferenceUsage,
                        ElementKind::ActionUsage
                    ]
                ),
            ]
        );
        // and a branch after a `then` is the branch it declares, asking
        // its condition and handed its body
        assert_eq!(
            model
                .owned(roots[0])
                .iter()
                .filter(|&&it| model.kind(it) == ElementKind::IfActionUsage)
                .map(|&it| model.owned(it).iter().map(|&c| model.kind(c)).collect())
                .collect::<Vec<Vec<ElementKind>>>(),
            [vec![
                ElementKind::OperatorExpression,
                ElementKind::ActionUsage
            ]]
        );
    }

    /// What a behaviour is handed, which the notation writes nowhere.
    ///
    /// `PayloadParameter : ReferenceUsage`, so what an accept node waits for
    /// is its first parameter and not an action of its own. A transition keeps
    /// two parameters: the occurrence it transitions from, and what the
    /// trigger accepted -- which subsets the trigger's payload, and is how
    /// `bind payload = aState.aTransition.apayload;` names it in the library.
    ///
    /// `validateAcceptActionUsageParameters`, `validateSendActionParameters`
    /// and `validateTransitionUsageParameters` count all of these, and none
    /// was there.
    #[test]
    fn a_behaviour_keeps_the_parameters_it_is_handed() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "state def S {\n\
             \tstate off;\n\
             \taccept go : Go via q do send m via p then off;\n\
             }\n",
        ));
        let transition = model
            .owned(roots[0])
            .iter()
            .copied()
            .find(|&it| model.kind(it) == ElementKind::TransitionUsage)
            .expect("the accept before the then is a transition");
        let directed = |of: ElementId| -> Vec<(ElementKind, Option<&str>)> {
            model
                .owned(of)
                .iter()
                .copied()
                .filter(|&it| model.maybe(it, "direction").is_some())
                .map(|it| (model.kind(it), model.name(it)))
                .collect()
        };
        // the occurrence it transitions from, and what the trigger took
        assert_eq!(
            directed(transition),
            [
                (ElementKind::ReferenceUsage, None),
                (ElementKind::ReferenceUsage, None),
            ]
        );
        let trigger = reference_list(&model, transition, "triggerAction")[0];
        // the payload it waits for, and the port it waits on
        assert_eq!(
            directed(trigger),
            [
                (ElementKind::ReferenceUsage, Some("go")),
                (ElementKind::ReferenceUsage, None),
            ]
        );
        // what the transition accepted subsets what the trigger did
        let accepted = model
            .owned(transition)
            .iter()
            .copied()
            .filter(|&it| model.maybe(it, "direction").is_some())
            .nth(1)
            .expect("the second parameter");
        let subsets = model.owned(accepted)[0];
        assert_eq!(model.kind(subsets), ElementKind::Subsetting);
        assert_eq!(
            model
                .get(subsets, "subsettedFeature")
                .and_then(Value::as_id)
                .and_then(|it| model.name(it)),
            Some("go")
        );
        // and the effect is a send action, which is handed three
        let effect = reference_list(&model, transition, "effectAction")[0];
        assert_eq!(directed(effect).len(), 3);
    }

    /// `then event x;` declares the occurrence the flow runs into.
    ///
    /// A sequence writes `event producer.publish_request[1]; then event
    /// server.publish_request[1];`, and the keyword after the `then` is
    /// as much a declaration as the `send` of a `then send ...`. Read as
    /// the succession alone, the step the source wrote was in the model
    /// nowhere and the succession ran into nothing -- many in the corpus
    /// would relate fewer than the two things a concrete connector
    /// relates.
    #[test]
    fn a_then_before_a_declaring_keyword_still_declares() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "part def P {\n\
             \tpart producer;\n\
             \tflow f {\n\
             \t\tevent producer.a[1];\n\
             \t\tthen event producer.b[1];\n\
             \t}\n\
             }\n",
        ));
        let flow = model.owned(roots[0])[1];
        assert_eq!(
            model
                .owned(flow)
                .iter()
                .map(|&it| model.kind(it))
                .collect::<Vec<_>>(),
            [
                ElementKind::EventOccurrenceUsage,
                // the succession the `then` writes stands ahead of what
                // it declares, where the step above it is
                ElementKind::SuccessionAsUsage,
                ElementKind::EventOccurrenceUsage,
            ]
        );
    }

    /// A guard before a `then`, and a lone `else`, are transitions.
    ///
    /// `if x > 1 then A2;` after a decision node is a
    /// `GuardedTargetSuccession`, and the `else A3;` under it a
    /// `DefaultTargetSuccession`. Read as the `if` node of a structured body,
    /// the first declared an action with a branch it never had and the second
    /// declared nothing at all. What tells them apart is the `then` -- `if c {
    /// ... } else { ... }` writes its branches in braces and no `then`.
    #[test]
    fn a_guard_before_a_then_and_a_lone_else_are_transitions() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "action def A {\n\
             \tattribute x;\n\
             \tdecide;\n\
             \tif x > 1 then A2;\n\
             \telse A3;\n\
             \tif x > 1 { action A4; }\n\
             \taction A2; action A3;\n\
             }\n",
        ));
        let kinds: Vec<ElementKind> = model
            .owned(roots[0])
            .iter()
            .map(|&it| model.kind(it))
            .collect();
        assert_eq!(
            kinds,
            [
                ElementKind::AttributeUsage,
                ElementKind::DecisionNode,
                ElementKind::TransitionUsage,
                ElementKind::TransitionUsage,
                ElementKind::IfActionUsage,
                ElementKind::ActionUsage,
                ElementKind::ActionUsage,
            ]
        );
    }

    /// A loop names the body it repeats, and the `until` after it is its own.
    ///
    /// `loop action charging { ... } until c;` is one node: the body gets a
    /// name, which `charging.monitor` reads through, and the `until` closes
    /// it. Read as written -- a loop, an action beside it and a second loop --
    /// the node asked for the text of its own body and the flow repeated twice
    /// over.
    #[test]
    fn a_loop_names_the_body_it_repeats_and_the_until_after_it_is_its_own() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "action def A {\n\
             \tattribute c;\n\
             \tloop action charging { action m; } until c >= 100;\n\
             \tthen action aLoop while c > 0 { action d; } until c;\n\
             }\n",
        ));
        let asked = |of: ElementId| -> Option<String> {
            let condition = model
                .owned(of)
                .iter()
                .find(|&&it| model.kind(it).is_a(ElementKind::Expression))?;
            crate::expression_text(&model, *condition)
        };
        let loops: Vec<ElementId> = model
            .owned(roots[0])
            .iter()
            .copied()
            .filter(|&it| model.kind(it) == ElementKind::WhileLoopActionUsage)
            .collect();
        assert_eq!(loops.len(), 2, "one loop each, not one per statement");

        // `loop` asks nothing and is handed an empty parameter; the
        // body it repeats keeps the name the source gave it; and what
        // the `until` asks is the loop's third
        assert_eq!(
            model
                .owned(loops[0])
                .iter()
                .map(|&it| (model.kind(it), model.name(it)))
                .collect::<Vec<_>>(),
            [
                (ElementKind::ReferenceUsage, None),
                (ElementKind::ActionUsage, Some("charging")),
                (ElementKind::OperatorExpression, None),
            ]
        );
        assert_eq!(asked(loops[0]).as_deref(), Some("c >= 100"));

        // and a loop written under a name asks what follows the keyword
        // that says which loop it is, not the name before it
        assert_eq!(asked(loops[1]).as_deref(), Some("c > 0"));
        assert_eq!(
            model
                .owned(loops[1])
                .iter()
                .map(|&it| model.kind(it))
                .collect::<Vec<_>>(),
            [
                ElementKind::OperatorExpression,
                ElementKind::ActionUsage,
                ElementKind::FeatureReferenceExpression,
            ]
        );
    }

    /// The two notations default composition the other way about.
    /// KerML writes `composite feature ...` where it means one and the
    /// metamodel declares `isComposite = false` for everything else;
    /// SysML's `part wheel;` is what its owner is made of unless it
    /// says `ref`. Reading the SysML default into KerML made every
    /// feature of the standard library composite, including
    /// `Base::Anything::self`.
    #[test]
    fn kerml_composes_only_where_it_says_so_and_sysml_unless_it_says_otherwise() {
        let kerml = sysml_syntax::parse_dialect(
            "class V {\n\
             \tcomposite tanks : Tank;\n\
             \tfeature plain : Tank;\n\
             }\n\
             class Tank;\n",
            sysml_syntax::Dialect::KerML,
        );
        let (model, _) = build_model(&kerml);
        let composed = |name: &str| {
            let id = model
                .ids()
                .find(|&id| model.name(id) == Some(name))
                .unwrap_or_else(|| panic!("`{name}` is declared"));
            model.get(id, "isComposite").cloned()
        };
        assert_eq!(composed("tanks"), Some(Value::Bool(true)));
        assert_eq!(composed("plain"), Some(Value::Bool(false)));

        let (model, _) = build_model(&sysml_syntax::parse(
            "part def V {\n\tpart wheel;\n\tref part borrowed;\n}\n",
        ));
        let composed = |name: &str| {
            let id = model
                .ids()
                .find(|&id| model.name(id) == Some(name))
                .unwrap_or_else(|| panic!("`{name}` is declared"));
            model.get(id, "isComposite").cloned()
        };
        assert_eq!(composed("wheel"), Some(Value::Bool(true)));
        assert_eq!(composed("borrowed"), Some(Value::Bool(false)));

        // `validateAttributeDefinitionFeatures` -- "the features of an
        // attribute are all referential". A data value has no parts, so
        // nothing declared inside one is something it is made of,
        // whatever kind that thing is.
        let (model, _) = build_model(&sysml_syntax::parse(
            "attribute def A {\n\tpart inside;\n}\npart def P {\n\tpart inside;\n}\n",
        ));
        let composed: Vec<Option<Value>> = model
            .ids()
            .filter(|&id| model.name(id) == Some("inside"))
            .map(|id| model.get(id, "isComposite").cloned())
            .collect();
        assert_eq!(
            composed,
            [Some(Value::Bool(false)), Some(Value::Bool(true))]
        );
    }

    /// is in the model nowhere at all.
    #[test]
    fn an_action_written_after_then_is_the_action_it_declares() {
        for (source, expected) in [
            (
                "attribute def S;\npart def P { port p; }\n\
                 action def A {\n\taction x;\n\tthen send new S() via P::p;\n}\n",
                ElementKind::SendActionUsage,
            ),
            (
                "attribute def S;\naction def A {\n\taction x;\n\tthen accept s : S;\n}\n",
                ElementKind::AcceptActionUsage,
            ),
            (
                "action def A {\n\tattribute v;\n\taction x;\n\tthen assign v := 1;\n}\n",
                ElementKind::AssignmentActionUsage,
            ),
            (
                "action def A {\n\taction x;\n\tthen terminate y;\n}\n",
                ElementKind::TerminateActionUsage,
            ),
        ] {
            let (model, roots) = build_model(&sysml_syntax::parse(source));
            let action = roots
                .iter()
                .flat_map(|&root| model.owned(root).to_vec())
                .find(|&member| model.name(member) == Some("A"))
                .or_else(|| roots.iter().copied().find(|&r| model.name(r) == Some("A")))
                .expect("`A` is declared");
            let inside: Vec<ElementKind> = model
                .owned(action)
                .iter()
                .map(|&it| model.kind(it))
                .collect();
            assert!(inside.contains(&expected), "{inside:?} for {source:?}");
        }

        // but a transition writes one as the effect it carries across,
        // and the transition is what that statement declares
        let (model, _) = build_model(&sysml_syntax::parse(
            "part def B { port p; }\nstate def S {\n\tstate a;\n\tstate b;\n\
             \tpart sink : B;\n\ttransition t1 first a do send 1 to sink.p then b;\n}\n",
        ));
        let state = model
            .ids()
            .find(|&id| model.name(id) == Some("S"))
            .expect("`S` is declared");
        let inside: Vec<ElementKind> = model
            .owned(state)
            .iter()
            .map(|&it| model.kind(it))
            .collect();
        assert!(inside.contains(&ElementKind::TransitionUsage), "{inside:?}");
        assert!(
            !inside.contains(&ElementKind::SendActionUsage),
            "the effect is the transition's, not a member beside it: {inside:?}"
        );
    }

    /// `("a", "b", "c")` is a sequence, not a parenthesised `"a"`: every
    /// element is kept, as `BaseFunctions::','` invoked on the first and the
    /// rest (`SequenceExpressionList` nests to the right).
    #[test]
    fn a_parenthesised_sequence_keeps_every_element() {
        let (model, _) = build_model(&sysml_syntax::parse(
            "attribute need = (\"a\", \"b\", \"c\");\n",
        ));
        let strings: Vec<&str> = model
            .ids()
            .filter(|&id| model.kind(id) == ElementKind::LiteralString)
            .filter_map(|id| model.maybe(id, "value").and_then(Value::as_str))
            .collect();
        assert_eq!(strings, ["a", "b", "c"]);
        let commas = model
            .ids()
            .filter(|&id| model.kind(id) == ElementKind::OperatorExpression)
            .filter(|&id| model.maybe(id, "operator").and_then(Value::as_str) == Some(","))
            .count();
        assert_eq!(commas, 2);
    }

    #[test]
    fn a_trailing_expression_becomes_the_result_member() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "calc def Momentum {\n\tin mass : Real;\n\tin speed : Real;\n\tmass * speed\n}\n",
        ));
        // `ResultExpressionMember : ResultExpressionMembership = MemberPrefix
        // ownedRelatedElement += OwnedExpression` -- the member is the
        // expression written, with no expression standing around it
        let result = *model.owned(roots[0]).last().unwrap();
        assert_eq!(model.kind(result), ElementKind::OperatorExpression);
        assert_eq!(model.member_role(result), Some(Role::Result));
        assert!(model
            .owned(result)
            .iter()
            .all(|&it| model.member_role(it) != Some(Role::Result)));
        assert_eq!(
            crate::result_expression_text(&model, roots[0]).as_deref(),
            Some("mass * speed")
        );
        // a literal is one too, and has its text
        let (literal, literals) = build_model(&sysml_syntax::parse("calc def One { 1 }\n"));
        let one = *literal.owned(literals[0]).last().unwrap();
        assert_eq!(literal.kind(one), ElementKind::LiteralInteger);
        assert_eq!(literal.member_role(one), Some(Role::Result));
        assert_eq!(
            crate::result_expression_text(&literal, literals[0]).as_deref(),
            Some("1")
        );

        // structured control (`if c { ... }`) is a statement, not a result
        let (model, roots) = build_model(&sysml_syntax::parse(
            "action def Act {\n\tif ready { action a; }\n}\n",
        ));
        assert!(model
            .owned(roots[0])
            .iter()
            .all(|&child| model.kind(child) != ElementKind::Expression));
    }

    #[test]
    fn the_keywords_the_notation_writes_are_kept() {
        // Every one of these is a fact the source stated, and the
        // standard keeps each on a property of its own. Dropping one
        // does not leave the model silent about it -- the interchange
        // writes the default, so a `variation part def` goes out as one
        // that is not a variation.
        let (model, _) = build_model(&sysml_syntax::parse(
            "package P {\n\
             \tvariation part def Choice;\n\
             \tindividual part def Serial1;\n\
             \tabstract part def Shape;\n\
             \tpart def Car { derived attribute d; constant attribute k = 1; }\n\
             \trequirement def R;\n\
             \tpart def Rig { part c : Car; not satisfy R by c; }\n\
             }\n",
        ));
        let flag = |name: &str, property: &str| {
            let id = model
                .ids()
                .find(|&id| model.name(id) == Some(name))
                .unwrap_or_else(|| panic!("`{name}` is declared"));
            model.get(id, property).cloned()
        };
        // `validateAttributeUsageIsReference: isReference` -- "An
        // AttributeUsage is always referential" -- and `isReference =
        // not isComposite`, so an attribute is not something its owner
        // is made of however it is written
        assert_eq!(flag("d", "isComposite"), Some(Value::Bool(false)));
        assert_eq!(flag("k", "isComposite"), Some(Value::Bool(false)));
        // Every flag the builder reads off the source says what the
        // specification declares it to be where the source is silent,
        // and every one of them carries such a default: that is what
        // lets a reader tell a model that said nothing from a model
        // this does not build.
        for flag in BUILT_FLAGS {
            let carried = ElementKind::PartUsage
                .feature(flag)
                .or_else(|| ElementKind::PartDefinition.feature(flag))
                .or_else(|| ElementKind::Feature.feature(flag));
            assert!(
                carried.is_none_or(|meta| meta.default.is_some()),
                "`{flag}` has no default for the model to fall back on"
            );
        }
        // and the flags the specification states outright rather than
        // leaving to a keyword: a variation is abstract
        // (`validateDefinitionVariationIsAbstract`) and a constant
        // feature is a variable one (`validateFeatureConstantIsVariable`)
        assert_eq!(flag("Choice", "isAbstract"), Some(Value::Bool(true)));
        assert_eq!(flag("k", "isVariable"), Some(Value::Bool(true)));
        // `validateEnumerationDefinitionIsVariation` -- an enumeration
        // definition is a variation, written `enum def` and no more
        let (enums, _) = build_model(&sysml_syntax::parse("enum def Colour { red; }\n"));
        let colour = enums
            .ids()
            .find(|&id| enums.name(id) == Some("Colour"))
            .expect("`Colour` is declared");
        assert_eq!(
            enums.get(colour, "isVariation"),
            Some(&Value::Bool(true)),
            "an enumeration is a variation"
        );
        assert_eq!(enums.get(colour, "isAbstract"), Some(&Value::Bool(true)));

        for (name, property) in [
            ("Choice", "isVariation"),
            ("Serial1", "isIndividual"),
            ("Shape", "isAbstract"),
            ("d", "isDerived"),
            ("k", "isConstant"),
        ] {
            assert_eq!(
                flag(name, property),
                Some(Value::Bool(true)),
                "`{name}` lost `{property}`"
            );
        }
        // `not satisfy` asserts the opposite of what it names
        let negated = model
            .ids()
            .find(|&id| model.kind(id) == ElementKind::SatisfyRequirementUsage)
            .expect("the assertion is built");
        assert_eq!(model.get(negated, "isNegated"), Some(&Value::Bool(true)));
    }

    /// `2 + b` invokes `DataFunctions::'+'` and hands it two arguments,
    /// each through a parameter of its own carrying the operand as its
    /// value -- and the text it was written as is kept beside all of it,
    /// for whoever reads the model rather than evaluates it.
    #[test]
    fn a_value_that_is_not_a_literal_is_the_invocation_it_is_written_as() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "part def V {\n\tattribute a = 2 + b;\n\tattribute c = false;\n}\n",
        ));
        let a = model.owned(roots[0])[0];
        let membership = model.owned(a)[0];
        assert_eq!(model.kind(membership), ElementKind::FeatureValue);
        let expression = reference(&model, membership, "value").unwrap();
        assert_eq!(model.kind(expression), ElementKind::OperatorExpression);
        assert_eq!(
            model.get(expression, "operator").and_then(Value::as_str),
            Some("+")
        );
        // an operator names no membership for the function it invokes:
        // `OperatorExpression::instantiatedType()` resolves the symbol
        // against the function library instead
        let inside: Vec<ElementKind> = model
            .owned(expression)
            .iter()
            .map(|&it| model.kind(it))
            .collect();
        assert_eq!(
            inside,
            vec![
                ElementKind::Feature,
                ElementKind::Feature,
                ElementKind::Feature,
                ElementKind::TextualRepresentation,
            ],
            "two arguments, the result, and the text"
        );
        // each argument holds its operand as the value of a parameter
        let operand = |at: usize| {
            let argument = model.owned(expression)[at];
            let value = model.owned(argument)[0];
            assert_eq!(model.kind(value), ElementKind::FeatureValue);
            model.kind(reference(&model, value, "value").expect("the operand is held"))
        };
        assert_eq!(operand(0), ElementKind::LiteralInteger);
        assert_eq!(operand(1), ElementKind::FeatureReferenceExpression);
        let written = model
            .owned(expression)
            .iter()
            .copied()
            .find(|&it| model.kind(it) == ElementKind::TextualRepresentation)
            .expect("the text is kept");
        assert_eq!(
            model.maybe(written, "body").and_then(Value::as_str),
            Some("2 + b")
        );

        // `false` is the boolean literal, not text
        let c = model.owned(roots[0])[1];
        let literal = reference(&model, model.owned(c)[0], "value").unwrap();
        assert_eq!(model.kind(literal), ElementKind::LiteralBoolean);
        assert_eq!(model.maybe(literal, "value"), Some(&Value::Bool(false)));
    }

    /// "DECIMAL_VALUE does not include a sign, because negating a literal
    /// is an operator" -- `-2` is the operator over `2`, and
    /// [`crate::literal_of`] is how a reader has the number.
    #[test]
    fn a_negative_number_is_a_minus_over_a_literal() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "part def M {\n\tattribute shift = -2;\n\tattribute drop = -1.5;\n\tattribute odd = -true;\n}\n",
        ));
        let value_of = |at: usize| {
            let attribute = model.owned(roots[0])[at];
            reference(&model, model.owned(attribute)[0], "value").unwrap()
        };
        for at in 0..3 {
            assert_eq!(model.kind(value_of(at)), ElementKind::OperatorExpression);
            assert_eq!(
                model.maybe(value_of(at), "operator"),
                Some(&Value::String("-".to_string()))
            );
        }
        assert_eq!(
            crate::literal_of(&model, value_of(0)),
            Some(crate::Literal::Int(-2))
        );
        assert_eq!(
            crate::literal_of(&model, value_of(1)),
            Some(crate::Literal::Real(-1.5))
        );
        // a minus on something that is not a number comes to no literal
        assert_eq!(crate::literal_of(&model, value_of(2)), None);
        let attribute = model.owned(roots[0])[0];
        assert_eq!(
            crate::declared_value(&model, attribute),
            Some(crate::Declared::Literal(crate::Literal::Int(-2)))
        );
    }

    /// The element a property points at, when it points at one.
    fn reference(model: &Model, of: ElementId, property: &str) -> Option<ElementId> {
        match model.get(of, property) {
            Some(Value::Ref(target)) => Some(*target),
            _ => None,
        }
    }

    /// `ref b;`, `subject s;` and a bare `c;` all name no kind of their
    /// own; `ref part a;` does, so it keeps it.
    #[test]
    fn a_usage_without_a_kind_keyword_is_a_reference() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "requirement def R {\n\tref part a;\n\tref b;\n\tsubject s;\n\tc;\n}\n",
        ));
        let kinds: Vec<ElementKind> = model
            .owned(roots[0])
            .iter()
            .map(|&id| model.kind(id))
            .collect();
        assert_eq!(
            kinds,
            [
                ElementKind::PartUsage,
                ElementKind::ReferenceUsage,
                ElementKind::ReferenceUsage,
                ElementKind::ReferenceUsage,
            ]
        );
    }

    #[test]
    fn an_accept_usage_declares_the_payload_it_waits_for() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "action def A {\n\taction trigger1 accept cmd : Cmd;\n}\n",
        ));
        let trigger = model.owned(roots[0])[0];
        assert_eq!(model.kind(trigger), ElementKind::AcceptActionUsage);
        assert_eq!(model.name(trigger), Some("trigger1"));
        // `trigger1.cmd` has to find something
        let payload = model.owned(trigger)[0];
        assert_eq!(model.name(payload), Some("cmd"));
    }

    /// `GuardExpressionMember : TransitionFeatureMembership = 'if' { kind =
    /// 'guard' } ownedRelatedElement += OwnedExpression` -- the guard is the
    /// expression written, and the transition owns it with nothing in
    /// between.
    #[test]
    fn a_transition_guard_is_the_expression_written() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "state def S {\n\
             \tstate a;\n\
             \tstate b;\n\
             \ttransition first a if 1 == 1 then b;\n\
             }\n",
        ));
        let transition = model
            .owned(roots[0])
            .iter()
            .copied()
            .find(|&id| model.kind(id) == ElementKind::TransitionUsage)
            .unwrap();
        let guard = reference_list(&model, transition, "guardExpression")[0];
        assert_eq!(model.kind(guard), ElementKind::OperatorExpression);
        assert_eq!(model.owner(guard), Some(transition));
        assert_eq!(
            crate::membership_kind(&model, guard),
            ElementKind::TransitionFeatureMembership
        );
        assert_eq!(
            model.maybe(guard, "operator"),
            Some(&Value::String("==".to_string()))
        );
        assert_eq!(
            crate::expression_text(&model, guard).as_deref(),
            Some("1 == 1")
        );
        // and no result of an expression that is not there
        assert!(model
            .owned(guard)
            .iter()
            .all(|&it| model.member_role(it) != Some(Role::Result)));
    }

    /// `in event occurrence x;` parses as an anonymous wrapper around the
    /// usage carrying the name, unlike `event occurrence x;`. The name has
    /// to end up where it was written either way, and the wrapper must
    /// leave nothing of its own beside it.
    #[test]
    fn a_direction_wrapper_does_not_swallow_the_name_it_wraps() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "part def M {\n\tevent occurrence eo;\n\tin event occurrence ieo;\n}\n",
        ));
        let members: Vec<(Option<&str>, ElementKind)> = model
            .owned(roots[0])
            .iter()
            .map(|&id| (model.name(id), model.kind(id)))
            .collect();
        // the wrapper's `event` says what `ieo` is, and its `in` which way
        // the occurrence is passed -- neither leaves an element behind
        assert_eq!(
            members,
            [
                (Some("eo"), ElementKind::EventOccurrenceUsage),
                (Some("ieo"), ElementKind::EventOccurrenceUsage),
            ]
        );
        let ieo = model.owned(roots[0])[1];
        assert_eq!(
            model.maybe(ieo, "direction"),
            Some(&Value::EnumLit("in")),
            "the wrapper's direction belongs to what it wraps"
        );
    }

    /// `variant part optA;` wraps the declaration the same way, and a
    /// phantom beside it would double every variant a variation offers.
    #[test]
    fn a_variant_wrapper_leaves_one_element_per_variant() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "variation part def Choice {\n\tvariant part optA;\n\tvariant part optB;\n}\n",
        ));
        let members: Vec<(Option<&str>, ElementKind, Option<Role>)> = model
            .owned(roots[0])
            .iter()
            .map(|&id| (model.name(id), model.kind(id), model.member_role(id)))
            .collect();
        assert_eq!(
            members,
            [
                (Some("optA"), ElementKind::PartUsage, Some(Role::Variant)),
                (Some("optB"), ElementKind::PartUsage, Some(Role::Variant)),
            ]
        );
    }

    /// `EnumeratedValue : EnumerationUsage = 'enum'? Usage` -- a literal
    /// that leaves the keyword out is still one of the enumeration's
    /// values, and a reference usage is not one.
    #[test]
    fn an_enumeration_literal_is_a_variant_with_or_without_the_keyword() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "enum def Color {\n\tred;\n\tenum green;\n}\n",
        ));
        let values: Vec<(Option<&str>, ElementKind, Option<Role>)> = model
            .owned(roots[0])
            .iter()
            .map(|&id| (model.name(id), model.kind(id), model.member_role(id)))
            .collect();
        assert_eq!(
            values,
            [
                (
                    Some("red"),
                    ElementKind::EnumerationUsage,
                    Some(Role::Variant)
                ),
                (
                    Some("green"),
                    ElementKind::EnumerationUsage,
                    Some(Role::Variant)
                ),
            ]
        );
        // outside an enumeration body a bare name still names no kind
        let (model, roots) = build_model(&sysml_syntax::parse("part def P {\n\tred;\n}\n"));
        assert_eq!(
            model.kind(model.owned(roots[0])[0]),
            ElementKind::ReferenceUsage
        );
    }

    /// `individual part x : X;` is a part that is one individual, and
    /// `assert not satisfy R by p;` a satisfaction that is asserted: in
    /// both the first keyword written says how, not what.
    #[test]
    fn a_prefix_keyword_does_not_outrank_the_kind_that_follows_it() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "part def X;\n\
             requirement def R;\n\
             part def Rig {\n\
             \tindividual part x : X;\n\
             \tsnapshot s;\n\
             \tpart p : X;\n\
             \tassert not satisfy R by p;\n\
             }\n",
        ));
        let kinds: Vec<ElementKind> = model
            .owned(roots[2])
            .iter()
            .map(|&id| model.kind(id))
            .collect();
        assert_eq!(
            kinds,
            [
                ElementKind::PartUsage,
                ElementKind::OccurrenceUsage,
                ElementKind::PartUsage,
                ElementKind::SatisfyRequirementUsage,
            ]
        );
        let individual = model.owned(roots[2])[0];
        assert_eq!(
            model.get(individual, "isIndividual"),
            Some(&Value::Bool(true))
        );
        let snapshot = model.owned(roots[2])[1];
        assert_eq!(
            model.get(snapshot, "portionKind"),
            Some(&Value::EnumLit("snapshot"))
        );
        let asserted = model.owned(roots[2])[3];
        assert_eq!(model.get(asserted, "isNegated"), Some(&Value::Bool(true)));
    }

    /// `TargetTransitionUsage` puts the trigger before the `then`, so a
    /// statement read as the succession its `then` spells leaves the
    /// trigger with nothing standing for it.
    #[test]
    fn an_accept_before_then_is_a_transition_and_keeps_its_trigger() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "state def S {\n\
             \tstate off;\n\
             \tstate on;\n\
             \taccept go : Go if ready do send m via p then on;\n\
             }\n",
        ));
        let transition = model.owned(roots[0])[2];
        assert_eq!(model.kind(transition), ElementKind::TransitionUsage);
        // `TriggerAction : AcceptActionUsage = AcceptParameterPart` --
        // the trigger is an accept action written with no name, and what
        // it waits for is its first parameter
        let trigger = reference_list(&model, transition, "triggerAction")[0];
        assert_eq!(model.kind(trigger), ElementKind::AcceptActionUsage);
        assert_eq!(model.name(trigger), None);
        assert_eq!(
            crate::payload_parameter(&model, trigger).and_then(|it| model.name(it)),
            Some("go")
        );
        let guard = reference_list(&model, transition, "guardExpression")[0];
        assert_eq!(model.kind(guard), ElementKind::FeatureReferenceExpression);
        assert_eq!(
            crate::expression_text(&model, guard).as_deref(),
            Some("ready")
        );
        let effect = reference_list(&model, transition, "effectAction")[0];
        assert_eq!(model.kind(effect), ElementKind::SendActionUsage);
        // and `accept Go` with no name of its own waits for a `Go`: the
        // name is the payload's type, `OwnedFeatureTyping`, and the
        // payload is there all the same with no name
        let (model, roots) = build_model(&sysml_syntax::parse(
            "state def S {\n\
             \tstate on;\n\
             \taccept Go then on;\n\
             }\n",
        ));
        let transition = model
            .owned(roots[0])
            .iter()
            .copied()
            .find(|&it| model.kind(it) == ElementKind::TransitionUsage)
            .expect("the accept before the then is a transition");
        let trigger = reference_list(&model, transition, "triggerAction")[0];
        let payload = crate::payload_parameter(&model, trigger).expect("a payload all the same");
        assert_eq!(model.name(payload), None);
    }

    /// `then snapshot part b;` is a part that is a snapshot, with a
    /// succession into it: `PartUsage = OccurrenceUsagePrefix 'part'
    /// Usage`. The portion and the part were two elements, the first with
    /// no name and the second with no portion.
    #[test]
    fn a_portion_after_then_is_one_usage() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "part p { part a; then snapshot part b; then timeslice c; }",
        ));
        let made: Vec<_> = model.owned(roots[0]).to_vec();
        let kinds: Vec<ElementKind> = made.iter().map(|&it| model.kind(it)).collect();
        assert_eq!(
            kinds,
            [
                ElementKind::PartUsage,
                ElementKind::SuccessionAsUsage,
                ElementKind::PartUsage,
                ElementKind::SuccessionAsUsage,
                ElementKind::OccurrenceUsage,
            ]
        );
        for (at, name, portion) in [(2, "b", "snapshot"), (4, "c", "timeslice")] {
            assert_eq!(model.name(made[at]), Some(name));
            assert_eq!(
                model.maybe(made[at], "portionKind"),
                Some(&Value::EnumLit(portion))
            );
            assert!(model.flag(made[at], "isPortion"));
        }
    }

    /// What a transition with no source of its own, an exhibited parallel
    /// state, a payload with a short name and a usage that is only a
    /// keyword are built as.
    #[test]
    fn the_less_common_alternatives_are_the_elements_they_write() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "state def S { state a; transition accept T if g do h then a; transition then a; }",
        ));
        let made = model.owned(roots[0]);
        assert_eq!(model.kind(made[1]), ElementKind::TransitionUsage);
        assert_eq!(model.kind(made[2]), ElementKind::TransitionUsage);
        for part in ["triggerAction", "guardExpression", "effectAction"] {
            assert_eq!(reference_list(&model, made[1], part).len(), 1, "{part}");
        }

        let (model, roots) = build_model(&sysml_syntax::parse(
            "part p { exhibit s parallel { } #m; }",
        ));
        let made = model.owned(roots[0]);
        assert_eq!(model.kind(made[0]), ElementKind::ExhibitStateUsage);
        assert!(model.flag(made[0], "isParallel"));
        assert!(model.kind(made[1]).is_a(ElementKind::Usage));
        assert!(model
            .owned(made[1])
            .iter()
            .any(|&it| model.kind(it) == ElementKind::MetadataUsage));

        let (model, roots) = build_model(&sysml_syntax::parse(
            "flow f of <s> p : T from a.x to b.y; action a { accept <r> q : T; }",
        ));
        let carried = model
            .owned(roots[0])
            .iter()
            .copied()
            .find(|&it| model.kind(it) == ElementKind::PayloadFeature)
            .expect("what the flow carries");
        let accept = model.owned(roots[1])[0];
        let accepted = crate::payload_parameter(&model, accept).expect("what it waits for");
        for (payload, name, short) in [(carried, "p", "s"), (accepted, "q", "r")] {
            assert_eq!(model.name(payload), Some(name));
            assert_eq!(
                model.maybe(payload, "declaredShortName"),
                Some(&Value::String(short.to_string()))
            );
        }
        assert_eq!(model.maybe(accept, "declaredShortName"), None);
    }

    /// `StateActionUsage` is the action itself, not a wrapper around a
    /// declaration: `do providePower;` performs what it names, and the
    /// keyword before it says in which of a state's three roles.
    #[test]
    fn a_state_subaction_written_as_a_reference_still_becomes_one() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "state def S {\n\
             \tentry performSelfTest { in vehicle = 1; }\n\
             \tdo providePower;\n\
             \texit shutDown;\n\
             \texit action tidyUp;\n\
             }\n",
        ));
        let members: Vec<(ElementKind, Option<Role>)> = model
            .owned(roots[0])
            .iter()
            .map(|&id| (model.kind(id), model.member_role(id)))
            .collect();
        assert_eq!(
            members,
            [
                (ElementKind::PerformActionUsage, Some(Role::Entry)),
                (ElementKind::PerformActionUsage, Some(Role::Do)),
                (ElementKind::PerformActionUsage, Some(Role::Exit)),
                // an `exit` that declares an action rather than naming
                // one performs what it declares all the same:
                // `PerformActionUsageDeclaration = ( ... | 'action'
                // UsageDeclaration ) ValuePart?`
                (ElementKind::PerformActionUsage, Some(Role::Exit)),
            ]
        );
        // what a performed action's body declares is its own member, and
        // the name it performs by is a reference rather than a name of
        // its own
        let entry = model.owned(roots[0])[0];
        assert_eq!(model.name(entry), None);
        assert_eq!(
            model
                .owned(entry)
                .iter()
                .filter_map(|&id| model.name(id))
                .collect::<Vec<_>>(),
            ["vehicle"]
        );
    }

    /// `SendNode`, `AcceptNode` and `AssignmentNode` are metaclasses of
    /// their own; written on their own line they were building nothing at
    /// all, and an assignment written after an action name was arriving
    /// as if the action had a value.
    #[test]
    fn a_bare_action_node_becomes_the_node_it_is() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "action def A {\n\
             \tsend x via p;\n\
             \taccept sig : Sig;\n\
             \tassign x := 1;\n\
             \taction a1 assign y := 2;\n\
             }\n",
        ));
        let members: Vec<ElementKind> = model
            .owned(roots[0])
            .iter()
            .map(|&id| model.kind(id))
            .collect();
        assert_eq!(
            members,
            [
                ElementKind::SendActionUsage,
                ElementKind::AcceptActionUsage,
                ElementKind::AssignmentActionUsage,
                ElementKind::AssignmentActionUsage,
            ]
        );
        // `assign y := 2` gives the value to `y`; the assignment is not a
        // feature that has one
        let assignment = model.owned(roots[0])[3];
        assert!(model
            .owned(assignment)
            .iter()
            .all(|&id| model.kind(id) != ElementKind::FeatureValue));
    }

    /// `specialization s subtype A :> B;` writes as a statement of its own
    /// what a declaration writes as a clause, and the model had nothing
    /// standing for any of them.
    #[test]
    fn a_relationship_written_as_a_statement_is_an_element() {
        let text = "package K {\n\
                    \tclassifier A;\n\
                    \tclassifier B;\n\
                    \tspecialization s subtype A :> B;\n\
                    \tdisjoining d disjoint A from B;\n\
                    \tsubtype A :> B;\n\
                    }\n";
        let parse = sysml_syntax::parse_dialect(text, sysml_syntax::Dialect::KerML);
        assert!(parse.ok());
        let (model, roots) = build_model(&parse);
        let members: Vec<(Option<&str>, ElementKind)> = model
            .owned(roots[0])
            .iter()
            .map(|&id| (model.name(id), model.kind(id)))
            .collect();
        assert_eq!(
            members,
            [
                (Some("A"), ElementKind::Classifier),
                (Some("B"), ElementKind::Classifier),
                (Some("s"), ElementKind::Specialization),
                (Some("d"), ElementKind::Disjoining),
                // `Specialization = ( 'specialization' Identification )?
                // 'subtype' ...` -- the name is optional
                (None, ElementKind::Specialization),
            ]
        );
    }

    /// `ForLoopNode = 'for' ForVariableDeclarationMember 'in'
    /// ExpressionParameterMember ...` -- what the loop asks for is the
    /// sequence after `in`. Kept whole it arrives as a comparison, and
    /// the `in` was being read as a direction besides.
    #[test]
    fn a_for_loop_asks_for_what_it_iterates_over() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "action def A {\n\tfor t in 1..3 { action each; }\n}\n",
        ));
        let loop_node = model.owned(roots[0])[0];
        assert_eq!(model.kind(loop_node), ElementKind::ForLoopActionUsage);
        assert_eq!(model.maybe(loop_node, "direction"), None);
        let variable = model
            .owned(loop_node)
            .iter()
            .find_map(|&id| (model.name(id) == Some("t")).then_some(id))
            .expect("the loop declares what it binds");
        assert_eq!(model.kind(variable), ElementKind::ReferenceUsage);
        let asked = model
            .owned(loop_node)
            .iter()
            .find(|&&id| model.maybe(id, "direction") == Some(&Value::EnumLit("in")))
            .copied()
            .expect("the loop says what it iterates over");
        // `NodeParameter : ReferenceUsage = ownedRelationship +=
        // FeatureBinding` -- handed to the loop, with the range its value
        assert_eq!(model.kind(asked), ElementKind::ReferenceUsage);
        assert_eq!(
            crate::membership_kind(&model, asked),
            ElementKind::ParameterMembership
        );
        let asked = model
            .owned(asked)
            .iter()
            .find_map(|&it| model.maybe(it, "value")?.as_id())
            .expect("the parameter has a value");
        assert_eq!(model.kind(asked), ElementKind::OperatorExpression);
        assert_eq!(
            crate::expression_text(&model, asked).as_deref(),
            Some("1..3")
        );
    }

    #[test]
    fn a_condition_the_parser_pieced_together_is_kept_whole() {
        // `if x , y { ... }` is not a condition anybody meant, but the
        // parser recovers it as several pieces rather than one
        // expression, and what the model keeps has to be all of them --
        // reading only the first would say the branch asks about `x`
        let (model, roots) = build_model(&sysml_syntax::parse(
            "action def A {\n\tif x , y { action b; }\n}\n",
        ));
        let branch = model.owned(roots[0])[0];
        assert_eq!(model.kind(branch), ElementKind::IfActionUsage);
        let asked = model
            .owned(branch)
            .iter()
            .find(|&&id| model.kind(id) == ElementKind::Expression)
            .copied()
            .expect("the branch says what it asks");
        let written = model.owned(asked)[0];
        assert_eq!(
            model.maybe(written, "body").and_then(Value::as_str),
            Some("x , y")
        );
    }

    /// `else if q { ... }` is a branch that asks a question of its own:
    /// `IfNodeParameterMember` hands the first `if` a second one as what it
    /// does otherwise. Read as one statement, `q` was a loose expression and
    /// the `else` after it the first branch's, so whatever `q` said the
    /// action did `y` -- and never `z`.
    #[test]
    fn an_else_if_is_a_branch_that_asks_its_own_question() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "action def A {\n\
             \tif p { action x; } else if q { action y; } else { action z; }\n\
             }\n",
        ));
        let kinds = |id: ElementId| {
            model
                .owned(id)
                .iter()
                .map(|&c| model.kind(c))
                .collect::<Vec<_>>()
        };
        let asks = |id: ElementId| {
            let asked = model
                .owned(id)
                .iter()
                .copied()
                .find(|&c| model.kind(c).is_a(ElementKind::Expression))
                .expect("the branch says what it asks");
            crate::expression_text(&model, asked)
        };
        let first = model.owned(roots[0])[0];
        assert_eq!(
            kinds(first),
            [
                ElementKind::FeatureReferenceExpression,
                ElementKind::ActionUsage,
                ElementKind::IfActionUsage
            ]
        );
        assert_eq!(asks(first).as_deref(), Some("p"));
        let otherwise = model.owned(first)[2];
        assert_eq!(
            model.maybe(otherwise, "direction"),
            Some(&Value::EnumLit("in"))
        );
        assert_eq!(
            kinds(otherwise),
            [
                ElementKind::FeatureReferenceExpression,
                ElementKind::ActionUsage,
                ElementKind::ActionUsage
            ]
        );
        assert_eq!(asks(otherwise).as_deref(), Some("q"));
    }

    /// `InterfaceUsageDeclaration = UsageDeclaration ValuePart? ( 'connect'
    /// InterfacePart )? | InterfacePart` -- without a `connect` there is no
    /// declaration, and the name after the keyword is the first end.
    #[test]
    fn an_interface_without_connect_names_its_ends() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "package P {\n\tinterface a to b;\n\tinterface i connect a to b;\n}\n",
        ));
        let interfaces = model.owned(roots[0]).to_vec();
        assert_eq!(model.name(interfaces[0]), None);
        assert_eq!(model.name(interfaces[1]), Some("i"));
    }

    /// `accept after 5 [s] then off;` waits five seconds; the bracket is
    /// the unit of the time, and the transition counts nothing.
    #[test]
    fn the_unit_of_a_time_trigger_is_no_multiplicity() {
        let (model, _) = build_model(&sysml_syntax::parse(
            "state def S {\n\tstate off;\n\taccept after 5 [s] then off;\n\tthen timeslice t[0..*];\n}\n",
        ));
        let transition = model
            .ids()
            .find(|&id| model.kind(id) == ElementKind::TransitionUsage)
            .expect("the accept is a transition");
        assert_eq!(model.maybe(transition, "multiplicity"), None);
        assert!(
            !model
                .owned(transition)
                .iter()
                .any(|&it| model.kind(it) == ElementKind::MultiplicityRange),
            "the transition counts nothing"
        );
        // a step named in a statement still takes one
        let portion = model
            .ids()
            .find(|&id| model.name(id) == Some("t"))
            .expect("the timeslice is declared");
        assert!(model
            .owned(portion)
            .iter()
            .any(|&it| model.kind(it) == ElementKind::MultiplicityRange));
    }

    /// `WhileLoopNode : WhileLoopActionUsage = ... ( 'until'
    /// ExpressionParameterMember ';' )?` -- the parser writes the `until`
    /// as a statement of its own, and a second loop standing for it says
    /// the flow repeats twice over.
    #[test]
    fn an_until_closes_the_loop_written_before_it() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "action def A {\n\tloop { action tick; } until done;\n}\n",
        ));
        let members: Vec<ElementKind> = model
            .owned(roots[0])
            .iter()
            .map(|&id| model.kind(id))
            .collect();
        assert_eq!(members, [ElementKind::WhileLoopActionUsage]);
        let repeats = model.owned(roots[0])[0];
        let asked = model
            .owned(repeats)
            .iter()
            .find(|&&id| model.kind(id).is_a(ElementKind::Expression))
            .copied()
            .expect("the loop says what ends it");
        assert_eq!(model.kind(asked), ElementKind::FeatureReferenceExpression);
        assert_eq!(
            crate::expression_text(&model, asked).as_deref(),
            Some("done")
        );
    }

    /// `import all P::*` brings in what is private as well and `import
    /// P::**` everything nested under what it names. Neither was
    /// arriving, so both went out as the plain import they are not.
    #[test]
    fn an_import_keeps_what_it_says_it_brings_in() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "package P {\n\tprivate import all Q::*;\n\tprivate import Q::**;\n}\n",
        ));
        let imports = model.owned(roots[0]).to_vec();
        assert_eq!(
            model.get(imports[0], "isImportAll"),
            Some(&Value::Bool(true))
        );
        assert_eq!(model.get(imports[0], "isRecursive"), None);
        assert_eq!(
            model.get(imports[1], "isRecursive"),
            Some(&Value::Bool(true))
        );
        // `Q::**` imports `Q` and all under it; `Q::*::**` what is in it
        assert_eq!(model.kind(imports[1]), ElementKind::MembershipImport);
        let (model, roots) = build_model(&sysml_syntax::parse(
            "package P {\n\tprivate import Q::*::**;\n}\n",
        ));
        assert_eq!(
            model.kind(model.owned(roots[0])[0]),
            ElementKind::NamespaceImport
        );
    }

    /// `import Lib::**[@Meta];` imports a package that imports `Lib::**`
    /// and filters by `@Meta` -- `NamespaceImport = ... | importedNamespace
    /// = FilterPackage { ownedRelatedElement += importedNamespace }` -- and
    /// was built as the plain import of `Lib`, its brackets lost.
    #[test]
    fn a_filtered_import_imports_the_package_that_filters() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "package P {\n\tprivate import all Lib::**[@Meta][@Other];\n\tprivate import Lib::Q[@Meta];\n}\n",
        ));
        let imports = model.owned(roots[0]).to_vec();
        // `Lib::**` imports `Lib` and what is under it, as one membership
        for (import, named) in imports
            .iter()
            .zip([ElementKind::MembershipImport, ElementKind::MembershipImport])
        {
            assert_eq!(model.kind(*import), ElementKind::NamespaceImport);
            assert_eq!(model.owned(*import).len(), 1, "one filter package");
            let package = &model.owned(*import)[0];
            assert_eq!(model.kind(*package), ElementKind::Package);
            let owned = model.owned(*package);
            assert_eq!(model.kind(owned[0]), named);
            assert_eq!(model.member_visibility(owned[0]), Some(Vis::Public));
            for &filter in &owned[1..] {
                assert_eq!(model.kind(filter), ElementKind::ElementFilterMembership);
            }
        }
        let filtered = model.owned(model.owned(imports[0])[0]).to_vec();
        let conditions: Vec<String> = filtered[1..]
            .iter()
            .map(|&filter| {
                let condition = reference(&model, filter, "condition").unwrap();
                crate::expression_text(&model, condition).unwrap()
            })
            .collect();
        assert_eq!(conditions, ["@Meta", "@Other"]);
        assert_eq!(
            model.get(filtered[0], "isRecursive"),
            Some(&Value::Bool(true))
        );
        assert_eq!(
            model.get(filtered[0], "isImportAll"),
            Some(&Value::Bool(true))
        );
        assert_eq!(model.get(imports[0], "isRecursive"), None);
    }

    /// A string literal is what stands between its quotes with the
    /// escapes resolved: trimming the quotes off ate the escaped one at
    /// the end, and the backslash before it stayed.
    #[test]
    fn a_string_is_read_with_its_escapes_resolved() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "package P {\n\
             \tcomment C locale \"en-GB\" /* said */\n\
             \tpart def V { attribute greeting = \"say \\\"hi\\\"\"; }\n\
             }\n",
        ));
        let comment = model.owned(roots[0])[0];
        assert_eq!(
            model.get(comment, "locale").and_then(Value::as_str),
            Some("en-GB")
        );
        let greeting = model.owned(model.owned(roots[0])[1])[0];
        let literal = reference(&model, model.owned(greeting)[0], "value").unwrap();
        assert_eq!(model.kind(literal), ElementKind::LiteralString);
        assert_eq!(
            model.maybe(literal, "value").and_then(Value::as_str),
            Some("say \"hi\"")
        );
    }

    /// The elements a property points at, which a caller has just asked
    /// the builder to have written.
    fn reference_list<'a>(model: &'a Model, of: ElementId, property: &str) -> &'a [ElementId] {
        model
            .get(of, property)
            .and_then(Value::as_ids)
            .unwrap_or_default()
    }

    /// What stands between an `end` and the declaration after it is the cross
    /// feature, and the declaration is the end.
    ///
    /// `end [1] feature src references source;` -- and the standard says where
    /// the cross feature lands: "owned cross features are in the namespace of
    /// the owning association ends, so their names are qualified by the name
    /// of the association ends". Read the other way round, the association's
    /// end is the `[1]` and the end the source declared is nested inside it.
    #[test]
    fn a_cross_feature_belongs_to_the_end_written_after_it() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "connection def C {\n\tend [1] feature src references source;\n}\n",
        ));
        let ends: Vec<Option<&str>> = model
            .owned(roots[0])
            .iter()
            .map(|&id| model.name(id))
            .collect();
        assert_eq!(ends, [Some("src")]);
        let end = model.owned(roots[0])[0];
        assert_eq!(model.maybe(end, "isEnd"), Some(&Value::Bool(true)));
        // the cross feature is nameless here and is not an end itself
        let cross = model
            .owned(end)
            .iter()
            .copied()
            .find(|&it| model.kind(it).is_a(ElementKind::Feature))
            .expect("the `[1]` stands for a cross feature");
        assert_eq!(model.name(cross), None);
        assert_eq!(model.maybe(cross, "isEnd"), None);
        assert_eq!(
            model
                .owned(cross)
                .iter()
                .map(|&it| model.kind(it))
                .collect::<Vec<_>>(),
            [ElementKind::MultiplicityRange]
        );
    }

    #[test]
    fn statements_name_themselves_with_a_plain_reference() {
        // `action b accept x;` and `action stop terminate;` write their
        // names as references, not NAME nodes, while a bare `fork;` names
        // nothing at all
        let (model, roots) = build_model(&sysml_syntax::parse(
            "action def A {\n\
             \tmerge m;\n\
             \tfork;\n\
             \taction b accept x;\n\
             \taction stop terminate;\n\
             \tfirst m then b;\n\
             }\n",
        ));
        let names: Vec<&str> = model
            .owned(roots[0])
            .iter()
            .filter_map(|&id| model.name(id))
            .collect();
        assert_eq!(names, ["m", "b", "stop"]);
    }

    use super::*;

    #[test]
    fn builds_a_small_model() {
        let text = "package VehicleModel {\n  private import ScalarValues::*;\n  doc /* The vehicle model. */\n  abstract part def Vehicle {\n    attribute mass : Real = 1200.0;\n    part wheels : Wheel[4];\n  }\n  part myCar : Vehicle;\n}\n";
        let parse = sysml_syntax::parse(text);
        assert!(parse.ok());
        let (model, roots) = build_model(&parse);

        assert_eq!(roots.len(), 1);
        let pkg = roots[0];
        assert_eq!(model.kind(pkg), ElementKind::Package);
        assert_eq!(model.name(pkg), Some("VehicleModel"));

        let owned = model.owned(pkg);
        assert_eq!(owned.len(), 4);
        assert_eq!(model.kind(owned[0]), ElementKind::NamespaceImport);
        assert_eq!(model.kind(owned[1]), ElementKind::Documentation);
        assert_eq!(
            model.maybe(owned[1], "body").and_then(Value::as_str),
            // with the space before its `*/`: KerML 8.2.3.3.2 takes off
            // the white space after `/*` and nothing at the other end
            Some("The vehicle model. ")
        );

        let vehicle = owned[2];
        assert_eq!(model.kind(vehicle), ElementKind::PartDefinition);
        assert_eq!(model.name(vehicle), Some("Vehicle"));
        assert_eq!(model.get(vehicle, "isAbstract"), Some(&Value::Bool(true)));
        let members = model.owned(vehicle);
        assert_eq!(model.kind(members[0]), ElementKind::AttributeUsage);
        assert_eq!(model.name(members[0]), Some("mass"));
        assert_eq!(model.kind(members[1]), ElementKind::PartUsage);

        assert_eq!(model.kind(owned[3]), ElementKind::PartUsage);
        assert_eq!(model.name(owned[3]), Some("myCar"));
    }

    #[test]
    fn namespaces_and_kindless_definitions() {
        let parse =
            sysml_syntax::parse_dialect("namespace N { type T; }", sysml_syntax::Dialect::KerML);
        let (model, roots) = build_model(&parse);
        assert_eq!(model.kind(roots[0]), ElementKind::Namespace);

        // `#keyword def X` takes its kind from the keyword's metadata, so
        // the declaration names none -- but `def` still makes it a SysML
        // definition, which is what a definition diagram draws
        let parse = sysml_syntax::parse("#service def X;");
        let (model, roots) = build_model(&parse);
        assert_eq!(model.kind(roots[0]), ElementKind::Definition);

        // a KerML declaration with no recognised keyword stays a classifier
        let parse = sysml_syntax::parse_dialect("classifier C;", sysml_syntax::Dialect::KerML);
        let (model, roots) = build_model(&parse);
        assert_eq!(model.kind(roots[0]), ElementKind::Classifier);

        // KerML `multiplicity` declarations map to Multiplicity
        let parse = sysml_syntax::parse_dialect("multiplicity m;", sysml_syntax::Dialect::KerML);
        let (model, roots) = build_model(&parse);
        assert_eq!(model.kind(roots[0]), ElementKind::Multiplicity);
    }

    #[test]
    fn kerml_classifiers() {
        let text = "package K { classifier A; datatype D; assoc struct S; feature f; }";
        let parse = sysml_syntax::parse_dialect(text, sysml_syntax::Dialect::KerML);
        assert!(parse.ok());
        let (model, roots) = build_model(&parse);
        let kinds: Vec<_> = model
            .owned(roots[0])
            .iter()
            .map(|id| model.kind(*id))
            .collect();
        assert_eq!(
            kinds,
            vec![
                ElementKind::Classifier,
                ElementKind::DataType,
                ElementKind::AssociationStructure,
                ElementKind::Feature,
            ]
        );
    }

    /// A body handed to an `if` or a `while` as a declaration, and an
    /// invariant that says it never holds.
    ///
    /// `if c action t { } else action e { }` hands the node two named
    /// bodies, as `if c { } else { }` hands it two nameless ones, and
    /// `inv false` is `isNegated ?= 'false'`.
    #[test]
    fn a_body_handed_by_name_and_a_negated_invariant_are_what_they_say() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "action def A {\n\
             \tif c action t { } else action e { }\n\
             \twhile c action b { } until d;\n\
             \taction z;\n\
             }\n",
        ));
        let owned = |id: ElementId| {
            model
                .owned(id)
                .iter()
                .map(|&c| (model.kind(c), model.name(c).map(str::to_owned)))
                .collect::<Vec<_>>()
        };
        let members = model.owned(roots[0]).to_vec();
        assert_eq!(
            members.iter().map(|&it| model.kind(it)).collect::<Vec<_>>(),
            [
                ElementKind::IfActionUsage,
                ElementKind::WhileLoopActionUsage,
                ElementKind::ActionUsage,
            ]
        );
        assert_eq!(
            owned(members[0]),
            [
                (ElementKind::FeatureReferenceExpression, None),
                (ElementKind::ActionUsage, Some("t".to_owned())),
                (ElementKind::ActionUsage, Some("e".to_owned())),
            ]
        );
        assert_eq!(
            owned(members[1]),
            [
                (ElementKind::FeatureReferenceExpression, None),
                (ElementKind::ActionUsage, Some("b".to_owned())),
                (ElementKind::FeatureReferenceExpression, None),
            ]
        );

        let kerml = sysml_syntax::parse_dialect(
            "class C {\n\
             \tinv true held { true }\n\
             \tinv false never { true }\n\
             \tinv { false }\n\
             }\n",
            sysml_syntax::Dialect::KerML,
        );
        let (model, roots) = build_model(&kerml);
        let negated: Vec<(Option<&str>, bool)> = model
            .owned(roots[0])
            .iter()
            .filter(|&&it| model.kind(it) == ElementKind::Invariant)
            .map(|&it| {
                let said = model.get(it, "isNegated") == Some(&Value::Bool(true));
                (model.name(it), said)
            })
            .collect();
        assert_eq!(
            negated,
            [(Some("held"), false), (Some("never"), true), (None, false)]
        );
    }

    /// The first element named `name`, of whatever kind.
    fn named(model: &Model, name: &str) -> ElementId {
        model
            .ids()
            .find(|&id| model.name(id) == Some(name))
            .unwrap_or_else(|| panic!("`{name}` is declared"))
    }

    fn kerml(text: &str) -> (Model, Vec<ElementId>) {
        let parse = sysml_syntax::parse_dialect(text, sysml_syntax::Dialect::KerML);
        assert!(parse.ok(), "{text} parses");
        build_model(&parse)
    }

    /// What a type owns without its being a feature of it.
    ///
    /// The bounds of a multiplicity (`MultiplicityExpressionMember :
    /// OwningMembership`), KerML's prefix metadata (`#M class Tagged;`
    /// builds a `MetadataFeature`, which a check for the SysML
    /// `MetadataUsage` alone would miss), a `member feature` (`TypeFeatureMember :
    /// OwningMembership`) and a cross feature (`OwnedCrossFeatureMember :
    /// OwningMembership`) must not come out behind a `FeatureMembership`,
    /// as features of what they are written in.
    #[test]
    fn what_a_type_owns_as_a_member_is_not_its_feature() {
        let (model, _) = kerml(
            "metaclass M;\n\
             class B;\n\
             #M class Tagged;\n\
             struct S {\n\
             \tfeature f : B [1..2];\n\
             \tmember feature g : B;\n\
             \tfeature h : B;\n\
             }\n\
             assoc struct LS {\n\
             \tend b2[0..1] feature b : B { feature c : B; }\n\
             \tend feature a : B { feature d : B; }\n\
             }\n",
        );
        let membership = |id| crate::membership_kind(&model, id);

        let tagged = named(&model, "Tagged");
        let metadata = model.owned(tagged)[0];
        assert!(model.kind(metadata).is_a(ElementKind::MetadataFeature));
        assert_eq!(membership(metadata), ElementKind::OwningMembership);

        let f = named(&model, "f");
        let range = reference(&model, f, "multiplicity").unwrap();
        for &bound in model.owned(range) {
            assert_eq!(membership(bound), ElementKind::OwningMembership);
        }
        assert_eq!(model.owned(range).len(), 2);

        assert_eq!(
            membership(named(&model, "g")),
            ElementKind::OwningMembership
        );
        assert_eq!(
            membership(named(&model, "h")),
            ElementKind::FeatureMembership
        );

        let b = named(&model, "b");
        let cross = named(&model, "b2");
        assert_eq!(model.owner(cross), Some(b));
        assert_eq!(membership(cross), ElementKind::OwningMembership);
        assert_eq!(crate::owned_cross_feature(&model, b), Some(cross));
        assert_eq!(
            membership(named(&model, "c")),
            ElementKind::FeatureMembership
        );
        // an end with no cross feature written has none, whatever it owns
        let a = named(&model, "a");
        assert_eq!(crate::owned_cross_feature(&model, a), None);
    }

    /// `bind w.h = a.m;` and KerML's `binding f = g;` write their second end
    /// after an `=`, and the end is all it is: the connector owns no
    /// `FeatureValue`, which would make the expression `a.m` its value.
    #[test]
    fn the_second_end_of_a_binding_is_not_its_value() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "part def C {\n\tpart w { port h; }\n\tpart a { port m; }\n\tbind w.h = a.m;\n\tbinding b bind w.h = a.m;\n\tattribute x = 1;\n}\n",
        ));
        let (kerml, _) = kerml("struct S {\n\tfeature f;\n\tfeature g;\n\tbinding f = g;\n}\n");
        let valued = |model: &Model, id: ElementId| {
            model
                .owned(id)
                .iter()
                .any(|&it| model.kind(it) == ElementKind::FeatureValue)
        };
        let bindings: Vec<bool> = model
            .owned(roots[0])
            .iter()
            .filter(|&&it| model.kind(it).is_a(ElementKind::BindingConnector))
            .map(|&it| valued(&model, it))
            .collect();
        assert_eq!(bindings, [false, false]);
        // an ordinary value is still kept
        assert!(valued(&model, named(&model, "x")));
        let binding = kerml
            .ids()
            .find(|&it| kerml.kind(it).is_a(ElementKind::BindingConnector))
            .expect("the binding is built");
        assert!(!valued(&kerml, binding));
    }

    /// `isSufficient ?= 'all'`: a type, a feature and a connector that say
    /// `all` are sufficient, and were interchanged as not being.
    #[test]
    fn all_makes_a_type_sufficient() {
        let (model, _) = kerml(
            "class A;\n\
             class all C specializes A;\n\
             class N;\n\
             struct S {\n\
             \tfeature f;\n\
             \tfeature g;\n\
             \tfeature all suf : A;\n\
             \tconnector all from f to g;\n\
             \tconnector plain from f to g;\n\
             }\n",
        );
        let sufficient = |id| model.get(id, "isSufficient") == Some(&Value::Bool(true));
        assert!(sufficient(named(&model, "C")));
        assert!(!sufficient(named(&model, "N")));
        assert!(sufficient(named(&model, "suf")));
        assert!(!sufficient(named(&model, "plain")));
        let connectors: Vec<bool> = model
            .ids()
            .filter(|&it| model.kind(it) == ElementKind::Connector)
            .map(sufficient)
            .collect();
        assert_eq!(connectors, [true, false]);
        // and `import all` is an import of everything, not a sufficient one
        let (model, roots) = build_model(&sysml_syntax::parse(
            "package P { private import all Q::*; }",
        ));
        let import = model.owned(roots[0])[0];
        assert_eq!(model.maybe(import, "isSufficient"), None);
        assert_eq!(model.get(import, "isImportAll"), Some(&Value::Bool(true)));
    }

    /// The connectors KerML and SysML both write build the metaclass of the
    /// file's own notation: `flow`, `succession flow` and `succession` in a
    /// `.kerml` file are KerML's `Flow`, `SuccessionFlow` and `Succession`,
    /// not the SysML usages, and `binding` in a `.sysml` file is SysML's
    /// `BindingConnectorAsUsage`, not KerML's `BindingConnector`.
    #[test]
    fn a_connector_is_of_the_notation_it_is_written_in() {
        let (model, roots) = kerml(
            "struct S {\n\
             \tfeature f;\n\
             \tfeature g;\n\
             \tsuccession su first f then g;\n\
             \tbinding bi of f = g;\n\
             }\n\
             flow fl of S from S::f to S::g;\n\
             succession flow sfl from S::f to S::g;\n",
        );
        assert_eq!(model.kind(named(&model, "su")), ElementKind::Succession);
        assert_eq!(
            model.kind(named(&model, "bi")),
            ElementKind::BindingConnector
        );
        assert_eq!(model.kind(named(&model, "fl")), ElementKind::Flow);
        assert_eq!(
            model.kind(named(&model, "sfl")),
            ElementKind::SuccessionFlow
        );
        assert_eq!(roots.len(), 3);

        let (model, roots) = build_model(&sysml_syntax::parse(
            "part def A {\n\
             \tport p1;\n\
             \tport p2;\n\
             \tbinding b1 bind p1 = p2;\n\
             \tbinding bind p1 = p2;\n\
             \tbind p1 = p2;\n\
             \tsuccession s first p1 then p2;\n\
             \tflow fl from p1 to p2;\n\
             }\n",
        ));
        let kinds: Vec<ElementKind> = model
            .owned(roots[0])
            .iter()
            .map(|&it| model.kind(it))
            .filter(|kind| kind.is_a(ElementKind::Connector))
            .collect();
        assert_eq!(
            kinds,
            [
                ElementKind::BindingConnectorAsUsage,
                ElementKind::BindingConnectorAsUsage,
                ElementKind::BindingConnectorAsUsage,
                ElementKind::SuccessionAsUsage,
                ElementKind::FlowUsage,
            ]
        );
    }

    /// `multiplicity mm [1..*];` is `MultiplicityRange = 'multiplicity'
    /// Identification MultiplicityBounds TypeBody`: the range, named, and
    /// owning its two bounds -- not a `Multiplicity` owning a nameless one.
    #[test]
    fn a_multiplicity_declared_with_bounds_is_the_range() {
        let (model, roots) = kerml("multiplicity mm [1..*];\nmultiplicity m subsets mm;\n");
        let mm = roots[0];
        assert_eq!(model.kind(mm), ElementKind::MultiplicityRange);
        assert_eq!(model.name(mm), Some("mm"));
        assert_eq!(model.maybe(mm, "multiplicity"), None);
        let lower = reference(&model, mm, "lowerBound").expect("a lower bound");
        let upper = reference(&model, mm, "upperBound").expect("an upper bound");
        assert_eq!(model.owned(mm), [lower, upper]);
        assert_eq!(model.kind(lower), ElementKind::LiteralInteger);
        assert_eq!(model.kind(upper), ElementKind::LiteralInfinity);
        assert_eq!(
            crate::membership_kind(&model, lower),
            ElementKind::OwningMembership
        );
        // and one with none is the multiplicity it always was
        assert_eq!(model.kind(roots[1]), ElementKind::Multiplicity);
    }

    /// What stands after the keyword that introduces a connector's ends
    /// counts an end, not the connector: `connect [1] p1 to [0..*] p2;`
    /// declares a connection with no multiplicity of its own. Read as the
    /// connector's, the `[1]` made it one of exactly one.
    #[test]
    fn an_end_multiplicity_is_not_the_connectors() {
        let (model, roots) = build_model(&sysml_syntax::parse(
            "part def A {\n\
             \tport p1;\n\
             \tport p2;\n\
             \tconnect [1] p1 to [0..*] p2;\n\
             \tconnection c2 [2] connect [3] p1 to [4] p2;\n\
             \tsuccession s first [1] p1 then [1] p2;\n\
             \tpart x [5];\n\
             }\n",
        ));
        let (kerml, _) = kerml(
            "struct S {\n\tfeature f;\n\tfeature g;\n\tconnector c [6] from [7] f to [8] g;\n}\n",
        );
        let bound = |model: &Model, id: ElementId| {
            let range = reference(model, id, "multiplicity")?;
            let bound = reference(model, range, "bound")?;
            model.get(bound, "value").and_then(Value::as_int)
        };
        let members = model.owned(roots[0]);
        let connectors: Vec<Option<i64>> = members
            .iter()
            .filter(|&&it| model.kind(it).is_a(ElementKind::Connector))
            .map(|&it| bound(&model, it))
            .collect();
        assert_eq!(connectors, [None, Some(2), None]);
        assert_eq!(bound(&model, named(&model, "x")), Some(5));
        assert_eq!(bound(&kerml, named(&kerml, "c")), Some(6));
    }
}
