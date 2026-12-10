//! Text the grammar reads one way and this parser once read another,
//! saying nothing: the declaration parsed, every name it still looked
//! up resolved, and the model was short a relationship or held a
//! different element.
//!
//! None of it is in the published corpus in a form that shows, which is
//! how it went unnoticed -- the corpus proves that what is written there
//! parses, not that what parses means what was written.

use sysml_model::{ElementId, ElementKind};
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

/// How many of `kind` the element owns.
fn owns(ws: &Workspace, element: ElementId, kind: ElementKind) -> usize {
    let model = ws.model();
    model
        .owned(element)
        .iter()
        .filter(|&&child| model.kind(child) == kind)
        .count()
}

/// The members of `owner` that are of exactly `kind`.
fn members(ws: &Workspace, owner: &str, kind: ElementKind) -> Vec<ElementId> {
    let model = ws.model();
    model
        .owned(named(ws, owner))
        .iter()
        .copied()
        .filter(|&child| model.kind(child) == kind)
        .collect()
}

/// `FeatureSpecialization+`: each clause holds a list, and a clause
/// written with a symbol after a list does not end the list one short.
#[test]
fn a_list_keeps_its_last_item_when_another_clause_follows() {
    let ws = resolved(
        "m.sysml",
        "package P {\n\
         \tpart def A; part def B;\n\
         \tpart h; part k; part m; part n;\n\
         \tpart t3 : A, B :> h, k;\n\
         \tpart t5 :> h, k :>> m, n;\n\
         }\n",
    );
    let t3 = named(&ws, "t3");
    assert_eq!(owns(&ws, t3, ElementKind::FeatureTyping), 2);
    assert_eq!(owns(&ws, t3, ElementKind::Subsetting), 2);
    let t5 = named(&ws, "t5");
    assert_eq!(owns(&ws, t5, ElementKind::Subsetting), 2);
    assert_eq!(owns(&ws, t5, ElementKind::Redefinition), 2);
}

/// ... and inside a parameter list the comma is still the list's own.
#[test]
fn a_comma_between_parameters_begins_the_next_one() {
    let ws = resolved(
        "m.sysml",
        "package P {\n\
         \tpart def A; part def B;\n\
         \tconnection def C { end a : A; end b : B; }\n\
         \tpart x : A; part y : B;\n\
         \tconnection c : C connect (a ::> x, b ::> y);\n\
         }\n",
    );
    let c = named(&ws, "c");
    assert_eq!(owns(&ws, c, ElementKind::ReferenceUsage), 2);
}

/// `CROSSES = '=>' | 'crosses'`: the symbol declares what the word
/// does, and the feature that writes it keeps its name.
#[test]
fn the_arrow_crosses_as_the_word_does() {
    let ws = resolved(
        "m.kerml",
        "package K {\n\
         \tclass A { feature y; }\n\
         \tfeature word crosses A::y;\n\
         \tfeature arrow => A::y;\n\
         }\n",
    );
    for name in ["word", "arrow"] {
        assert_eq!(
            owns(&ws, named(&ws, name), ElementKind::CrossSubsetting),
            1,
            "{name}"
        );
    }
}

/// `ConnectionUsage = OccurrenceUsagePrefix ( ... | 'connect'
/// ConnectorPart )`, and the same for a binding, an allocation and a
/// succession: the prefix is said of the connector, which is still one.
#[test]
fn a_prefixed_connector_is_still_a_connector() {
    let ws = resolved(
        "m.sysml",
        "package Q {\n\
         \tpart def P {\n\
         \t\tpart a; part c;\n\
         \t\tabstract connect a to c;\n\
         \t\tabstract bind a = c;\n\
         \t\tabstract allocate a to c;\n\
         \t\tabstract first a then c;\n\
         \t}\n\
         }\n",
    );
    for kind in [
        ElementKind::ConnectionUsage,
        ElementKind::BindingConnectorAsUsage,
        ElementKind::AllocationUsage,
        ElementKind::SuccessionAsUsage,
    ] {
        let [connector] = members(&ws, "P", kind)[..] else {
            panic!("no {kind:?} in P");
        };
        assert!(ws.model().flag(connector, "isAbstract"), "{kind:?}");
        // one end for each of the two it relates
        let ends = ws
            .model()
            .owned(connector)
            .iter()
            .filter(|&&end| ws.model().flag(end, "isEnd"))
            .count();
        assert_eq!(ends, 2, "{kind:?}");
    }
}

/// `PerformActionUsage = OccurrenceUsagePrefix 'perform' (
/// OwnedReferenceSubsetting ... )` and its kin: what a prefixed one
/// names is what it adapts, and `not` still negates.
#[test]
fn a_prefixed_reference_still_refers() {
    let ws = resolved(
        "m.sysml",
        "package Q {\n\
         \tindividual occurrence def O;\n\
         \tpart def P {\n\
         \t\taction z; state st; constraint k; occurrence o : O; use case uc;\n\
         \t\tref perform z;\n\
         \t\tabstract exhibit st;\n\
         \t\tabstract assert not k;\n\
         \t\tabstract include uc;\n\
         \t\tindividual event o;\n\
         \t}\n\
         }\n",
    );
    for kind in [
        ElementKind::PerformActionUsage,
        ElementKind::ExhibitStateUsage,
        ElementKind::AssertConstraintUsage,
        ElementKind::IncludeUseCaseUsage,
        ElementKind::EventOccurrenceUsage,
    ] {
        let [usage] = members(&ws, "P", kind)[..] else {
            panic!("no {kind:?} in P");
        };
        assert_eq!(
            owns(&ws, usage, ElementKind::ReferenceSubsetting),
            1,
            "{kind:?}"
        );
    }
    let [assertion] = members(&ws, "P", ElementKind::AssertConstraintUsage)[..] else {
        unreachable!()
    };
    assert!(ws.model().flag(assertion, "isNegated"));
    let [event] = members(&ws, "P", ElementKind::EventOccurrenceUsage)[..] else {
        unreachable!()
    };
    assert!(ws.model().flag(event, "isIndividual"));
}

/// `ActionNodePrefix = OccurrenceUsagePrefix ActionNodeUsageDeclaration?`
/// and `ControlNodePrefix`: the node after the prefix is the node.
#[test]
fn a_prefixed_node_is_the_node_it_says() {
    let ws = resolved(
        "m.sysml",
        "package Q {\n\
         \taction def A {\n\
         \t\tabstract if true { }\n\
         \t\tabstract while true { }\n\
         \t\tabstract merge m;\n\
         \t\tabstract decide d;\n\
         \t\tsnapshot fork f;\n\
         \t}\n\
         }\n",
    );
    for kind in [
        ElementKind::IfActionUsage,
        ElementKind::WhileLoopActionUsage,
        ElementKind::MergeNode,
        ElementKind::DecisionNode,
        ElementKind::ForkNode,
    ] {
        assert_eq!(members(&ws, "A", kind).len(), 1, "{kind:?}");
    }
    assert_eq!(ws.model().kind(named(&ws, "m")), ElementKind::MergeNode);
    assert_eq!(ws.model().kind(named(&ws, "f")), ElementKind::ForkNode);
}

/// `( SourceSuccessionMember )? OccurrenceUsageMember`: the prefixes
/// after `then` are the declaration's, and the succession has none.
#[test]
fn what_is_declared_after_then_keeps_its_own_prefixes() {
    let ws = resolved(
        "m.sysml",
        "package Q {\n\
         \tindividual occurrence def D;\n\
         \tpart def P {\n\
         \t\toccurrence a;\n\
         \t\tthen individual d : D;\n\
         \t\tthen ref part q;\n\
         \t\tthen abstract part r;\n\
         \t}\n\
         }\n",
    );
    let model = ws.model();
    assert!(model.flag(named(&ws, "d"), "isIndividual"));
    assert_eq!(
        model.maybe(named(&ws, "q"), "isComposite"),
        Some(&sysml_model::Value::Bool(false))
    );
    assert!(model.flag(named(&ws, "r"), "isAbstract"));
    let successions = members(&ws, "P", ElementKind::SuccessionAsUsage);
    assert_eq!(successions.len(), 3);
    for succession in successions {
        assert!(!model.flag(succession, "isAbstract"));
        assert!(!model.flag(succession, "isIndividual"));
    }
}
