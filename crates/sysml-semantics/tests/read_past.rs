//! What was written and read past: a comment taken for part of a guard,
//! a payload named from the root, a transition taken for a succession.
//! Each left a model that said something else than its text, and said so
//! nowhere.

use sysml_model::{ElementId, ElementKind};
use sysml_semantics::Workspace;

fn resolved(name: &str, text: &str) -> Workspace {
    let mut ws = Workspace::default();
    ws.add_file(name, text);
    ws.resolve_all();
    ws
}

/// The elements of a kind, in the order they are written.
fn all(ws: &Workspace, kind: ElementKind) -> Vec<ElementId> {
    let model = ws.model();
    model.ids().filter(|&it| model.kind(it) == kind).collect()
}

/// The names nothing answers to, as written.
fn missing(ws: &Workspace) -> Vec<&str> {
    ws.unresolved().iter().map(|it| it.name.as_str()).collect()
}

/// A note is no part of a model (KerML 8.2.2): a guard asks the same
/// with one beside it as without.
#[test]
fn a_note_is_no_part_of_a_guard() {
    let shapes = [
        "action def A { decide d; if not g NOTE then b; else c; action b; action c; }",
        "action def A { action b; first b if not g NOTE then c; action c; }",
        "state def A { state s; if NOTE not g then t; state t; }",
        "state def A { state s; state t; transition first s if not g NOTE then t; }",
        "action def A { action b; then if not g NOTE { action c; } }",
    ];
    let kinds = |text: &str| -> Vec<ElementKind> {
        let ws = resolved("g.sysml", &format!("package P {{ attribute g; {text} }}"));
        assert!(ws.unresolved().is_empty(), "{text}: {:?}", missing(&ws));
        let model = ws.model();
        model.ids().map(|it| model.kind(it)).collect()
    };
    for shape in shapes {
        let bare = kinds(&shape.replace("NOTE", ""));
        assert!(
            bare.contains(&ElementKind::OperatorExpression),
            "{shape}: {bare:?}"
        );
        for note in ["// ready?\n", "//* ready? */"] {
            assert_eq!(kinds(&shape.replace("NOTE", note)), bare, "{shape}");
        }
    }
}

/// `QualifiedName = ('$' '::')? ...`: a payload is named from the root as
/// anything else is, and a name that is not there is said to be missing.
#[test]
fn a_payload_is_named_from_the_root() {
    let shapes = [
        "flow of NAME from t.f to e.f;",
        "flow of [2] NAME from t.f to e.f;",
        "message of NAME from t to e;",
        "action a { accept NAME; }",
        "action a { accept [1] NAME; }",
        "state s { state s1; state s2; transition first s1 accept NAME then s2; }",
        "state s { state s1; accept NAME then s2; state s2; }",
    ];
    for shape in shapes {
        let written = |name: &str| {
            let body = shape.replace("NAME", name);
            resolved(
                "p.sysml",
                &format!(
                    "package P {{ item def F; part sys {{
                        part t {{ out item f : F; }} part e {{ in item f : F; }}
                        {body}
                    }} }}"
                ),
            )
        };
        let found = written("$::P::F");
        assert!(found.unresolved().is_empty(), "{shape}");
        let typed = all(&found, ElementKind::FeatureTyping);
        let model = found.model();
        assert_eq!(
            typed
                .iter()
                .filter_map(|&it| model.maybe(it, "type").and_then(|to| to.as_id()))
                .filter(|&to| model.name(to) == Some("F"))
                .count(),
            3,
            "{shape}"
        );
        assert_eq!(missing(&written("$::P::G")), ["$::P::G"], "{shape}");
    }
}

/// `StateBodyItem = ... BehaviorUsageMember TargetTransitionUsageMember*`:
/// the `then` after a state is a transition out of it, as many of them as
/// there are. After an `entry` it is an `EntryTransitionMember`'s
/// succession, and after a step of an action a succession too.
#[test]
fn a_then_after_a_state_is_a_transition() {
    let ws = resolved(
        "s.sysml",
        "state def S {
            entry; then a;
            state a;
                then b;
                then c;
            state b;
            then state c;
                accept X then a;
                then b;
            then d;
            state d { action p; then q; action q; }
            item def X;
         }
         state exhibited { entry action begin; then one; state one; then one; }
         action def A { action x; then y; action y; }",
    );
    assert!(ws.unresolved().is_empty(), "{:?}", missing(&ws));
    let model = ws.model();
    let mut transitions = Vec::new();
    let mut successions = Vec::new();
    for it in all(&ws, ElementKind::SuccessionAsUsage) {
        let ends: Vec<&str> = model
            .maybe(it, "relatedFeature")
            .and_then(|ends| ends.as_ids())
            .expect("a succession relates two")
            .iter()
            .map(|&end| model.name(end).unwrap_or("-"))
            .collect();
        match model.owner(it).map(|owner| model.kind(owner)) {
            Some(ElementKind::TransitionUsage) => transitions.push(ends.join(" ")),
            _ => successions.push(ends.join(" ")),
        }
    }
    assert_eq!(
        transitions,
        ["a b", "a c", "c a", "c b", "c d", "p q", "one one"]
    );
    assert_eq!(successions, ["- a", "b c", "begin one", "x y"]);
}
