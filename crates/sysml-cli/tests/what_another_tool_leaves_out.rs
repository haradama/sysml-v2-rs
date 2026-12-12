//! Corners of the notation writer that a document from another tool is
//! what reaches: relationships it leaves out, values it says another way.

use std::collections::HashMap;

use serde_json::{json, Value};
use sysml_cli::textual::{write_with, Written};

/// What another tool wrote, or left out: each is the document `export`
/// makes of a text, changed, and written back.
fn back(file: &str, text: &str, edit: impl FnOnce(&mut Vec<Value>)) -> Written {
    let mut doc = document(file, text);
    edit(&mut doc);
    let bytes = serde_json::to_vec(&doc).unwrap();
    let (model, roots, _) = sysml_interchange::read_json(&bytes).unwrap();
    write_with(&model, &roots, &HashMap::new(), false)
}

fn document(file: &str, text: &str) -> Vec<Value> {
    let mut ws = sysml_semantics::Workspace::new();
    ws.add_file(file, text);
    ws.resolve_all();
    assert!(ws.unresolved().is_empty(), "{:?}", ws.unresolved());
    let extras = sysml_cli::exchange::extras(&mut ws, |_| false);
    serde_json::from_value(sysml_interchange::to_json_with(ws.model(), &extras)).unwrap()
}

/// The first element of a metaclass.
fn of_kind(doc: &[Value], kind: &str) -> usize {
    doc.iter().position(|it| it["@type"] == kind).unwrap()
}

/// The first element declared under a name.
fn called(doc: &[Value], name: &str) -> usize {
    doc.iter()
        .position(|it| it["declaredName"] == name)
        .unwrap()
}

/// Take an element out of the document, and out of every list of it.
fn taken_out(doc: &mut Vec<Value>, at: usize) {
    let id = doc.remove(at)["@id"].clone();
    for object in doc.iter_mut() {
        for (_, value) in object.as_object_mut().unwrap() {
            if let Value::Array(all) = value {
                all.retain(|it| it["@id"] != id);
            }
        }
    }
}

fn unwritten(of: &Written) -> Vec<(&str, &str)> {
    of.unwritten
        .iter()
        .map(|(kind, within)| (kind.as_str(), within.as_str()))
        .collect()
}

fn says(of: &Written, line: &str) {
    assert!(
        of.sysml.lines().any(|it| it.trim() == line),
        "no line `{line}` in\n{}",
        of.sysml
    );
}

#[test]
fn what_is_said_before_a_connector_and_after_an_unnamed_declaration_is_kept() {
    let of = back(
        "m.kerml",
        "package P {\n\
         \tclass A { feature b : A; feature y : A; }\n\
         \tfeature a : A;\n\
         \tfeature f : a.b;\n\
         \tfeature g :> a;\n\
         \ttype T;\n\
         \ttype U specializes T;\n\
         \tmultiplicity m [1..3];\n\
         \tmultiplicity <s> k subsets m;\n\
         \tfeature : A :> a;\n\
         \tderived const connector c from a to g;\n\
         \tportion connector d from a to g;\n\
         \tflow a.b.y to a.b.b;\n\
         }\n",
        |_| {},
    );
    says(&of, "feature f : a.b;");
    says(&of, "type U :> T;");
    says(&of, "multiplicity <s> k :> m;");
    // and is written in the order it was declared in: after the keyword a
    // typing begins a declaration as well as anything
    says(&of, "feature : A :> a;");
    says(&of, "derived const connector c from a to g;");
    says(&of, "portion connector d from a to g;");
    says(&of, "flow from a.b.y to a.b.b;");
    assert!(of.unwritten.is_empty(), "{:?}", of.unwritten);
}

#[test]
fn a_requirement_satisfied_where_it_is_declared_and_metadata_on_metadata() {
    let of = back(
        "m.sysml",
        "package P {\n\
         \trequirement def R;\n\
         \tpart x;\n\
         \tsatisfy requirement : R by x;\n\
         \tmetadata def S;\n\
         \tmetadata def M;\n\
         \tpart z { #S metadata M; }\n\
         \tattribute r = -1.5;\n\
         }\n",
        |_| {},
    );
    says(&of, "satisfy requirement : R by x;");
    says(&of, "#S @M;");
    says(&of, "attribute r = -1.5;");
}

#[test]
fn an_expression_is_written_from_what_it_is() {
    let text = "package P {\n\
         \tfunction F { in x; in y; return r : C; }\n\
         \tfunction G { in x; in y; return r; }\n\
         \tclass C { feature u : C; feature v; expr e : G; }\n\
         \tfeature c : C;\n\
         \tfeature xs [*];\n\
         \tfeature chained = c.u.v;\n\
         \tfeature of_result = F(1, 2).v;\n\
         \tfeature invoked = c.u.e(1, 2);\n\
         \tfeature reduced = xs->F G;\n\
         \tfeature each = xs->F { in x; x == 1 };\n\
         \tfeature named = F(y = 1, x = 2);\n\
         }\n";
    let of = back("m.kerml", text, |_| {});
    for line in [
        "feature chained = c.u.v;",
        "feature of_result = (F(1, 2)).v;",
        "feature invoked = c.u.e(1, 2);",
        "feature reduced = (xs)->F G;",
        "feature each = (xs)->F { in x; (x == 1) };",
        "feature named = F(y = 1, x = 2);",
    ] {
        says(&of, line);
    }
    // a document that marks every redefinition implied leaves only which
    // parameters they are of to tell the arguments by
    let implied = |doc: &mut Vec<Value>| {
        for it in doc.iter_mut().filter(|it| it["@type"] == "Redefinition") {
            it["isImplied"] = json!(true);
        }
    };
    says(
        &back("m.kerml", text, implied),
        "feature named = F(y = 1, x = 2);",
    );
    // and of a function the document only refers to, not even that
    let mut doc = document("m.kerml", text);
    implied(&mut doc);
    let (model, roots, _) =
        sysml_interchange::read_json(&serde_json::to_vec(&doc).unwrap()).unwrap();
    let f = model.ids().find(|&it| model.name(it) == Some("F")).unwrap();
    let outside = HashMap::from([(f, "F".to_string())]);
    says(
        &write_with(&model, &roots, &outside, false),
        "feature named = F(1, 2);",
    );
}

#[test]
fn an_argument_list_is_named_or_positional_and_not_both() {
    let text = "package P {\n\
         \tfunction F { in x; in y; return r; }\n\
         \tfeature w = F(y = 1, x = 2);\n\
         }\n";
    // one of the two names its parameter no longer: the first may stand
    // before an arrow, and any other mixture says nothing
    for (which, line) in [
        (0, "feature w = (1)->F(x = 2);"),
        (1, "feature w //* not written: expression */;"),
    ] {
        let of = back("m.kerml", text, |doc| {
            doc.iter_mut()
                .filter(|it| it["@type"] == "Redefinition" && it["isImplied"] == false)
                .nth(which)
                .unwrap()["isImplied"] = json!(true);
        });
        says(&of, line);
    }
}

#[test]
fn a_multiplicity_that_says_nothing_is_left_out() {
    let text = "package P { multiplicity m [1..3]; multiplicity k subsets m; }";
    let of = back("m.kerml", text, |doc| {
        for _ in 0..2 {
            let at = of_kind(doc, "LiteralInteger");
            taken_out(doc, at);
        }
        let at = called(doc, "m");
        let range = &mut doc[at];
        for said in ["lowerBound", "upperBound"] {
            range[said] = Value::Null;
        }
        range["bound"] = json!([]);
        let at = doc
            .iter()
            .position(|it| it["@type"] == "Subsetting" && it["isImplied"] == false)
            .unwrap();
        taken_out(doc, at);
    });
    assert_eq!(
        unwritten(&of),
        [("MultiplicityRange", "m"), ("Multiplicity", "k")]
    );
}

/// `individual def A;` writes its multiplicity with the one word.
#[test]
fn the_multiplicity_of_an_individual_is_its_keyword() {
    let of = back("m.sysml", "individual part def A;", |doc| {
        let a = called(doc, "A");
        doc[a]["ownedRelationship"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "@id": "m" }));
        doc.push(json!({
            "@type": "OwningMembership", "@id": "m",
            "owningRelatedElement": { "@id": doc[a]["@id"] },
            "ownedRelatedElement": [{ "@id": "n" }],
        }));
        doc.push(json!({ "@type": "Multiplicity", "@id": "n" }));
    });
    assert_eq!(of.sysml, "individual part def A;\n");
    assert!(of.unwritten.is_empty(), "{:?}", of.unwritten);
}

#[test]
fn an_argument_is_what_its_feature_value_owns() {
    let of = back(
        "m.kerml",
        "package P { function F { in x; return r; } feature w = F(1); }",
        |doc| {
            for it in doc.iter_mut().filter(|it| it["@type"] == "FeatureValue") {
                it.as_object_mut().unwrap().remove("value");
            }
        },
    );
    says(&of, "feature w = F(1);");
}

#[test]
fn a_flow_end_that_is_itself_a_chain_is_written_as_one() {
    let of = back(
        "m.kerml",
        "package P {\n\
         \tclass A { feature b : A; feature y : A; }\n\
         \tfeature a : A;\n\
         \tflow a.b.y to a.b.y;\n\
         }\n",
        |doc| {
            let id = |at: usize, doc: &[Value]| json!({ "@id": doc[at]["@id"] });
            let chain = json!([id(called(doc, "a"), doc), id(called(doc, "b"), doc)]);
            let at = of_kind(doc, "FlowEnd");
            doc[at]["chainingFeature"] = chain;
            let end = id(at, doc);
            let at = doc
                .iter()
                .position(|it| {
                    it["@type"] == "ReferenceSubsetting" && it["owningRelatedElement"] == end
                })
                .unwrap();
            taken_out(doc, at);
        },
    );
    says(&of, "flow from a.b.y to a.b.y;");
}

#[test]
fn a_chain_of_something_that_has_no_name_is_said_to_be_missing() {
    let of = back(
        "m.kerml",
        "package P { class A { feature b; } feature a : A; feature h chains a.b; }",
        |doc| {
            let at = called(doc, "a");
            for name in ["declaredName", "name"] {
                doc[at][name] = Value::Null;
            }
        },
    );
    says(&of, "feature h //* not written: FeatureChaining */;");
    assert_eq!(unwritten(&of), [("FeatureChaining", "h")]);
}

/// `verify r;` in a document that says what a case verifies and not what
/// each verification refers to.
#[test]
fn what_is_verified_is_read_from_the_case_where_only_it_says() {
    let verified = |says: fn(Value, Value) -> Value| {
        back(
            "m.sysml",
            "package P { requirement rr; verification def Vd { objective { verify rr; } } }",
            |doc| {
                let at = of_kind(doc, "ReferenceSubsetting");
                taken_out(doc, at);
                let id = |it: &Value| json!({ "@id": it["@id"] });
                let rr = id(&doc[called(doc, "rr")]);
                let own = doc
                    .iter()
                    .rfind(|it| it["@type"] == "RequirementUsage" && it["declaredName"].is_null())
                    .map(id)
                    .unwrap();
                let at = called(doc, "Vd");
                doc[at]["verifiedRequirement"] = says(rr, own);
            },
        )
    };
    says(&verified(|rr, _| json!([rr])), "verify rr;");
    // itself, or nothing that is said
    says(&verified(|_, own| json!([own])), "verify requirement;");
    says(&verified(|_, _| json!([])), "verify requirement;");
    // which of two it is cannot be told
    let of = verified(|rr, own| json!([rr, own]));
    assert_eq!(unwritten(&of), [("RequirementUsage", "Vd")]);
}

#[test]
fn a_succession_to_an_end_that_only_subsets_is_left_out() {
    let of = back(
        "m.sysml",
        "action def A { action a; action b; first a then b; }",
        |doc| {
            let at = of_kind(doc, "ReferenceSubsetting");
            doc[at]["@type"] = json!("Subsetting");
            doc[at]["subsettedFeature"] = doc[at]["referencedFeature"].clone();
        },
    );
    assert_eq!(unwritten(&of), [("SuccessionAsUsage", "A")]);
}

#[test]
fn the_words_of_a_comment_and_of_a_string_come_back_to_the_character() {
    let of = back(
        "m.sysml",
        "package P {\n\
         \tattribute s = \"\\b\\f\\r\\n\\t\\\\\\\"z\";\n\
         \tcomment c /* two */\n\
         \tcomment d /* three */\n\
         }\n",
        |doc| {
            let at = called(doc, "c");
            doc[at]["body"] = json!("  under\n\nlast\n");
            let at = called(doc, "d");
            doc[at]["body"] = json!(" ");
        },
    );
    says(&of, "attribute s = \"\\b\\f\\r\\n\\t\\\\\\\"z\";");
    assert!(
        of.sysml
            .contains("comment c /*\n     *   under\n     *\n     * last\n     */"),
        "{}",
        of.sysml
    );
    says(&of, "comment d /* */");
}
