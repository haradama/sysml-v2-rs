//! What a declaration says of itself comes back from the interchange
//! document it went out as: every word before its keyword, every name it
//! has, and everything of its header, in the notation it was written in.
//!
//! Each line here was once lost, or came back as a line no parser reads.

use std::collections::HashMap;

use serde_json::Value;
use sysml_cli::textual::write_with;

fn document(file: &str, text: &str) -> Vec<Value> {
    let mut ws = sysml_semantics::Workspace::new();
    ws.add_file(file, text);
    ws.resolve_all();
    let extras = sysml_cli::exchange::extras(&mut ws, |_| false);
    serde_json::from_value(sysml_interchange::to_json_with(ws.model(), &extras)).unwrap()
}

fn written(doc: &[Value]) -> sysml_cli::textual::Written {
    let bytes = serde_json::to_vec(doc).unwrap();
    let (model, roots, _) = sysml_interchange::read_json(&bytes).unwrap();
    write_with(&model, &roots, &HashMap::new(), false)
}

/// The lines of `file` come back as they are, under what they need.
fn kept(file: &str, needs: &str, lines: &[&str]) {
    let text = format!("package P {{\n{needs}\n{}\n}}\n", lines.join("\n"));
    let dialect = sysml_syntax::Dialect::from_path(file);
    let parsed = sysml_syntax::parse_dialect(&text, dialect);
    assert!(parsed.ok(), "{text}\n{:?}", parsed.errors());
    let of = written(&document(file, &text));
    let again = sysml_syntax::parse_dialect(&of.sysml, dialect);
    assert!(again.ok(), "{}\n{:?}", of.sysml, again.errors());
    for line in lines {
        assert!(
            of.sysml.lines().any(|it| it.trim() == *line),
            "no line `{line}` in\n{}",
            of.sysml
        );
    }
}

#[test]
fn every_word_before_the_keyword() {
    kept(
        "m.sysml",
        "metadata def M; part def A; item def I; part def H { part a; part b; }",
        &[
            "part def G {",
            "in derived abstract constant part p1 : A;",
            "ref individual part p2 : A;",
            "individual snapshot part p3 : A;",
            "timeslice action p4;",
            "abstract ref part p7;",
            "constant attribute p9 = 1;",
            "end part p8 : A;",
            "}",
            "variation part p6;",
            "part h : H;",
            "abstract connection c1 connect h.a to h.b;",
            "message p10 of I;",
        ],
    );
}

#[test]
fn both_names_of_what_has_two() {
    kept(
        "m.sysml",
        "metadata def M; part def A; part a; part b;",
        &["dependency <d1> D from a to b;", "metadata <s1> m1 : M;"],
    );
    kept(
        "m.kerml",
        "class A; class B;",
        &["specialization <s> G subclassifier A specializes B;"],
    );
}

#[test]
fn everything_of_a_header_in_its_order() {
    kept(
        "m.kerml",
        "class A; class B; class C; feature f : A; feature g; feature h { feature k; }",
        &[
            "class all <x> y;",
            "feature e1 chains h.k;",
            "feature e2 ~ f;",
            "type T1 unions A, B;",
            "type T2 differences A, B;",
            "type T3 intersects A, B;",
            "type T4 disjoint from A;",
            "feature e3 inverse of f;",
            "feature e4 featured by A;",
        ],
    );
}

#[test]
fn the_cross_feature_of_an_end() {
    kept(
        "m.sysml",
        "part def A; metadata def M;",
        &[
            "connection def D {",
            "end [0..*] nonunique item x : A [1];",
            "end c1 : A [0..1] item y : A;",
            "}",
        ],
    );
    kept(
        "m.kerml",
        "class A;",
        &[
            "assoc D {",
            "end c1 : A [0..1] feature x : A [1];",
            "end feature y : A;",
            "}",
        ],
    );
}

#[test]
fn a_trigger_that_gives_its_payload_both_names() {
    kept(
        "m.sysml",
        "item def S;",
        &[
            "state def T {",
            "state a;",
            "state b;",
            "transition first a accept <s> sig : S then b;",
            "}",
        ],
    );
}

#[test]
fn a_step_of_a_path_is_no_member_of_what_writes_it() {
    kept(
        "m.sysml",
        "",
        &[
            "state def S {",
            "state a {",
            "state b;",
            "then c;",
            "state c;",
            "}",
            "state c;",
            "transition first a.b then c;",
            "}",
        ],
    );
}

/// An end that names itself, on either side of what joins the two.
#[test]
fn the_name_an_end_gives_itself() {
    kept(
        "m.kerml",
        "feature x; feature y;",
        &[
            "connector d ::> x to y;",
            "flow f of <s> p : x from x to y;",
            "binding x = e ::> y;",
            "binding k of x = e ::> y;",
            "binding [1] x = [1] e ::> y;",
            "binding [1] x = e ::> y;",
        ],
    );
    kept(
        "m.sysml",
        "part x; part y;",
        &["bind x = e ::> y;", "binding b bind x = e ::> y;"],
    );
}

/// A side of a relationship that resolves to nothing is not the other.
#[test]
fn a_relationship_of_one_side() {
    let doc = document(
        "m.kerml",
        "feature a { feature b; } disjoint a.b from nowhere; inverse a.b of nowhere;",
    );
    for kind in ["Disjoining", "FeatureInverting"] {
        assert!(written(&doc)
            .sysml
            .contains(&format!("// not written: {kind}")));
    }
}

/// `feature f chains a chains b.c;` goes through all three.
#[test]
fn a_chain_in_several_clauses() {
    let doc = document(
        "m.kerml",
        "feature a { feature b; } feature g { feature a { feature b; } } feature f chains g chains a.b;",
    );
    let sysml = written(&doc).sysml;
    assert!(sysml.contains("feature f chains g.a.b;"), "{sysml}");
    // `a` is the one `g` has, and what is written back is the same chain
    let steps = |doc: &[Value]| -> Vec<Value> {
        doc.iter()
            .filter(|it| it["@type"] == "FeatureChaining")
            .map(|it| it["chainingFeature"]["@id"].clone())
            .collect()
    };
    let g_s = doc
        .iter()
        .find(|it| it["declaredName"] == "a" && it["qualifiedName"] == "g::a")
        .unwrap();
    assert_eq!(steps(&doc)[1], g_s["@id"]);
}

/// What a transition declares, and what a `then` after a state is.
#[test]
fn what_a_state_s_successions_are() {
    kept(
        "m.sysml",
        "action def T; port def Q { ref part x; part y; }",
        &[
            "state def S {",
            "entry action e;",
            "then a;",
            "state a;",
            "transition <t> u : T first a then b;",
            "state b;",
            "then c;",
            "state c;",
            "}",
            "ref part x;",
        ][..9],
    );
}

/// Without any property the standard calls derived, which is how a tool
/// may write it (KerML 10.3), a model comes back the same.
#[test]
fn what_can_be_worked_out_need_not_be_stated() {
    let text = "package P {\n\
        part x;\n\
        requirement r;\n\
        satisfy r by x;\n\
        item def Sig;\n\
        port p;\n\
        state def S {\n\
        state a;\n\
        state b;\n\
        transition first a accept s : Sig if true do send new Sig() via p then b;\n\
        }\n\
        part y { part z; }\n\
        connect y.z to x;\n\
        attribute v = y.z;\n\
        attribute w = x;\n\
        }\n";
    let doc = document("m.sysml", text);
    let whole = written(&doc);
    let mut bare = doc.clone();
    for object in &mut bare {
        let object = object.as_object_mut().unwrap();
        for derived in [
            "triggerAction",
            "guardExpression",
            "effectAction",
            "chainingFeature",
            "referent",
            "relatedFeature",
            "satisfiedRequirement",
            "satisfyingFeature",
        ] {
            // the step of one `FeatureChaining` is no derived property
            if derived != "chainingFeature" || object["@type"] != "FeatureChaining" {
                object.remove(derived);
            }
        }
    }
    let bare = written(&bare);
    assert_eq!(bare.sysml, whole.sysml);
    assert!(bare.sysml.contains("satisfy r by x;"), "{}", bare.sysml);
    assert!(bare.unwritten.is_empty(), "{:?}", bare.unwritten);
}

/// What an action, and a satisfaction, says before its keyword.
#[test]
fn the_words_before_a_statement() {
    kept(
        "m.sysml",
        "requirement r; part x; port q;",
        &[
            "abstract satisfy r by x;",
            "abstract action a send 1 via q;",
        ],
    );
}

/// What the notation has no way to say is said not to be written.
#[test]
fn a_usage_that_is_no_feature_and_a_requirement_of_no_name() {
    let mut doc = document("m.sysml", "part def A { part b; }");
    for it in &mut doc {
        if it["@type"] == "FeatureMembership" {
            it["@type"] = "OwningMembership".into();
        }
    }
    let of = written(&doc);
    assert!(
        of.sysml.contains("// not written: PartUsage"),
        "{}",
        of.sysml
    );

    let mut doc = document("m.sysml", "requirement r; part x { satisfy r; }");
    for it in &mut doc {
        if it["declaredName"] == "r" {
            it.as_object_mut().unwrap().remove("declaredName");
            it.as_object_mut().unwrap().remove("name");
        }
    }
    let of = written(&doc);
    assert!(!of.sysml.contains("satisfy r"), "{}", of.sysml);
    assert!(of.sysml.contains("not written"), "{}", of.sysml);
}

/// The steps of a chain are owned in the order they are taken, however
/// the first of them is qualified.
#[test]
fn the_steps_of_a_chain_are_in_order() {
    let doc = document(
        "m.kerml",
        "namespace N { feature f { feature a; } } feature x chains N::f.a;",
    );
    let of = |name: &str| doc.iter().find(|it| it["qualifiedName"] == name).unwrap();
    assert_eq!(of("x")["featureTarget"]["@id"], of("N::f::a")["@id"]);
}

/// The lines of a KerML package come back, and so does the model: what
/// they say is neither merged, dropped nor turned round.
#[test]
fn what_kerml_lines_relate_comes_back() {
    kept(
        "m.kerml",
        "metaclass M; metaclass N { feature f : N; } package Q { class K; } \
         class Foo; type T; type U; feature a : Foo { feature b : Foo; } feature b : Foo;",
        &[
            // what a filter raises to a power is no recursive import
            "private import Q::*[((2 ** 2) == 4)];",
            "private import Q::**[((2 ** 2) == 4)];",
            // metadata typed by a chain is
            "@N.f;",
            // and with metadata of its own is metadata still
            "#M metadata m : M about Q;",
            // the end a connector names, whatever the connector
            "binding x ::> a = b;",
            "binding all of x ::> a = b;",
            "connector all from x ::> a to b;",
            "succession first x ::> a then b;",
            // a cross feature with a name and no more, and the visibility
            // of the end it is of
            "end u feature z1 : Foo;",
            "private end [1] feature z2 : Foo;",
            // a feature with no name that chains
            "feature chains a.b;",
            "feature d inverse of b;",
        ],
    );
}

/// The way a flow runs is the way it is written, whatever it has in its
/// body.
#[test]
fn a_flow_with_a_body_runs_the_way_it_is_written() {
    kept(
        "m.kerml",
        "feature a { feature p; } feature b;",
        &[
            "flow from b to a.p {",
            "feature y;",
            "}",
            "flow q from b to a.p {",
            "feature z;",
            "}",
        ],
    );
    kept(
        "m.sysml",
        "part a { port p; } part b;",
        &[
            "flow q from b to a.p {",
            "attribute z;",
            "}",
            "message m from b to a.p {",
            "attribute y;",
            "}",
        ],
    );
    // and its ends come before its body
    let doc = document(
        "m.kerml",
        "feature a { feature p; } feature b; flow q from b to a.p { feature z; }",
    );
    let at = |id: &Value| doc.iter().find(|it| it["@id"] == id["@id"]).unwrap();
    let flow = doc.iter().find(|it| it["declaredName"] == "q").unwrap();
    let owned: Vec<&Value> = flow["ownedRelationship"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| &at(it)["@type"])
        .collect();
    assert_eq!(
        owned,
        [
            "EndFeatureMembership",
            "EndFeatureMembership",
            "FeatureMembership"
        ]
    );
}

#[test]
fn what_sysml_lines_relate_comes_back() {
    let text = "package P {\n\
        metadata def M; part a { port p; } part b { port p; } port c; item def S;\n\
        variation connection def C { end part e1; end part e2;\n\
        variant connection v connect a to b; variant connect a to b; }\n\
        interface (w ::> a.p, [2] c, b.p);\n\
        abstract #M bind a = b;\n\
        variation message m1 from a.p to b.p;\n\
        abstract flow from a.p to b.p;\n\
        succession flow;\n\
        occurrence def D { end bind a = b; end first a then b; snapshot accept s : S; }\n\
        action def A { private first x; action x; out first x then y; action y;\n\
        first [1] q ::> x then y; flow def F { alias for S; } }\n\
        part def E { end part e { variant part <c> c1; } }\n\
        }";
    let of = written(&document("m.sysml", text)).sysml;
    for line in [
        "variant connection v connect a to b;",
        "variant connect a to b;",
        "interface connect (w ::> a.p, [2] c, b.p);",
        "abstract #M bind a = b;",
        "variation message m1 from a.p to b.p;",
        "abstract flow from a.p to b.p;",
        "succession flow;",
        "end bind a = b;",
        "end first a then b;",
        "snapshot accept s : S;",
        "private first x;",
        "out first x then y;",
        "first [1] q ::> x then y;",
        "alias for S;",
        "variant part <c> c1;",
    ] {
        assert!(
            of.lines().any(|it| it.trim() == line),
            "no `{line}` in\n{of}"
        );
    }
}

/// `accept s do action { ... } then b;` is one transition, and the body
/// is what it does on the way.
#[test]
fn a_transition_goes_on_past_the_body_of_what_it_does() {
    let doc = document(
        "m.sysml",
        "item def S; state def W { state a; accept S do action { action inside; } then b; state b; }",
    );
    let at = |id: &Value| doc.iter().find(|it| it["@id"] == id["@id"]).unwrap();
    let inside = doc
        .iter()
        .find(|it| it["declaredName"] == "inside")
        .unwrap();
    let effect = at(&inside["owner"]);
    assert_eq!(effect["@type"], "PerformActionUsage");
    assert_eq!(at(&effect["owner"])["@type"], "TransitionUsage");
}

/// A statement about types that names nothing to be found says nothing
/// of the alias it is written in, which is no type.
#[test]
fn a_statement_that_resolves_to_nothing_is_not_about_the_alias_it_is_in() {
    let doc = document(
        "m.kerml",
        "class K; alias for K { subclassifier Nowhere specializes K; }",
    );
    let bytes = serde_json::to_vec(&doc).unwrap();
    sysml_interchange::read_json(&bytes).unwrap();
}

/// `differences $::b.a` is a clause and no name.
#[test]
fn a_clause_that_starts_at_the_root_is_a_clause() {
    let parsed = sysml_syntax::parse_dialect(
        "feature b { feature a; } type all <t> differences $::b.a;",
        sysml_syntax::Dialect::KerML,
    );
    assert!(parsed.ok(), "{:?}", parsed.errors());
}

/// A named `if` or loop, and the statements that are actions, keep what
/// their heading says and the metadata in front of it -- in an `else`
/// as well.
#[test]
fn a_statement_keeps_all_of_its_heading() {
    let action = |body: &str| {
        format!(
            "package P {{ metadata def M; action def B; action def A {{ attribute x; \
             action w; {body} }} }}"
        )
    };
    for (body, lines) in [
        ("#M if x { action a; }", vec!["#M if x {"]),
        ("#M action l while x { }", vec!["#M action l while x {"]),
        ("#M for i in x { }", vec!["#M for i in x {"]),
        (
            "if x { } else action n : B if x { } else #M if x { }",
            vec!["} else action n : B if x {", "} else #M if x {"],
        ),
        ("action v :> w if x { }", vec!["action v :> w if x {"]),
        (
            "action u : B [2] for i in x { }",
            vec!["action u : B [2] for i in x {"],
        ),
        (
            "action s : B send x to w;",
            vec!["action s : B send x to w;"],
        ),
        (
            "action r : B accept y : B;",
            vec!["action r : B accept y : B;"],
        ),
        (
            "action q : B assign x := 1;",
            vec!["action q : B assign x := 1;"],
        ),
        (
            "action <t> e : B terminate;",
            vec!["action <t> e : B terminate;"],
        ),
    ] {
        let of = written(&document("m.sysml", &action(body)));
        assert!(sysml_syntax::parse(&of.sysml).ok(), "{}", of.sysml);
        for line in lines {
            let there = of.sysml.lines().any(|it| it.trim() == line);
            assert!(there, "no `{line}` in\n{}", of.sysml);
        }
    }
}

/// `do send s to p { ... } then b;` goes on past the body of the send.
#[test]
fn a_transition_that_sends_with_a_body_goes_on_past_it() {
    let text = "part p; state def W { state a; attribute s; \
                transition t first a do send s to p { action inside; } then b; state b; }";
    let doc = document("m.sysml", text);
    let at = |id: &Value| doc.iter().find(|it| it["@id"] == id["@id"]).unwrap();
    let inside = doc.iter().find(|it| it["declaredName"] == "inside");
    assert_eq!(at(&inside.unwrap()["owner"])["@type"], "SendActionUsage");
    assert!(sysml_syntax::parse(&written(&doc).sysml).ok());
}

/// A connector a class holds and does not feature says so.
#[test]
fn a_connector_that_is_only_a_member_says_so() {
    let doc = document(
        "m.kerml",
        "class K { feature a; feature b; member connector m from a to b; }",
    );
    let of = written(&doc).sysml;
    assert!(of.contains("member connector m from a to b;"), "{of}");
}

/// The step an action begins with is one a name is needed for.
#[test]
fn the_first_of_a_step_with_no_name_is_not_written() {
    let mut doc = document("m.sysml", "action def A { action s; first s; }");
    for it in &mut doc {
        if it["@type"] == "ActionUsage" {
            it["declaredName"] = Value::Null;
            it["name"] = Value::Null;
        }
    }
    let of = written(&doc);
    assert!(
        of.sysml.contains("// not written: Membership"),
        "{}",
        of.sysml
    );
}

/// What stands between `end` and the name of a cross feature is said of
/// the cross feature: an end is constant without saying so.
#[test]
fn a_constant_cross_feature_stays_one() {
    let doc = document(
        "m.sysml",
        "connection def C { end constant x part f; end part g; }",
    );
    let of = |name: &str| doc.iter().find(|it| it["declaredName"] == name).unwrap();
    assert_eq!(of("x")["isConstant"], true);
    let text = written(&doc).sysml;
    assert!(text.contains("end constant x part f;"), "{text}");
}

/// `end a succession flow f ...` is a succession flow, and `a` a feature.
#[test]
fn a_cross_feature_before_a_succession_flow_is_no_succession() {
    kept(
        "m.kerml",
        "class A { feature a; feature b; }",
        &[
            "assoc X {",
            "end c succession flow f from A::a to A::b;",
            "}",
        ],
    );
}

/// An end of nothing that varies over time says it is constant.
#[test]
fn an_end_in_a_package_says_it_is_constant() {
    kept("m.sysml", "", &["end constant attribute a;"]);
}
