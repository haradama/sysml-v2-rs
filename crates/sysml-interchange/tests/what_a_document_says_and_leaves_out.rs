//! Documents that say a thing another way than this crate writes it, or
//! leave it out, or say it wrongly -- and names that need escaping.

use serde_json::{json, Value as Json};
use sysml_interchange::{from_json, to_json, to_json_with, Extras, ImportError};

fn resolved(text: &str) -> sysml_semantics::Workspace {
    let mut ws = sysml_semantics::Workspace::new();
    ws.add_file("m.sysml", text);
    ws.resolve_all();
    assert!(ws.unresolved().is_empty(), "{:?}", ws.unresolved());
    ws
}

fn exported(text: &str) -> Vec<Json> {
    let ws = resolved(text);
    serde_json::from_value(to_json(ws.model())).unwrap()
}

/// What is written of a document once it has been read.
fn again(doc: &[Json]) -> Vec<Json> {
    let (model, _) = from_json(&Json::Array(doc.to_vec())).unwrap();
    serde_json::from_value(to_json(&model)).unwrap()
}

fn named<'a>(doc: &'a [Json], name: &str) -> &'a Json {
    doc.iter().find(|it| it["declaredName"] == name).unwrap()
}

fn of_type<'a>(doc: &'a [Json], kind: &str) -> &'a Json {
    doc.iter().find(|it| it["@type"] == kind).unwrap()
}

/// Take an element out of the document, and out of every list of it.
fn taken_out(doc: &mut Vec<Json>, id: &Json) {
    doc.retain(|it| &it["@id"] != id);
    for object in doc.iter_mut() {
        for (_, value) in object.as_object_mut().unwrap() {
            if let Json::Array(all) = value {
                all.retain(|it| &it["@id"] != id);
            }
        }
    }
}

/// Leave what a property holds out of every element.
fn unsaid(doc: &mut [Json], property: &str) {
    for object in doc {
        object.as_object_mut().unwrap().remove(property);
    }
}

#[test]
fn a_qualified_name_is_written_with_the_escapes_of_the_notation() {
    for (name, written) in [
        ("it's", "'it\\'s'"),
        ("a\\b", "'a\\\\b'"),
        ("a\u{8}b", "'a\\bb'"),
        ("a\u{c}b", "'a\\fb'"),
        ("a\nb", "'a\\nb'"),
        ("a\rb", "'a\\rb'"),
        ("a\tb", "'a\\tb'"),
    ] {
        let doc = json!([{ "@type": "Package", "@id": "p", "declaredName": name }]);
        let (model, _) = from_json(&doc).unwrap();
        assert_eq!(to_json(&model)[0]["qualifiedName"], written);
    }
}

#[test]
fn a_library_package_nothing_owns_is_of_the_library() {
    let doc = json!([{ "@type": "LibraryPackage", "@id": "p", "declaredName": "L" }]);
    let (model, _) = from_json(&doc).unwrap();
    assert_eq!(to_json(&model)[0]["isLibraryElement"], true);
}

#[test]
fn what_no_file_is_said_to_hold_is_a_document_of_its_own() {
    let ws = resolved("package A;\npackage B;\n");
    let first = ws.file_roots(0)[0];
    let documents = |documents: Vec<Vec<_>>| {
        let extras = Extras {
            documents,
            ..Extras::default()
        };
        let doc = to_json_with(ws.model(), &extras);
        doc.as_array()
            .unwrap()
            .iter()
            .filter(|it| it["@type"] == "Namespace")
            .map(|it| it["@id"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(documents(vec![vec![first]]).len(), 2);
    // and two that hold nothing are still two
    let empty = documents(vec![vec![], vec![], ws.file_roots(0).to_vec()]);
    assert_eq!(empty.len(), 3);
    assert_ne!(empty[0], empty[1]);
}

#[test]
fn a_private_alias_a_document_holds_is_not_inherited() {
    let doc = exported(
        "package P {\n\
         \tpart def A { part x; private alias q for x; alias r for x; }\n\
         \tpart def B :> A;\n\
         }\n",
    );
    let written = again(&doc);
    let inherited = |doc: &[Json]| {
        let listed = named(doc, "B")["inheritedMembership"].as_array().unwrap();
        listed.len()
    };
    // `x` and `r`
    assert_eq!(inherited(&written), 2);
    assert_eq!(inherited(&doc), 2);
}

#[test]
fn a_transition_that_names_no_source_leaves_what_its_succession_does() {
    let mut doc = exported("state def S { state a; state b; transition t first a then b; }\n");
    let t = named(&doc, "t")["@id"].clone();
    let source = named(&doc, "a")["@id"].clone();
    let membership = doc
        .iter()
        .find(|it| it["@type"] == "Membership" && it["owningRelatedElement"]["@id"] == t)
        .unwrap()["@id"]
        .clone();
    taken_out(&mut doc, &membership);
    let written = again(&doc);
    assert_eq!(named(&written, "t")["source"]["@id"], source);
}

#[test]
fn an_individual_is_of_the_definition_that_says_so() {
    let mut doc =
        exported("individual part def I;\nindividual part i : I;\npart def A;\npart a : A;\n");
    unsaid(&mut doc, "individualDefinition");
    let doc = again(&doc);
    assert_eq!(
        named(&doc, "i")["individualDefinition"]["@id"],
        named(&doc, "I")["@id"]
    );
    assert_eq!(named(&doc, "a")["individualDefinition"], Json::Null);
}

#[test]
fn what_satisfies_a_requirement_is_what_its_subject_is_bound_to() {
    let mut doc = exported(
        "part x;\n\
         requirement def R;\n\
         satisfy requirement r : R { subject q; bind q = x; }\n",
    );
    unsaid(&mut doc, "satisfyingFeature");
    let doc = again(&doc);
    let satisfying = of_type(&doc, "SatisfyRequirementUsage");
    assert_eq!(
        satisfying["satisfyingFeature"]["@id"],
        named(&doc, "x")["@id"]
    );
}

#[test]
fn a_value_of_another_shape_is_refused_for_what_it_is() {
    let long = "x".repeat(100);
    for (doc, says) in [
        (
            json!([{ "@type": "PartDefinition", "@id": "a", "isAbstract": long }]),
            "...",
        ),
        (
            json!([{ "@type": "LiteralRational", "@id": "a", "value": true }]),
            "not a number",
        ),
        (
            json!([
                { "@type": "Dependency", "@id": "a", "client": [5] },
            ]),
            "not a reference",
        ),
        (
            json!([
                { "@type": "Package", "@id": "p", "ownedRelationship": [{ "@id": "m" }] },
                { "@type": "OwningMembership", "@id": "m", "visibility": "nowhere",
                  "ownedRelatedElement": [{ "@id": "a" }] },
                { "@type": "PartDefinition", "@id": "a" },
            ]),
            "no VisibilityKind",
        ),
    ] {
        let why = from_json(&doc).unwrap_err();
        assert!(matches!(why, ImportError::IllTyped { .. }), "{why}");
        assert!(why.to_string().contains(says), "{why}");
    }
}

#[test]
fn a_list_that_is_null_is_a_list_of_nothing() {
    let doc = json!([
        { "@type": "Package", "@id": "p", "ownedRelationship": null },
        { "@type": "Dependency", "@id": "d", "ownedRelatedElement": null },
    ]);
    let (model, roots) = from_json(&doc).unwrap();
    assert_eq!(roots.len(), 2);
    assert!(roots.iter().all(|&it| model.owned(it).is_empty()));
}
