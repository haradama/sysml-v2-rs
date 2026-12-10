//! What a statement owns, and in what order, as the grammar writes it.
//!
//! Each of these parsed, resolved every name it wrote and passed every
//! constraint, with a model that held something other than the text: a
//! satisfaction that referred to no requirement, a connector running the
//! wrong way, an effect that had forgotten what it does. The corpus
//! cannot show any of it -- a model is not wrong for being read
//! differently -- so each is held here against the production it is an
//! instance of.

use sysml_model::{ElementId, ElementKind, Role, Value};
use sysml_semantics::Workspace;

fn resolved(name: &str, text: &str) -> Workspace {
    let mut ws = Workspace::default();
    ws.add_file(name, text);
    ws.resolve_all();
    assert!(ws.unresolved().is_empty(), "{:?}", ws.unresolved());
    ws
}

fn named(ws: &Workspace, name: &str) -> ElementId {
    ws.named_elements()
        .find(|(_, declared)| *declared == name)
        .map(|(id, _)| id)
        .unwrap_or_else(|| panic!("nothing is called `{name}`"))
}

/// The one element of exactly `kind` anywhere in the model.
fn the(ws: &Workspace, kind: ElementKind) -> ElementId {
    let model = ws.model();
    let mut found = model.ids().filter(|&id| model.kind(id) == kind);
    let one = found.next().unwrap_or_else(|| panic!("no {kind:?}"));
    assert!(found.next().is_none(), "more than one {kind:?}");
    one
}

/// The children of `owner` that are of exactly `kind`.
fn owned(ws: &Workspace, owner: ElementId, kind: ElementKind) -> Vec<ElementId> {
    let model = ws.model();
    model
        .owned(owner)
        .iter()
        .copied()
        .filter(|&child| model.kind(child) == kind)
        .collect()
}

/// What a relationship of `kind` owned by `owner` names under `property`.
fn names(ws: &Workspace, owner: ElementId, kind: ElementKind, property: &str) -> Vec<String> {
    let model = ws.model();
    owned(ws, owner, kind)
        .into_iter()
        .filter_map(|it| model.get(it, property).and_then(Value::as_id))
        .map(|it| model.name(it).unwrap_or("?").to_string())
        .collect()
}

/// The ends of a connector, each with the name it declares and the name
/// of what it refers to.
fn ends(ws: &Workspace, connector: ElementId) -> Vec<(Option<String>, Vec<String>)> {
    let model = ws.model();
    model
        .owned(connector)
        .iter()
        .copied()
        .filter(|&it| model.flag(it, "isEnd"))
        .map(|end| {
            (
                model.name(end).map(str::to_string),
                names(
                    ws,
                    end,
                    ElementKind::ReferenceSubsetting,
                    "referencedFeature",
                ),
            )
        })
        .collect()
}

fn related(ws: &Workspace, connector: ElementId) -> Vec<&str> {
    let model = ws.model();
    model
        .get(connector, "relatedFeature")
        .and_then(Value::as_ids)
        .unwrap_or_default()
        .iter()
        .map(|&it| model.name(it).unwrap_or("?"))
        .collect()
}

/// `SatisfyRequirementUsage = ... ( ownedRelationship +=
/// OwnedReferenceSubsetting ... ) ... ( 'by' ownedRelationship +=
/// SatisfactionSubjectMember )?`: the requirement is referred to, and
/// what satisfies it is the value its subject is bound to.
#[test]
fn a_satisfaction_refers_to_its_requirement_and_binds_its_subject() {
    let ws = resolved(
        "m.sysml",
        "package P {\n\
         \trequirement def R;\n\
         \tpart def V;\n\
         \tpart ctx {\n\
         \t\trequirement spec : R;\n\
         \t\tpart v : V;\n\
         \t\tsatisfy spec by v;\n\
         \t}\n\
         }\n",
    );
    let model = ws.model();
    let satisfy = the(&ws, ElementKind::SatisfyRequirementUsage);
    assert_eq!(
        names(
            &ws,
            satisfy,
            ElementKind::ReferenceSubsetting,
            "referencedFeature"
        ),
        ["spec"]
    );
    // `SatisfactionSubjectMember : SubjectMembership =
    // ownedRelatedElement += SatisfactionParameter`
    let subject = owned(&ws, satisfy, ElementKind::ReferenceUsage);
    let [subject] = subject[..] else {
        panic!("one subject, not {subject:?}");
    };
    assert_eq!(model.member_role(subject), Some(Role::Subject));
    // `SatisfactionParameter : ReferenceUsage = ownedRelationship +=
    // SatisfactionFeatureValue`, whose value is a
    // `FeatureReferenceExpression` naming `v` through a membership
    let value = owned(&ws, subject, ElementKind::FeatureValue)[0];
    let reference = model.get(value, "value").and_then(Value::as_id).unwrap();
    assert_eq!(
        model.kind(reference),
        ElementKind::FeatureReferenceExpression
    );
    assert_eq!(
        names(&ws, reference, ElementKind::Membership, "memberElement"),
        ["v"]
    );
    // and what a reader asks for is still where it looks
    for (property, expected) in [("satisfiedRequirement", "spec"), ("satisfyingFeature", "v")] {
        let target = model.get(satisfy, property).and_then(Value::as_id).unwrap();
        assert_eq!(model.name(target), Some(expected), "{property}");
    }
}

/// With no `by`, there is no subject member to own; and resolving again
/// makes nothing a second time.
#[test]
fn a_satisfaction_resolved_again_owns_what_it_owned() {
    let mut ws = resolved(
        "m.sysml",
        "package P {\n\
         \trequirement r;\n\
         \tpart p { satisfy r; }\n\
         \tpart q { satisfy r by q; }\n\
         }\n",
    );
    let count = ws.model().len();
    let satisfactions: Vec<ElementId> = ws
        .model()
        .ids()
        .filter(|&id| ws.model().kind(id) == ElementKind::SatisfyRequirementUsage)
        .collect();
    assert_eq!(
        owned(&ws, satisfactions[0], ElementKind::ReferenceUsage),
        []
    );
    assert_eq!(
        owned(&ws, satisfactions[1], ElementKind::ReferenceUsage).len(),
        1
    );
    ws.resolve_all();
    assert_eq!(ws.model().len(), count);
    assert_eq!(
        owned(&ws, satisfactions[1], ElementKind::ReferenceSubsetting).len(),
        1
    );
}

/// `satisfy requirement conformance by that;` declares its requirement:
/// the one name it writes is what satisfies it, and is not a
/// requirement being referred to.
#[test]
fn a_satisfaction_that_declares_its_requirement_refers_to_none() {
    let ws = resolved(
        "m.sysml",
        "part def P {\n\tsatisfy requirement conformance by that;\n}\n",
    );
    let satisfy = the(&ws, ElementKind::SatisfyRequirementUsage);
    assert_eq!(owned(&ws, satisfy, ElementKind::ReferenceSubsetting), []);
    assert_eq!(owned(&ws, satisfy, ElementKind::ReferenceUsage).len(), 1);
}

/// `RequirementVerificationUsage : RequirementUsage = ownedRelationship
/// += OwnedReferenceSubsetting ...`.
#[test]
fn a_verification_refers_to_the_requirement_it_verifies() {
    let ws = resolved(
        "m.sysml",
        "package P {\n\
         \trequirement r1;\n\
         \tverification def V { objective { verify r1; } }\n\
         }\n",
    );
    let model = ws.model();
    let verify = model
        .ids()
        .find(|&id| model.member_role(id) == Some(Role::Verify))
        .expect("the verification");
    assert_eq!(
        names(
            &ws,
            verify,
            ElementKind::ReferenceSubsetting,
            "referencedFeature"
        ),
        ["r1"]
    );
    let verified = model
        .get(named(&ws, "V"), "verifiedRequirement")
        .and_then(Value::as_ids)
        .unwrap();
    assert_eq!(verified, [named(&ws, "r1")]);
    // one name, looked up once: a rename has one place to rewrite
    assert_eq!(ws.references_to(named(&ws, "r1")).count(), 1);
}

/// `BinaryConnectorPart = ownedRelationship += ConnectorEndMember 'to'
/// ownedRelationship += ConnectorEndMember`: the end written first is
/// the first the connector owns, whichever of them declares a name.
#[test]
fn the_ends_of_a_connector_stand_in_the_order_they_are_written() {
    let ws = resolved(
        "m.sysml",
        "package P {\n\
         \tport def PD;\n\
         \tpart def Q {\n\
         \t\tpart a; part b; port pa : PD; port pb : PD;\n\
         \t\tconnect a to x ::> b;\n\
         \t\tinterface pa to z ::> pb;\n\
         \t\tallocate a to w ::> b;\n\
         \t\tbind a = y ::> b;\n\
         \t\tconnection c connect m ::> a to b;\n\
         \t}\n\
         }\n",
    );
    let first = |name: &str| (None, vec![name.to_string()]);
    let second = |declared: &str, name: &str| (Some(declared.to_string()), vec![name.to_string()]);
    for (kind, from, declared, to) in [
        (ElementKind::ConnectionUsage, "a", "x", "b"),
        (ElementKind::InterfaceUsage, "pa", "z", "pb"),
        (ElementKind::AllocationUsage, "a", "w", "b"),
        (ElementKind::BindingConnectorAsUsage, "a", "y", "b"),
    ] {
        let connector = ws
            .model()
            .ids()
            .find(|&id| ws.model().kind(id) == kind && ws.model().name(id).is_none())
            .unwrap_or_else(|| panic!("no {kind:?}"));
        assert_eq!(
            ends(&ws, connector),
            [first(from), second(declared, to)],
            "{kind:?}"
        );
        assert_eq!(related(&ws, connector), [from, to], "{kind:?}");
    }
    // and the other way about, which was always right
    let c = named(&ws, "c");
    assert_eq!(ends(&ws, c), [second("m", "a"), first("b")]);
    assert_eq!(related(&ws, c), ["a", "b"]);
}

/// `SuccessionAsUsage = ... 'first' s 'then' ownedRelationship +=
/// ConnectorEndMember`: an end declared after `then` is the succession's
/// second end, and no member of the body the succession is written in.
#[test]
fn an_end_declared_after_then_is_the_successions_own() {
    let ws = resolved(
        "m.sysml",
        "action def A {\n\
         \taction a1; action a2;\n\
         \tfirst a1 then q ::> a2;\n\
         }\n\
         action def B {\n\
         \taction a3; action a2;\n\
         \tthen r ::> a3;\n\
         }\n",
    );
    let model = ws.model();
    let one = owned(&ws, named(&ws, "A"), ElementKind::SuccessionAsUsage)[0];
    let two = owned(&ws, named(&ws, "B"), ElementKind::SuccessionAsUsage)[0];
    assert_eq!(model.owner(named(&ws, "q")), Some(one));
    assert_eq!(
        ends(&ws, one),
        [
            (None, vec!["a1".to_string()]),
            (Some("q".to_string()), vec!["a2".to_string()])
        ]
    );
    assert_eq!(related(&ws, one), ["a1", "a2"]);
    // the shorthand runs from the occurrence written before it
    assert_eq!(model.owner(named(&ws, "r")), Some(two));
    assert_eq!(related(&ws, two), ["a2", "a3"]);
}

/// `InterfaceEnd : PortUsage` and `DefaultInterfaceEnd : PortUsage =
/// isEnd ?= 'end' Usage`: what an interface connects is ports, whether
/// or not the end says `port`.
#[test]
fn the_ends_of_an_interface_are_ports() {
    let ws = resolved(
        "m.sysml",
        "package P {\n\
         \tport def PD;\n\
         \tinterface def I { end p : PD; end [1] r : PD; }\n\
         \tpart def Q {\n\
         \t\tport pa : PD; port pb : PD; part a; part b;\n\
         \t\tinterface i : I connect pa to z ::> pb;\n\
         \t\tconnect a to b;\n\
         \t}\n\
         }\n",
    );
    let model = ws.model();
    for end in ["p", "r", "z"] {
        assert_eq!(model.kind(named(&ws, end)), ElementKind::PortUsage, "{end}");
    }
    let kinds = |connector: ElementId| -> Vec<ElementKind> {
        model
            .owned(connector)
            .iter()
            .filter(|&&it| model.flag(it, "isEnd"))
            .map(|&it| model.kind(it))
            .collect()
    };
    assert_eq!(
        kinds(named(&ws, "i")),
        [ElementKind::PortUsage, ElementKind::PortUsage]
    );
    // every other connector part writes `ConnectorEnd : ReferenceUsage`
    assert_eq!(
        kinds(the(&ws, ElementKind::ConnectionUsage)),
        [ElementKind::ReferenceUsage, ElementKind::ReferenceUsage]
    );
    // an end is not composite, declared or only named
    for end in model.ids().filter(|&it| model.flag(it, "isEnd")) {
        assert_eq!(model.get(end, "isComposite"), Some(&Value::Bool(false)));
    }
}

/// `EffectBehaviorUsage : ActionUsage = EmptyActionUsage |
/// TransitionPerformActionUsage | ... |
/// TransitionAssignmentActionUsage`: an effect that names an action
/// refers to it, and one that assigns keeps what it assigns and to what.
#[test]
fn the_effect_of_a_transition_keeps_what_it_names() {
    let ws = resolved(
        "m.sysml",
        "state def S {\n\
         \tattribute t : ScalarValues::Integer;\n\
         \tattribute u : ScalarValues::Integer;\n\
         \taction action1;\n\
         \tstate a; state b;\n\
         \ttransition t1 first a do action1 then b;\n\
         \ttransition t2 first b do assign t := u then a;\n\
         }\n\
         package ScalarValues { attribute def Integer; }\n",
    );
    let model = ws.model();
    let effect = |transition: &str| {
        model
            .get(named(&ws, transition), "effectAction")
            .and_then(Value::as_ids)
            .expect("an effect")[0]
    };
    // `TransitionPerformActionUsage : PerformActionUsage =
    // PerformActionUsageDeclaration`
    assert_eq!(
        names(
            &ws,
            effect("t1"),
            ElementKind::ReferenceSubsetting,
            "referencedFeature"
        ),
        ["action1"]
    );
    // `TransitionAssignmentActionUsage : AssignmentActionUsage`
    let assignment = effect("t2");
    assert_eq!(model.kind(assignment), ElementKind::AssignmentActionUsage);
    assert_eq!(
        names(&ws, assignment, ElementKind::Membership, "memberElement"),
        ["t"]
    );
    // the value is the assignment's second argument, not a value of the
    // transition, and each name in the statement is looked up once
    assert_eq!(owned(&ws, named(&ws, "t2"), ElementKind::FeatureValue), []);
    let arguments = owned(&ws, assignment, ElementKind::ReferenceUsage);
    assert_eq!(arguments.len(), 2);
    assert_eq!(owned(&ws, arguments[1], ElementKind::FeatureValue).len(), 1);
    for name in ["action1", "t", "u"] {
        assert_eq!(ws.references_to(named(&ws, name)).count(), 1, "{name}");
    }
}

/// A name that an effect writes and nothing declares is reported, as
/// `perform nope;` is.
#[test]
fn an_effect_that_names_nothing_is_reported() {
    let mut ws = Workspace::default();
    ws.add_file(
        "m.sysml",
        "state def S {\n\
         \tstate a; state b;\n\
         \ttransition first a do nope then b;\n\
         \ttransition first b do assign nowhere := 1 then a;\n\
         }\n",
    );
    ws.resolve_all();
    let missed: Vec<&str> = ws.unresolved().iter().map(|it| it.name.as_str()).collect();
    assert_eq!(missed, ["nope", "nowhere"]);
}

/// `validateTypeUnioningTypesNotSelf` -- "a Type cannot be one of its
/// own unioningTypes" -- and its three siblings are about a name that
/// resolved to the declaration it is written on, so that name has to
/// resolve for any of them to be asked. A type that names itself as
/// what it specializes names nothing, as before.
#[test]
fn a_declaration_that_names_itself_is_told_so_by_the_constraint_about_it() {
    let mut ws = Workspace::default();
    let file = ws.add_file(
        "m.kerml",
        "package K {\n\
         \tclass C { feature g; }\n\
         \tclass U unions K::U, C;\n\
         \tclass I intersects I, C;\n\
         \tclass D differences D, C;\n\
         \tfeature ch : C chains ch.g;\n\
         }\n",
    );
    ws.resolve_all();
    assert!(ws.unresolved().is_empty(), "{:?}", ws.unresolved());
    // each is in the model as what was written
    for (name, kind, property) in [
        ("U", ElementKind::Unioning, "unioningType"),
        ("I", ElementKind::Intersecting, "intersectingType"),
        ("D", ElementKind::Differencing, "differencingType"),
        ("ch", ElementKind::FeatureChaining, "chainingFeature"),
    ] {
        let declared = named(&ws, name);
        assert_eq!(
            names(&ws, declared, kind, property)[0],
            name,
            "{kind:?} of {name}"
        );
        // and nothing is its own supertype for a walk to go round on
        assert!(!ws.supertypes(declared).contains(&declared));
    }
    // against the library, which a constraint needs to be asked at all
    let library = sysml_corpus::library();
    ws.load_dir(&library).expect("the library loads");
    ws.resolve_all();
    let fired: Vec<(&str, &str)> = ws
        .check_rules(&[file])
        .violations
        .iter()
        .map(|it| (it.rule, ws.model().name(it.element).unwrap_or("?")))
        .collect();
    assert_eq!(
        fired,
        [
            ("validateTypeDifferencingTypesNotSelf", "D"),
            ("validateTypeUnioningTypesNotSelf", "U"),
            ("validateTypeIntersectingTypesNotSelf", "I"),
            ("validateFeatureChainingFeaturesNotSelf", "ch"),
        ]
    );
}
