//! The specializations the standard implies, one constraint at a time.
//!
//! Each `check...Specialization` in the metamodel names the library
//! element a model element must specialize without saying so, and most
//! of them read where the element stands as well as what it is: a part
//! is one of `Parts::parts`, and a part of an item is one of that item's
//! `subparts` too. What is held here is the relationship the pass
//! writes -- its kind and what it names -- against the constraint that
//! asks for it, over the library as it is published.

use sysml_model::{ElementId, ElementKind, Value};
use sysml_semantics::Workspace;

const MODEL: &str = "package M {
    part def A;
    item def I { part sub; item bit; constraint ok { true } }
    attribute def D;
    enum def Colour { red; green; }
    port def PD { port inner : PD; }
    part def Q {
        part b : A;
        attribute x;
        ref item r : I;
        port p : PD;
        action act { action step1; }
        perform action perf;
        state st { entry action en; do action d; exit action ex; state s1; }
        exhibit state shown;
        connect b to b;
        bind x = x;
    }
    part top;
    part sub2 :> top;
    connection def C { end part e1 : A; end part e2 : A; }
    connection def N { end part e1 : A; end part e2 : A; end part e3 : A; }
    flow def F;
    allocation def Al;
    individual occurrence def Ind;
    action def Act {
        in p : D;
        action a1; action a2;
        first a1 then a2;
        decide dc;
    }
    action def Flow {
        attribute v : ScalarValues::Integer;
        action set assign v := 1;
        action a1; action a2;
        decide dn; merge mg;
        first dn then a1;
        first a2 then mg;
    }
    action def Act2 :> Act { in q : D; }
    calc def Calc { in x : D; return r : D; }
    calc def Calc2 :> Calc { in y : D; return s : D; }
    requirement def R { subject s : A; actor who : A; require constraint { true } }
    requirement def R2 :> R { subject t : A; }
    variation part def V :> A { variant part v1; }
}
";

/// The model above over the published library, with what the standard
/// implies written into it.
fn materialized() -> Workspace {
    let mut ws = Workspace::new();
    ws.load_dir(&sysml_corpus::library())
        .expect("the library loads");
    ws.add_file("m.sysml", MODEL);
    ws.resolve_all();
    assert!(ws.unresolved().is_empty(), "{:?}", ws.unresolved());
    assert!(ws.materialize_implied() > 0);
    ws
}

/// Resolved once and read by each of the checks below: loading the
/// library is most of what any one of them would spend.
#[test]
fn what_the_standard_implies_is_written_as_it_states_it() {
    let ws = materialized();
    a_usage_subsets_the_library_feature_of_its_kind(&ws);
    a_usage_subsets_the_feature_of_the_type_it_is_written_in(&ws);
    the_actions_of_a_state_redefine_the_ones_every_state_has(&ws);
    what_connects_specializes_too(&ws);
    a_parameter_redefines_the_one_it_stands_in_the_place_of(&ws);
    a_variant_is_one_of_its_variation_and_an_individual_has_a_life(&ws);
    an_assignment_says_what_it_writes_to(&ws);
    a_succession_at_a_decision_or_a_merge_is_one_of_its_links(&ws);
    // what is implied is implied once
    let mut again = ws;
    assert_eq!(again.materialize_implied(), 0);
}

/// The element a qualified name names.
fn at(ws: &Workspace, path: &str) -> ElementId {
    ws.clone()
        .named_globally(path)
        .unwrap_or_else(|| panic!("nothing is called `{path}`"))
}

/// What `element` holds implied specializations of, each with its kind.
/// What features it is implied too, and is read by `featured_by`.
fn implied(ws: &Workspace, element: ElementId) -> Vec<(ElementKind, String)> {
    let model = ws.model();
    model
        .owned(element)
        .iter()
        .filter(|&&it| model.flag(it, "isImplied"))
        .filter(|&&it| model.kind(it).is_a(ElementKind::Specialization))
        .map(|&it| {
            let target = [
                "redefinedFeature",
                "subsettedFeature",
                "type",
                "superclassifier",
            ]
            .iter()
            .find_map(|named| model.maybe(it, named).and_then(Value::as_id))
            .expect("a specialization names what it specializes");
            (model.kind(it), ws.qualified_name_of(target))
        })
        .collect()
}

fn subsets(path: &str) -> (ElementKind, String) {
    (ElementKind::Subsetting, path.to_string())
}

fn redefines(path: &str) -> (ElementKind, String) {
    (ElementKind::Redefinition, path.to_string())
}

fn subclassifies(path: &str) -> (ElementKind, String) {
    (ElementKind::Subclassification, path.to_string())
}

/// `checkPartUsageSpecialization` -- "specializesFromLibrary(
/// 'Parts::parts')" -- and its like for every kind of usage: a usage
/// subsets the library *feature* of its kind, and is not typed by the
/// classifier that feature is typed by.
fn a_usage_subsets_the_library_feature_of_its_kind(ws: &Workspace) {
    assert_eq!(implied(ws, at(ws, "M::top")), [subsets("Parts::parts")]);
    // `checkFeatureDataValueSpecialization`, where nothing narrower
    // applies: a reference typed by a structure is one of the objects
    assert_eq!(
        implied(ws, at(ws, "M::Q::x")),
        [subsets("Base::dataValues")]
    );
    assert_eq!(implied(ws, at(ws, "M::Q::r")), [subsets("Items::items")]);
    // what subsets a part is one of the parts already
    assert_eq!(implied(ws, at(ws, "M::sub2")), []);
    // and nothing is typed by a library classifier it did not name
    let model = ws.model();
    for usage in ["M::top", "M::Q::b", "M::Q::x", "M::Q::act", "M::Q::st"] {
        let typed: Vec<String> = model
            .types_of(at(ws, usage))
            .map(|ty| ws.qualified_name_of(ty))
            .collect();
        assert!(
            typed.iter().all(|ty| ty.starts_with("M::")),
            "{usage}: {typed:?}"
        );
    }
}

/// The constraints that read where a usage stands:
/// `checkPartUsageSubpartSpecialization`, `checkActionUsageOwnedAction
/// Specialization`, `checkActionUsageSubactionSpecialization`,
/// `checkPerformActionUsageSpecialization`, `checkPortUsageOwnedPort
/// Specialization`, `checkPortUsageSubportSpecialization`, `checkState
/// UsageOwnedStateSpecialization`, `checkStateUsageExclusiveState
/// Specialization`, `checkExhibitStateUsageSpecialization`,
/// `checkItemUsageSubitemSpecialization` and `checkConstraintUsage
/// CheckedConstraintSpecialization`.
fn a_usage_subsets_the_feature_of_the_type_it_is_written_in(ws: &Workspace) {
    for (usage, wanted) in [
        ("M::I::sub", "Items::Item::subparts"),
        ("M::I::bit", "Items::Item::subitems"),
        ("M::I::ok", "Items::Item::checkedConstraints"),
        ("M::Q::b", "Items::Item::subparts"),
        ("M::Q::p", "Parts::Part::ownedPorts"),
        ("M::PD::inner", "Ports::Port::subports"),
        ("M::Q::act", "Parts::Part::ownedActions"),
        ("M::Q::act::step1", "Actions::Action::subactions"),
        ("M::Q::perf", "Parts::Part::performedActions"),
        ("M::Q::st", "Parts::Part::ownedStates"),
        ("M::Q::st::s1", "States::StateAction::exclusiveStates"),
        ("M::Q::shown", "Parts::Part::exhibitedStates"),
        ("M::R::who", "Requirements::RequirementCheck::actors"),
    ] {
        let held = implied(ws, at(ws, usage));
        assert!(held.contains(&subsets(wanted)), "{usage}: {held:?}");
    }
}

/// `checkActionUsageStateActionRedefinition`: `entry`, `do` and `exit`
/// each redefine the action a state has for it.
fn the_actions_of_a_state_redefine_the_ones_every_state_has(ws: &Workspace) {
    for (action, wanted) in [
        ("M::Q::st::en", "States::StateAction::entryAction"),
        ("M::Q::st::d", "States::StateAction::doAction"),
        ("M::Q::st::ex", "States::StateAction::exitAction"),
    ] {
        let held = implied(ws, at(ws, action));
        assert!(held.contains(&redefines(wanted)), "{action}: {held:?}");
    }
}

/// `checkConnectionDefinitionSpecializations` and `...Binary
/// Specialization`, `checkFlowDefinitionSpecialization`, `checkAllocation
/// DefinitionSpecialization`, `checkConnectionUsageBinarySpecialization`,
/// `checkBindingConnectorSpecialization`, `checkSuccessionSpecialization`:
/// a relationship that is a type specializes like any other type.
fn what_connects_specializes_too(ws: &Workspace) {
    assert_eq!(
        implied(ws, at(ws, "M::C")),
        [subclassifies("Connections::BinaryConnection")]
    );
    assert_eq!(
        implied(ws, at(ws, "M::N")),
        [subclassifies("Connections::Connection")]
    );
    assert_eq!(
        implied(ws, at(ws, "M::F")),
        [subclassifies("Flows::MessageAction")]
    );
    assert_eq!(
        implied(ws, at(ws, "M::Al")),
        [subclassifies("Allocations::Allocation")]
    );
    let model = ws.model();
    let owned_of = |owner: &str, kind: ElementKind| {
        model
            .owned(at(ws, owner))
            .iter()
            .copied()
            .find(|&it| model.kind(it) == kind)
            .unwrap_or_else(|| panic!("no {kind:?} in {owner}"))
    };
    for (owner, kind, wanted) in [
        (
            "M::Q",
            ElementKind::ConnectionUsage,
            "Connections::binaryConnections",
        ),
        (
            "M::Q",
            ElementKind::BindingConnectorAsUsage,
            "Links::selfLinks",
        ),
        (
            "M::Act",
            ElementKind::SuccessionAsUsage,
            "Occurrences::happensBeforeLinks",
        ),
        (
            "M::Act",
            ElementKind::DecisionNode,
            "Actions::Action::decisions",
        ),
    ] {
        let held = implied(ws, owned_of(owner, kind));
        assert!(held.contains(&subsets(wanted)), "{kind:?}: {held:?}");
    }
}

/// `checkFeatureParameterRedefinition` and `checkFeatureResult
/// Redefinition`: a parameter redefines the one at its position in what
/// its owner specializes, and a result the result. And the subject of a
/// requirement the subject of the one it specializes.
fn a_parameter_redefines_the_one_it_stands_in_the_place_of(ws: &Workspace) {
    assert_eq!(implied(ws, at(ws, "M::Act2::q")), [redefines("M::Act::p")]);
    assert_eq!(
        implied(ws, at(ws, "M::Calc2::y")),
        [redefines("M::Calc::x")]
    );
    assert_eq!(
        implied(ws, at(ws, "M::Calc2::s")),
        [redefines("M::Calc::r")]
    );
    assert_eq!(implied(ws, at(ws, "M::R2::t")), [redefines("M::R::s")]);
    let subject = implied(ws, at(ws, "M::R::s"));
    assert!(
        subject.contains(&redefines("Requirements::RequirementCheck::subj")),
        "{subject:?}"
    );
}

/// `checkUsageVariationDefinitionSpecialization` -- "owningVariation
/// Definition <> null implies specializes(owningVariationDefinition)" --
/// and `checkOccurrenceDefinitionIndividualSpecialization`.
fn a_variant_is_one_of_its_variation_and_an_individual_has_a_life(ws: &Workspace) {
    let typed = |path: &str| (ElementKind::FeatureTyping, path.to_string());
    let red = implied(ws, at(ws, "M::Colour::red"));
    assert!(red.contains(&typed("M::Colour")), "{red:?}");
    let variant = implied(ws, at(ws, "M::V::v1"));
    assert!(variant.contains(&typed("M::V")), "{variant:?}");
    let individual = implied(ws, at(ws, "M::Ind"));
    assert!(
        individual.contains(&subclassifies("Occurrences::Life")),
        "{individual:?}"
    );
    // `checkOccurrenceDefinitionMultiplicitySpecialization` --
    // "isIndividual implies multiplicity <> null and multiplicity.
    // specializesFromLibrary('Base::zeroOrOne')"
    let multiplicity = ws
        .model()
        .maybe(at(ws, "M::Ind"), "multiplicity")
        .and_then(Value::as_id)
        .expect("an individual has a multiplicity");
    assert_eq!(implied(ws, multiplicity), [subsets("Base::zeroOrOne")]);
}

/// `checkAssignmentActionUsageStartingAtRedefinition`, `...AccessedFeature
/// Redefinition` and `...ReferentRedefinition`: the first parameter of an
/// assignment owns a feature redefining `startingAt`, and that one a
/// feature redefining `accessedFeature` and the feature assigned to.
fn an_assignment_says_what_it_writes_to(ws: &Workspace) {
    let model = ws.model();
    let features = |of: ElementId| -> Vec<ElementId> {
        model
            .owned(of)
            .iter()
            .copied()
            .filter(|&it| model.kind(it) == ElementKind::ReferenceUsage)
            .collect()
    };
    let target = features(at(ws, "M::Flow::set"))[0];
    let [starting] = features(target)[..] else {
        panic!("the target owns one feature");
    };
    const ON: &str = "FeatureReferencingPerformances::FeatureAccessPerformance::onOccurrence";
    assert_eq!(
        implied(ws, starting),
        [redefines(&format!("{ON}::startingAt"))]
    );
    let [accessed] = features(starting)[..] else {
        panic!("and that one another");
    };
    assert_eq!(
        implied(ws, accessed),
        [
            redefines(&format!("{ON}::startingAt::accessedFeature")),
            redefines("M::Flow::v"),
        ]
    );
}

/// `checkDecisionNodeOutgoingSuccessionSpecialization` and `checkMerge
/// NodeIncomingSuccessionSpecialization`: `subsetsChain(self, ...)`, a
/// subsetting of the chain through the node to its `outgoingHBLink` or
/// `incomingHBLink`, which the subsetting owns.
fn a_succession_at_a_decision_or_a_merge_is_one_of_its_links(ws: &Workspace) {
    let model = ws.model();
    let chains: Vec<Vec<String>> = model
        .owned(at(ws, "M::Flow"))
        .iter()
        .filter(|&&it| model.kind(it).is_a(ElementKind::Succession))
        .flat_map(|&succession| model.owned(succession).to_vec())
        .filter(|&it| model.kind(it) == ElementKind::Subsetting && model.flag(it, "isImplied"))
        .filter_map(|it| model.maybe(it, "subsettedFeature").and_then(Value::as_id))
        .filter(|&general| !model.chaining_feature(general).is_empty())
        .map(|general| {
            assert_eq!(
                model.owner(general).map(|it| model.kind(it)),
                Some(ElementKind::Subsetting),
                "the chain is the subsetting's own"
            );
            model
                .chaining_feature(general)
                .iter()
                .map(|&step| ws.qualified_name_of(step))
                .collect()
        })
        .collect();
    assert_eq!(
        chains,
        [
            [
                "M::Flow::dn",
                "ControlPerformances::DecisionPerformance::outgoingHBLink"
            ],
            [
                "M::Flow::mg",
                "ControlPerformances::MergePerformance::incomingHBLink"
            ],
        ]
    );
}

/// What features a feature, and what a value and a reference bind.
///
/// KerML, where a feature varies only if it says `var`: the SysML
/// derivation of that is not what is held here.
const FEATURED: &str = "package K {
    class C {
        feature f : ScalarValues::Integer = 1;
        var feature g : ScalarValues::Integer := 2;
        feature h : ScalarValues::Integer default 3;
        feature i = f;
        feature j = f + 1;
        feature many [0..*];
    }
    assoc X { end [0..1] feature a : C; end feature b : C; }
}
";

#[test]
fn what_features_and_what_binds_is_written_as_the_standard_states_it() {
    let mut ws = Workspace::new();
    ws.load_dir(&sysml_corpus::library())
        .expect("the library loads");
    ws.add_file("k.kerml", FEATURED);
    ws.resolve_all();
    assert!(ws.unresolved().is_empty(), "{:?}", ws.unresolved());
    ws.materialize_implied();
    let ws = &ws;
    let model = ws.model();
    // the types an implied `TypeFeaturing` of `feature` names
    let featuring = |feature: ElementId| -> Vec<ElementId> {
        model
            .owned(feature)
            .iter()
            .filter(|&&it| model.kind(it) == ElementKind::TypeFeaturing)
            .filter(|&&it| model.flag(it, "isImplied"))
            .flat_map(|&it| model.featuring_type(it).to_vec())
            .collect()
    };
    let featured_by = |feature: ElementId| -> Vec<String> {
        featuring(feature)
            .into_iter()
            .map(|by| ws.qualified_name_of(by))
            .collect()
    };
    let bindings = |owner: ElementId| -> Vec<ElementId> {
        model
            .owned(owner)
            .iter()
            .copied()
            .filter(|&it| model.kind(it) == ElementKind::BindingConnector)
            .filter(|&it| model.flag(it, "isImplied"))
            .collect()
    };
    let value_of = |feature: ElementId| -> ElementId {
        model
            .owned(feature)
            .iter()
            .find(|&&it| model.kind(it) == ElementKind::FeatureValue)
            .and_then(|&it| model.maybe(it, "value").and_then(Value::as_id))
            .expect("it has a value")
    };
    let steps = |chain: ElementId| -> Vec<String> {
        model
            .chaining_feature(chain)
            .iter()
            .map(|&step| ws.qualified_name_of(step))
            .collect()
    };

    // `checkFeatureFeatureMembershipTypeFeaturing`: a feature is featured
    // by the type that owns it, and its value and its multiplicity where
    // it is -- `checkExpressionTypeFeaturing`, `checkMultiplicityType
    // Featuring`, `checkMultiplicityRangeExpressionTypeFeaturing`
    let f = at(ws, "K::C::f");
    assert_eq!(featured_by(f), ["K::C"]);
    assert_eq!(featured_by(value_of(f)), ["K::C"]);
    let range = model
        .maybe(at(ws, "K::C::many"), "multiplicity")
        .and_then(Value::as_id)
        .expect("a range");
    assert_eq!(featured_by(range), ["K::C"]);
    for &bound in model.owned(range) {
        if model.kind(bound).is_a(ElementKind::Expression) {
            assert_eq!(featured_by(bound), ["K::C"]);
        }
    }

    // ... and one that varies by a feature of that type which redefines
    // `snapshots`, stood up under the featuring that names it
    let g = at(ws, "K::C::g");
    let [snapshots] = featuring(g)[..] else {
        panic!("one featuring type");
    };
    assert_eq!(model.name(snapshots), Some("C_snapshots"));
    assert_eq!(
        model.owner(snapshots).map(|it| model.kind(it)),
        Some(ElementKind::TypeFeaturing)
    );
    let redefined: Vec<String> = model
        .owned(snapshots)
        .iter()
        .filter_map(|&it| model.maybe(it, "redefinedFeature").and_then(Value::as_id))
        .map(|it| ws.qualified_name_of(it))
        .collect();
    assert_eq!(redefined, ["Occurrences::Occurrence::snapshots"]);
    let of: Vec<String> = model
        .owned(snapshots)
        .iter()
        .flat_map(|&it| model.featuring_type(it).to_vec())
        .map(|it| ws.qualified_name_of(it))
        .collect();
    assert_eq!(of, ["K::C"]);

    // `checkFeatureValueBindingConnector`: the feature is bound to what
    // its value comes to, reached through the value; the binding is one
    // of the `selfLinks`, its ends the two of that, and it is featured
    // where the feature is
    let [binding] = bindings(f)[..] else {
        panic!("one binding");
    };
    let related = model.related_feature(binding);
    assert_eq!(related.len(), 2);
    assert_eq!(model.chaining_feature(related[0])[0], value_of(f));
    assert_eq!(related[1], f);
    assert_eq!(implied(ws, binding), [subsets("Links::selfLinks")]);
    assert_eq!(featured_by(binding), ["K::C"]);
    let ends: Vec<ElementId> = model
        .owned(binding)
        .iter()
        .copied()
        .filter(|&it| model.flag(it, "isEnd"))
        .collect();
    assert_eq!(
        ends.iter().map(|&end| implied(ws, end)).collect::<Vec<_>>(),
        [
            [redefines("Links::selfLinks::thisThing")],
            [redefines("Links::selfLinks::sameThing")],
        ]
    );
    for &end in &ends {
        assert_eq!(featuring(end), [binding]);
    }
    // an initial value binds at the start of whatever has the feature
    let [starts] = bindings(g)[..] else {
        panic!("one binding");
    };
    let [at_the_start] = featuring(starts)[..] else {
        panic!("one featuring type");
    };
    assert_eq!(
        steps(at_the_start),
        ["Base::things::that", "Occurrences::Occurrence::startShot"]
    );
    // and a default binds nothing: "not isDefault implies ..."
    assert!(bindings(at(ws, "K::C::h")).is_empty());

    // `checkFeatureReferenceExpressionBindingConnector`: what a reference
    // comes to is what it refers to, said where both are features
    let reference = value_of(at(ws, "K::C::i"));
    let [refers] = bindings(reference)[..] else {
        panic!("one binding");
    };
    assert_eq!(model.related_feature(refers)[0], f);
    assert_eq!(featured_by(refers), ["K::C"]);

    // `checkInvocationExpressionSpecialization`, of an operator: typed
    // by the function its symbol names
    let sum = implied(ws, value_of(at(ws, "K::C::j")));
    assert!(
        sum.contains(&(ElementKind::FeatureTyping, "DataFunctions::+".to_string())),
        "{sum:?}"
    );

    // `checkFeatureCrossingSpecialization` and `checkFeatureOwnedCross
    // FeatureTypeFeaturing`: the `[0..1]` before an end is its cross
    // feature, reached from the other end and featured by that end's type
    let a = at(ws, "K::X::a");
    let cross = sysml_model::owned_cross_feature(model, a).expect("a cross feature");
    let crossed: Vec<Vec<String>> = model
        .owned(a)
        .iter()
        .filter(|&&it| model.kind(it) == ElementKind::CrossSubsetting)
        .filter(|&&it| model.flag(it, "isImplied"))
        .filter_map(|&it| model.crossed_feature(it))
        .map(steps)
        .collect();
    assert_eq!(crossed.len(), 1);
    assert_eq!(crossed[0][0], "K::X::b");
    assert_eq!(
        model.chaining_feature(
            model
                .owned(a)
                .iter()
                .find(|&&it| model.kind(it) == ElementKind::CrossSubsetting)
                .and_then(|&it| model.crossed_feature(it))
                .expect("crossed")
        )[1],
        cross
    );
    assert_eq!(featured_by(cross), ["K::C"]);
}

/// What is written does not depend on which declaration came first:
/// `part b : B;` reaches what `B` reaches only once `B` holds its own
/// implied base, and is asked after that whichever was written first.
#[test]
fn the_pass_reads_no_order() {
    let written = |source: &str| {
        let mut ws = Workspace::new();
        ws.load_dir(&sysml_corpus::library())
            .expect("the library loads");
        ws.add_file("o.sysml", source);
        ws.resolve_all();
        ws.materialize_implied();
        implied(&ws, at(&ws, "O::A::b"))
    };
    let used_first = written("package O { part def A { part b : B; } part def B; }");
    let declared_first = written("package O { part def B; part def A { part b : B; } }");
    assert_eq!(used_first, declared_first);
    assert_eq!(used_first, [subsets("Items::Item::subparts")]);
}

const INVOKED: &str = "package N {
    calc def F { in a; return r; }
    part def Q { attribute n; }
    part q : Q;
    case def A { objective o; }
    case def B :> A;
    case def C :> B { objective o2; }
    analysis def AN { subject ns; objective no; }
    action def D {
        action a; decide d;
        first d if true then a;
        action loops { for i in (1, 2) { } }
    }
    state def S { state s1; state s2; transition t first s1 then s2; }
    action def Act;
    part def V { part x; attribute y; snapshot part z; }
    attribute fx = F(3);
    attribute qn = q.n;
    attribute lf = q.metadata;
    attribute one = 1;
    attribute acted = Act();
}
";

/// What an expression, a transition, a loop and an objective specialize
/// and bind, as the library's own files with the implied relationships
/// written into them have it.
#[test]
fn what_is_invoked_chained_and_stood_for_is_written_as_the_standard_states_it() {
    let mut ws = Workspace::new();
    ws.load_dir(&sysml_corpus::library())
        .expect("the library loads");
    ws.add_file("n.sysml", INVOKED);
    ws.resolve_all();
    assert!(ws.unresolved().is_empty(), "{:?}", ws.unresolved());
    ws.materialize_implied();
    let ws = &ws;
    let model = ws.model();
    let named = |of: ElementId| {
        let name = ws.qualified_name_of(of);
        name.rsplit_once("::")
            .map_or(name.clone(), |(_, last)| last.to_string())
    };
    let value_of = |path: &str| -> ElementId {
        model
            .owned(at(ws, path))
            .iter()
            .find(|&&it| model.kind(it) == ElementKind::FeatureValue)
            .and_then(|&it| model.maybe(it, "value").and_then(Value::as_id))
            .expect("it has a value")
    };
    let directed = |of: ElementId, way: &'static str| -> ElementId {
        let found = model
            .owned(of)
            .iter()
            .copied()
            .find(|&it| model.maybe(it, "direction") == Some(&Value::EnumLit(way)));
        found.expect("a parameter")
    };
    // the chains a feature's implied subsettings name
    let chains = |of: ElementId| -> Vec<Vec<ElementId>> {
        model
            .owned(of)
            .iter()
            .filter(|&&it| model.flag(it, "isImplied"))
            .filter_map(|&it| model.maybe(it, "subsettedFeature").and_then(Value::as_id))
            .map(|it| model.chaining_feature(it).to_vec())
            .filter(|steps| !steps.is_empty())
            .collect()
    };
    // what each binding the standard implies relates
    let bound = |of: ElementId| -> Vec<Vec<ElementId>> {
        model
            .owned(of)
            .iter()
            .filter(|&&it| model.kind(it) == ElementKind::BindingConnector)
            .filter(|&&it| model.flag(it, "isImplied"))
            .map(|&it| model.related_feature(it).to_vec())
            .collect()
    };

    // `checkInvocationExpressionSpecialization`: "specializes(
    // instantiatedType)"
    let invocation = value_of("N::fx");
    assert!(implied(ws, invocation).contains(&(ElementKind::FeatureTyping, "N::F".to_string())));
    // and `...BehaviorBindingConnector` of what is no function
    let acted = value_of("N::acted");
    assert_eq!(bound(acted), [[acted, directed(acted, "out")]]);
    assert_eq!(bound(invocation), Vec::<Vec<ElementId>>::new());

    // `checkFeatureChainExpressionTargetRedefinition`, `...SourceTarget
    // Redefinition` and `...ResultSpecialization`
    let chain = value_of("N::qn");
    let source = directed(chain, "in");
    let target = model
        .owned(source)
        .iter()
        .copied()
        .find(|&it| model.kind(it) == ElementKind::Feature)
        .expect("the source has a target");
    assert_eq!(
        implied(ws, target),
        [
            redefines("ControlFunctions::.::source::target"),
            redefines("N::Q::n")
        ]
    );
    assert_eq!(chains(directed(chain, "out")), [[source, target]]);

    // `checkFeatureValuationSpecialization`, of a literal as of
    // anything else, though it inherits the result it has
    for path in ["N::one", "N::fx", "N::qn"] {
        let chains = chains(at(ws, path));
        assert!(
            matches!(&chains[..], [steps] if steps[0] == value_of(path) && steps.len() == 2),
            "{path}"
        );
    }

    // what a metadata access comes to is typed by nothing it names: it
    // owns no result (`MetadataAccessExpression = ElementReferenceMember
    // '.' 'metadata'` writes no `EmptyResultMember`) and comes to the one
    // `Performances::MetadataAccessEvaluation` has
    let access = value_of("N::lf");
    assert!(model
        .owned(access)
        .iter()
        .all(|&it| model.maybe(it, "direction").is_none()));
    assert!(implied(ws, access).contains(&subsets("Performances::metadataAccessEvaluations")));

    // `checkRequirementUsageObjectiveRedefinition`: the objective each
    // case has, the one it inherits where it declares none
    assert_eq!(implied(ws, at(ws, "N::C::o2"))[0], redefines("N::A::o"));
    assert_eq!(
        implied(ws, at(ws, "N::AN::no"))[0],
        redefines("Cases::Case::obj")
    );

    // `checkForLoopActionUsageVarRedefinition`
    let variable = model
        .ids()
        .find(|&it| {
            model.name(it) == Some("i") && ws.qualified_name_of(it).starts_with("N::D::loops")
        })
        .expect("the loop has a variable");
    assert!(implied(ws, variable).contains(&redefines("Actions::ForLoopAction::var")));

    // `checkFeatureFeatureMembershipTypeFeaturing`: what may vary over
    // time -- `mayTimeVary`, which no keyword says -- is a feature of the
    // snapshots of what owns it
    let featured = |path: &str| -> Vec<ElementId> {
        model
            .owned(at(ws, path))
            .iter()
            .filter(|&&it| model.kind(it) == ElementKind::TypeFeaturing)
            .flat_map(|&it| model.featuring_type(it).to_vec())
            .collect()
    };
    for path in ["N::V::x", "N::V::y"] {
        let [snapshots] = featured(path)[..] else {
            panic!("featured by one thing");
        };
        assert_eq!(model.name(snapshots), Some("V_snapshots"));
    }
    assert_eq!(featured("N::V::z"), [at(ws, "N::V")]);

    // `checkTransitionUsageSuccessionBindingConnector` and `...Source
    // BindingConnector`, and the parameter of one in an action stands
    // for no state transition's
    for (holder, stands_for) in [
        ("N::D", "Actions::TransitionAction::transitionLinkSource"),
        (
            "N::S",
            "States::StateTransitionAction::transitionLinkSource",
        ),
    ] {
        let transition = model
            .owned(at(ws, holder))
            .iter()
            .copied()
            .find(|&it| model.kind(it) == ElementKind::TransitionUsage)
            .expect("a transition");
        let handed = directed(transition, "in");
        assert_eq!(implied(ws, handed)[0], redefines(stands_for));
        let [link, from] = &bound(transition)[..] else {
            panic!("{holder}: two bindings");
        };
        assert_eq!(model.kind(link[0]), ElementKind::SuccessionAsUsage);
        assert_eq!(named(link[1]), "transitionLink");
        assert_eq!(from[1], handed);
    }
}
