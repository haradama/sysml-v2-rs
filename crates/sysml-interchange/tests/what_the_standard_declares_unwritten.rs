//! What the standard declares of a model without the text writing it,
//! and the membership an end is held by, as the reference
//! implementation's library files have them.

use serde_json::Value as Json;
use sysml_interchange::{from_json, to_json};

const BASE: &str = "standard library package Base {\n\
                    \tabstract feature exactlyOne [1..1];\n}\n";

fn exported(file: &str, text: &str) -> Vec<Json> {
    let mut ws = sysml_semantics::Workspace::new();
    ws.add_file("base.kerml", BASE);
    ws.add_file(
        "control.kerml",
        "standard library package ControlFunctions {\n\
         \tfunction select { in collection[*]; in expr selector { in x; } return result[*]; }\n}\n",
    );
    ws.add_file(file, text);
    ws.resolve_all();
    assert!(ws.unresolved().is_empty(), "{:?}", ws.unresolved());
    ws.materialize_implied();
    serde_json::from_value(to_json(ws.model())).unwrap()
}

fn again(doc: &[Json]) -> Vec<Json> {
    let (model, _) = from_json(&Json::Array(doc.to_vec())).unwrap();
    serde_json::from_value(to_json(&model)).unwrap()
}

fn by_id<'a>(doc: &'a [Json], id: &Json) -> &'a Json {
    doc.iter().find(|it| it["@id"] == *id).unwrap()
}

fn named<'a>(doc: &'a [Json], name: &str) -> &'a Json {
    doc.iter().find(|it| it["declaredName"] == name).unwrap()
}

/// The kinds of what `element` owns through each relationship it owns,
/// in order, implied ones left out: `["FeatureTyping", "OwningMembership
/// Multiplicity"]`.
fn owns(doc: &[Json], element: &Json) -> Vec<String> {
    element["ownedRelationship"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| by_id(doc, &it["@id"]))
        .filter(|it| it["isImplied"] != true)
        .map(|it| {
            let held: Vec<&str> = it["ownedRelatedElement"]
                .as_array()
                .map(|all| {
                    all.iter()
                        .map(|held| by_id(doc, &held["@id"])["@type"].as_str().unwrap())
                        .collect()
                })
                .unwrap_or_default();
            [it["@type"].as_str().unwrap()]
                .into_iter()
                .chain(held)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

/// Whether `element` owns the `Multiplicity` that is its default, one
/// thing by subsetting `Base::exactlyOne`.
fn one_by_default(doc: &[Json], element: &Json) -> bool {
    let Some(multiplicity) = element["ownedRelationship"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| by_id(doc, &it["@id"]))
        .flat_map(|it| {
            it["ownedRelatedElement"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .map(|it| by_id(doc, &it["@id"]))
        .find(|it| it["@type"] == "Multiplicity")
    else {
        return false;
    };
    multiplicity["ownedRelationship"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| by_id(doc, &it["@id"]))
        .any(|it| {
            it["@type"] == "Subsetting"
                && it["isImplied"] == true
                && by_id(doc, &it["subsettedFeature"]["@id"])["declaredName"] == "exactlyOne"
        })
}

/// SysML 7.6.3: "a tighter default of [1..1] is implicitly declared" for
/// an attribute, item or port usage a definition or usage owns that has
/// no explicit owned subsetting or redefinition -- declared, as the
/// reference implementation's library files have it, by an empty
/// `Multiplicity` owned after everything written.
#[test]
fn a_usage_is_one_by_default_where_the_standard_says_so() {
    let doc = exported(
        "m.sysml",
        "package Q { attribute g; }\n\
         part def P {\n\
         \tattribute a { doc /* first */ }\n\
         \tattribute b :> a;\n\
         \tattribute c :>> Q::g;\n\
         \tattribute v [0..1];\n\
         \tattribute w = 1;\n\
         \tpart q;\n\
         \tport pp;\n\
         \titem i;\n\
         \tref r;\n\
         \tconnection cn;\n\
         \tenum def E { enum x; }\n\
         }\n\
         part def D { end part e :>> P::q; }\n\
         attribute top;\n",
    );
    for one in ["a", "c", "w", "q", "pp", "i", "e"] {
        assert!(one_by_default(&doc, named(&doc, one)), "{one}");
    }
    // what it subsets or redefines it inherits from instead; a reference,
    // a connection, a variant and what a package owns have no such default
    for not in ["b", "v", "r", "cn", "x", "top"] {
        assert!(!one_by_default(&doc, named(&doc, not)), "{not}");
    }
    // after all that was written, the documentation and the value too
    assert_eq!(
        owns(&doc, named(&doc, "a")),
        [
            "OwningMembership Documentation",
            "OwningMembership Multiplicity"
        ]
    );
    assert_eq!(
        owns(&doc, named(&doc, "w")),
        [
            "FeatureValue LiteralInteger",
            "OwningMembership Multiplicity"
        ]
    );
    // and read back, it is the one the document had
    assert_eq!(again(&doc), doc);
}

/// `ConnectorEndMember : EndFeatureMembership` is what `from s to t`
/// writes; an end declared in the body is any other member,
/// `OwnedFeatureMember : FeatureMembership`.
#[test]
fn an_end_written_in_the_body_is_held_as_any_member() {
    let doc = exported(
        "m.kerml",
        "classifier C {\n\
         \tfeature src;\n\
         \tfeature t;\n\
         \tconnector l from src to t;\n\
         \tconnector k { end [1] feature s references src; end feature u references t; }\n\
         }\n",
    );
    assert_eq!(
        owns(&doc, named(&doc, "l")),
        [
            "EndFeatureMembership Feature",
            "EndFeatureMembership Feature"
        ]
    );
    assert_eq!(
        owns(&doc, named(&doc, "k")),
        ["FeatureMembership Feature", "FeatureMembership Feature"]
    );
    // the `[1]` before it counts the cross feature, and there is one
    assert_eq!(
        owns(&doc, named(&doc, "s")),
        ["OwningMembership Feature", "ReferenceSubsetting"]
    );
    assert_eq!(again(&doc), doc);
}

/// `in ref a { doc /* ... */ }`: what a body expression's parameter says
/// in its own body is its own, as `TradeStudies::TradeStudy` documents
/// the alternative its `selectOne` is handed.
#[test]
fn a_parameter_of_a_body_keeps_what_its_body_says() {
    let doc = exported(
        "m.sysml",
        "part def P {\n\
         \tattribute xs [*];\n\
         \tattribute r [*] = xs->select {in ref a { doc /* the one */ } true};\n\
         }\n",
    );
    let documented: Vec<&str> = doc
        .iter()
        .filter(|it| it["@type"] == "Documentation")
        .map(|it| it["body"].as_str().unwrap())
        .collect();
    assert_eq!(documented, ["the one "]);
    assert_eq!(
        owns(&doc, named(&doc, "a")),
        ["OwningMembership Documentation"]
    );
}
