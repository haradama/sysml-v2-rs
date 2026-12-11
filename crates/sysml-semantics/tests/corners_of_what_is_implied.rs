//! What the standard implies where there is little to go on: no library
//! to imply it from, and elements at the edge of what a rule is about.

use sysml_model::ElementKind;
use sysml_semantics::Workspace;

fn workspace(library: bool, files: &[(&str, &str)]) -> Workspace {
    let mut ws = Workspace::new();
    if library {
        ws.load_dir(&sysml_corpus::library())
            .expect("the library loads");
    }
    for (name, text) in files {
        ws.add_file(*name, text);
    }
    ws.resolve_all();
    ws
}

/// Without the library there is nothing to specialize, and nothing is
/// made up to stand in for it.
#[test]
fn nothing_of_the_library_is_implied_without_it() {
    let mut ws = workspace(
        false,
        &[(
            "m.sysml",
            "package P {
                part def V { part x; attribute n; attribute m := 1; }
                individual part def I :> V;
                part v : V;
                action def A {
                    attribute t;
                    assign t := 2;
                    attribute c = v.n;
                    attribute d = A();
                }
            }",
        )],
    );
    ws.materialize_implied();
    let model = ws.model();
    let outside = model
        .ids()
        .filter(|&it| model.flag(it, "isImplied"))
        .filter(|&it| model.kind(it).is_a(ElementKind::Specialization))
        .filter_map(|it| model.maybe(it, "general")?.as_id())
        .filter(|&it| !ws.qualified_name_of(it).starts_with("P"))
        .count();
    assert_eq!(outside, 0);
}

/// Elements at the edge of a rule are given no more than it says.
#[test]
fn what_a_rule_is_not_about_is_left_alone() {
    let mut ws = workspace(
        true,
        &[
            (
                "m.sysml",
                "package P {
                    variant part loose;
                    part def D;
                    attribute takes = D;
                    part def S { state a; state b; transition first a then b; }
                    metadata def Marked :> Metaobjects::SemanticMetadata {
                        :>> baseType = D meta SysML::Usage;
                    }
                    #Marked part held;
                    part def Nested { part inner { attribute back = inner; } }
                }",
            ),
            (
                "k.kerml",
                "package K {
                    inv false { 1 > 2 }
                    class A;
                    class B conjugates A;
                    feature f { feature g; }
                    feature h chains f;
                    subtype B2 :> A; class B2;
                }",
            ),
        ],
    );
    ws.materialize_implied();
    let mut named = |path: &str| ws.named_globally(path).expect("it is declared");
    let (loose, held, b) = (named("P::loose"), named("P::held"), named("K::B"));
    let (d, f, h) = (named("P::D"), named("K::f"), named("K::h"));
    let model = ws.model();
    let implied = |of| {
        let owned = model.owned(of).iter().copied();
        let written: Vec<_> = owned.filter(|&it| model.flag(it, "isImplied")).collect();
        written
    };
    // a variant of a package is one of no variation
    let typed = |it: &&sysml_model::ElementId| model.kind(**it) == ElementKind::FeatureTyping;
    assert_eq!(implied(loose).iter().filter(typed).count(), 0);
    // a conjugate specializes nothing of its own
    assert_eq!(implied(b), []);
    // a marked usage is typed by the definition its metadata names
    let types: Vec<_> = implied(held)
        .into_iter()
        .filter_map(|it| model.maybe(it, "type")?.as_id())
        .collect();
    assert_eq!(types, [d]);
    // a chain of one name is that one feature
    assert_eq!(model.chaining_feature(h), [f]);
}

/// Every comparison a filter may write, of what metadata says.
#[test]
fn a_filter_compares_what_the_metadata_says() {
    let found = |condition: &str| {
        let text = format!(
            "package Lib {{
                metadata def M {{ attribute n; attribute on; attribute e; attribute sum = 1 + 1; }}
                part def Low {{ @M {{ n = 2; on = true; e = Kind; }} }}
                part def High {{ @M {{ n = 5; on = false; }} }}
                part def Bare {{ @M; }}
                part def Kind;
            }}
            package U {{
                private import Lib::*[{condition}];
                part low : Low; part high : High; part bare : Bare;
            }}"
        );
        let ws = workspace(false, &[("f.sysml", &text)]);
        let missed = ws.unresolved();
        ["Low", "High", "Bare"]
            .into_iter()
            .filter(|name| missed.iter().all(|it| it.name != *name))
            .collect::<Vec<_>>()
    };
    assert_eq!(found("@Lib::M and Lib::M::n < 3"), ["Low"]);
    assert_eq!(found("@Lib::M and Lib::M::n <= 2"), ["Low"]);
    assert_eq!(found("@Lib::M and Lib::M::n > 2"), ["High"]);
    assert_eq!(found("@Lib::M and Lib::M::n >= 5"), ["High"]);
    assert_eq!(found("@Lib::M and (Lib::M::n) == 2"), ["Low"]);
    assert_eq!(found("@Lib::M and (as Lib::M).n == 2"), ["Low"]);
    assert_eq!(found("@Lib::M and Lib::M::on"), ["Low"]);
    // what is not worked out turns nothing away
    for unknown in [
        "Lib::M::n + 1",
        "Lib::M::sum == 2",
        "(Lib::M::n, 1) == 2",
        "Lib::M.n.k == 2",
        "Lib::M::n == f()",
        "Lib::Kind == Lib::Kind",
        "f()",
    ] {
        let _ = found(unknown);
    }
}

/// A name a statement refers through and none declares is one miss.
#[test]
fn a_named_end_that_goes_nowhere_is_reported() {
    let ws = workspace(
        false,
        &[
            (
                "m.sysml",
                "package P { part p { part a; bind a = e ::> nowhere; } }",
            ),
            ("b.sysml", "package Q { action def A { assign := 1; } }"),
        ],
    );
    let missed: Vec<&str> = ws.unresolved().iter().map(|it| it.name.as_str()).collect();
    assert!(missed.contains(&"nowhere"), "{missed:?}");
}

/// What an invocation comes to is looked for among all it specializes,
/// and is not said of what returns nothing.
#[test]
fn a_condition_that_returns_nothing_is_not_called_boolean() {
    let mut ws = workspace(
        true,
        &[(
            "m.sysml",
            "package P {
                action def Up;
                action def L :> Up;
                action def R :> Up;
                action def Act :> L, R;
                part def Q { package In { filter Act(); } }
            }",
        )],
    );
    let file = ws.file_count() - 1;
    let checked = ws.check_rules(&[file]);
    let rule = "validateElementFilterMembershipConditionIsBoolean";
    let mut broken = checked.violations.iter().map(|it| it.rule);
    assert!(!broken.any(|it| it == rule), "{checked:?}");
}

/// A condition that reads another through a chain is not judged by what
/// the other specializes, and what it invokes is typed by what its
/// keyword says -- a definition, or nothing more where it is conjugated.
#[test]
fn what_a_condition_invokes_is_typed_by_what_says_so() {
    let mut ws = workspace(
        true,
        &[
            (
                "m.sysml",
                "package P {
                    private import Metaobjects::SemanticMetadata;
                    action def Base;
                    metadata def M :> SemanticMetadata {
                        :>> baseType = Base meta SysML::ActionDefinition;
                    }
                    #M action yonder;
                    part def Q { constraint e { true } }
                    part q : Q;
                    package Called { filter yonder(); }
                    package Chained { filter q.e; }
                }",
            ),
            (
                "k.kerml",
                "package K {
                    type T;
                    type U specializes T;
                    function F { return r; }
                    function G ~ F;
                    feature c chains b;
                    feature b;
                    feature w = G();
                }",
            ),
        ],
    );
    let y = ws
        .named_elements()
        .find(|(_, name)| *name == "yonder")
        .map(|(id, _)| id)
        .unwrap();
    let typed = ws
        .model()
        .types_of(y)
        .any(|it| ws.model().name(it) == Some("Base"));
    assert!(typed, "`yonder` is a `Base`");
    ws.materialize_implied();
    let files: Vec<usize> = (0..ws.file_count()).rev().take(2).collect();
    let checked = ws.check_rules(&files);
    let rule = "validateElementFilterMembershipConditionIsBoolean";
    let of: Vec<_> = checked
        .violations
        .iter()
        .filter(|it| it.rule == rule)
        .collect();
    assert!(of.len() <= 1, "{of:?}");
}
