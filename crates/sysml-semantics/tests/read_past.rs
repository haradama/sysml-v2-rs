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

/// `TransitionUsage = 'transition' ( UsageDeclaration 'first' )? ...`
/// and `ForkNode = ControlNodePrefix 'fork' UsageDeclaration? ...`: what
/// a statement declares is declared as anything is, a type, what it
/// subsets and what it redefines with it.
#[test]
fn a_statement_declares_what_it_names() {
    let ws = resolved(
        "t.sysml",
        "action def T; item def Go; item sent : Go;
         state def B { state a; state b;
            transition t1 first a accept Go then b;
            transition t2 first a then b; }
         state def D :> B {
            transition n1 :>> t1 first a accept got : Go then b;
            transition :>> t2 first a then b;
            transition n3 : T :> t2 first a then b;
            state c;
                accept :> sent then a;
         }
         action def A {
            action x; first x; then fork f : T; then merge m :> f; }",
    );
    assert!(ws.unresolved().is_empty(), "{:?}", missing(&ws));
    let model = ws.model();
    let name = |it: ElementId| model.effective_name(it).unwrap_or("-");
    let mut said = Vec::new();
    for (kind, from, to) in [
        (ElementKind::FeatureTyping, "typedFeature", "type"),
        (
            ElementKind::Subsetting,
            "subsettingFeature",
            "subsettedFeature",
        ),
        (
            ElementKind::Redefinition,
            "redefiningFeature",
            "redefinedFeature",
        ),
    ] {
        for it in all(&ws, kind) {
            let end = |prop| {
                name(
                    model
                        .maybe(it, prop)
                        .and_then(|it| it.as_id())
                        .expect("set"),
                )
            };
            if !model.flag(it, "isImplied") {
                said.push(format!("{} {kind:?} {}", end(from), end(to)));
            }
        }
    }
    assert_eq!(
        said,
        [
            "sent FeatureTyping Go",
            "- FeatureTyping Go",
            "got FeatureTyping Go",
            "n3 FeatureTyping T",
            "f FeatureTyping T",
            "n3 Subsetting t2",
            "- Subsetting sent",
            "m Subsetting f",
            "n1 Redefinition t1",
            "t2 Redefinition t2",
        ]
    );
    for (text, name) in [
        (
            "state s { state a; transition t : Nope first a then a; }",
            "Nope",
        ),
        (
            "state s { state a; transition t :> nope first a then a; }",
            "nope",
        ),
        (
            "state s { state a; transition :>> nope first a then a; }",
            "nope",
        ),
        ("state s { state a; accept :> nope then a; }", "nope"),
        ("state s { state a; accept x :>> nope then a; }", "nope"),
        ("action a { merge m : Nope; }", "Nope"),
        ("action a { accept :> nope; }", "nope"),
        ("action a { for n :> nope in (1, 2) { } }", "nope"),
    ] {
        assert_eq!(missing(&resolved("m.sysml", text)), [name], "{text}");
    }
}

/// `TypeFeaturing = 'featuring' ( Identification 'of' )? featureOfType =
/// [QualifiedName] 'by' ...`: without an `of` the name is the feature
/// that is featured, and `multiplicity m [n];` counts by what it names.
#[test]
fn a_kerml_statement_names_what_it_relates() {
    let ws = resolved(
        "f.kerml",
        "class D; feature f; feature n; featuring f by D; featuring fn of n by D;
         multiplicity m [n];",
    );
    assert!(ws.unresolved().is_empty(), "{:?}", missing(&ws));
    let model = ws.model();
    let featured: Vec<(Option<&str>, Option<&str>)> = all(&ws, ElementKind::TypeFeaturing)
        .into_iter()
        .filter(|&it| !model.flag(it, "isImplied"))
        .map(|it| {
            let of = model.maybe(it, "featureOfType").and_then(|it| it.as_id());
            (model.name(it), of.and_then(|it| model.name(it)))
        })
        .collect();
    assert_eq!(featured, [(None, Some("f")), (Some("fn"), Some("n"))]);
    for text in [
        "class D; featuring nope by D;",
        "feature f; featuring f by nope;",
        "multiplicity m [nope];",
        "multiplicity m [1..nope];",
    ] {
        assert_eq!(missing(&resolved("f.kerml", text)), ["nope"], "{text}");
    }
}

/// Every part of an alias's name is a reference to what it names, the
/// alias used above its declaration or below it: a rename of `Parts`
/// otherwise leaves the alias naming nothing.
#[test]
fn an_alias_used_before_it_is_declared_names_all_it_is_written_with() {
    let alias = "package Parts { alias Tire for Parts::Wheel; part def Wheel; }";
    let used = "package Car { part t : Parts::Tire; }";
    for text in [format!("{used} {alias}"), format!("{alias} {used}")] {
        let ws = resolved("a.sysml", &text);
        assert!(ws.unresolved().is_empty(), "{:?}", missing(&ws));
        let parts = ws
            .file_roots(0)
            .iter()
            .copied()
            .find(|&it| ws.model().name(it) == Some("Parts"))
            .expect("declared");
        let mut said: Vec<usize> = ws
            .references_to(parts)
            .map(|it| usize::from(it.name_range.start()))
            .collect();
        said.sort_unstable();
        let written: Vec<usize> = text.match_indices("Parts::").map(|(at, _)| at).collect();
        assert_eq!(said, written, "{text}");
    }
}

/// A copy of a workspace resolves what is asked of it as the workspace
/// itself would: what its expressions name is found again, and nothing
/// is said twice.
#[test]
fn a_copy_resolves_again_to_the_same() {
    let mut ws = resolved(
        "c.sysml",
        "package P {
            item def X; part p; attribute a = new X(); calc def F { in n; n }
            attribute b = F(a); attribute c = (b istype F) and a.nope;
            action q { send new X() to p; send new Nope() to p; }
         }",
    );
    let said = |ws: &Workspace| {
        let mut names: Vec<String> = ws
            .references()
            .iter()
            .map(|it| format!("{:?} {}", it.range, ws.qualified_name_of(it.target)))
            .chain(missing(ws).into_iter().map(String::from))
            .collect();
        names.sort();
        (names, ws.model().len())
    };
    let first = said(&ws);
    assert!(first.0.iter().any(|it| it == "Nope"), "{first:?}");
    assert!(ws.is_resolved(0));
    ws.resolve_files(&[0]);
    assert_eq!(said(&ws), first);
    let mut copy = ws.clone();
    copy.resolve_files(&[0]);
    assert_eq!(said(&copy), first);
    let other = copy.add_file("d.sysml", "package Q;");
    assert!(!copy.is_resolved(other));
}
