//! Standard interchange, read rather than written.
//!
//! `sysml export` writes the JSON the SysML v2 API & Services standard
//! defines, and `sysml_interchange::from_json` reads it back -- round-trip
//! tested over the whole standard library. A document off a model server
//! needs somewhere to go, since `sysml api` can fetch one: `sysml import`
//! is where it goes.
//!
//! Two things it can do with what it reads, and the boundary between them
//! is what a model on its own is enough for: counting the elements, and
//! drawing them. Checking the specification's constraints is not among
//! them -- that wants names resolved against files, and a document is not
//! files.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

fn sysml(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sysml"))
        .args(args)
        .output()
        .unwrap()
}

fn dir() -> PathBuf {
    let at = std::env::temp_dir().join("sysml-cli-interchange-read");
    std::fs::create_dir_all(&at).unwrap();
    at
}

fn written(name: &str, text: &str) -> PathBuf {
    let at = dir().join(name);
    let beside = aside(&at);
    std::fs::write(&beside, text).unwrap();
    std::fs::rename(&beside, &at).unwrap();
    at
}

/// Where this run writes a file before putting it in place.
///
/// The directory is shared by every run, so that the huge document is
/// not left behind once per run; two runs at once -- two checkouts, or a
/// test run beside a coverage run -- would write `whole.json` over each
/// other while the other was reading it. Written beside and renamed, a
/// reader has the whole of one document or the whole of the other.
fn aside(at: &Path) -> PathBuf {
    let mut name = at.file_name().unwrap().to_os_string();
    name.push(format!(".{}.part", std::process::id()));
    at.with_file_name(name)
}

/// The document the four tests below share, written once.
///
/// Every one of them is asked of a document that carries the library, and
/// the library is all but the whole of it. So they ask the same model of
/// it: two part definitions, one specializing the other, and an `Engine`
/// for the drawing to show.
///
/// Writing it and reading it are cheap enough that the four may run at
/// once, as the harness would have them. That holds only while the
/// document is never built whole as a `serde_json::Value` on the way out
/// or in: at that size four at once would exhaust a CI runner's memory.
fn whole_document() -> PathBuf {
    static AT: OnceLock<PathBuf> = OnceLock::new();
    AT.get_or_init(|| {
        exported(
            "whole",
            "package Vehicles {\n  part def PowerSource;\n  part def Engine :> PowerSource;\n}\n",
        )
    })
    .clone()
}

/// A model, and the document `export` writes for it.
///
/// `--include-library`, so that the document stands on its own and the
/// counts below are of all of it.
fn exported(name: &str, model: &str) -> PathBuf {
    let source = written(&format!("{name}.sysml"), model);
    let json = dir().join(format!("{name}.json"));
    let beside = aside(&json);
    let out = sysml(&[
        "export",
        source.to_str().unwrap(),
        "--include-library",
        "-o",
        beside.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    std::fs::rename(&beside, &json).unwrap();
    json
}

#[test]
fn a_document_this_tool_wrote_is_a_document_it_reads() {
    let json = whole_document();
    let out = sysml(&["import", json.to_str().unwrap()]);
    assert!(out.status.success());
    let said = String::from_utf8_lossy(&out.stdout);
    // the counts are the model's, the last number the document's: a
    // membership that only carries ownership is an object there and an
    // edge here, so the two never agree and saying both is what keeps a
    // reader from thinking one of them wrong
    assert!(said.contains("PartDefinition"), "{said}");
    assert!(said.contains("total elements"), "{said}");
    assert!(said.contains("object(s)"), "{said}");
}

/// The counts a program reads, under the same key names every other
/// command writes.
#[test]
fn it_says_the_same_to_a_program() {
    let json = whole_document();
    let out = sysml(&["--format", "json", "import", json.to_str().unwrap()]);
    assert!(out.status.success());
    let said: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(said["command"], "import");
    assert_eq!(said["ok"], true);
    assert!(said["elements"].as_u64().unwrap() > 2);
    // every element of the library plus the model's own hangs off one
    // root namespace
    assert!(said["roots"].as_u64().unwrap() >= 1);
    assert!(said["objects"].as_u64().unwrap() > said["elements"].as_u64().unwrap());
    assert!(said["counts"]["PartDefinition"].as_u64().unwrap() >= 2);
}

/// A model drawn without ever having been text here.
///
/// This is the whole point of reading a document back: a diagram asks for
/// elements and the relationships between them, which is exactly what the
/// interchange carries, so a model fetched from a server can be looked at
/// without anyone writing it out as notation first.
#[test]
fn what_it_read_can_be_drawn() {
    let svg = dir().join("drawn.svg");
    let json = whole_document();
    let out = sysml(&[
        "import",
        json.to_str().unwrap(),
        "--diagram",
        svg.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let drawing = std::fs::read_to_string(&svg).unwrap();
    assert!(drawing.starts_with("<svg xmlns="));
    assert!(
        drawing.contains("Engine"),
        "the model is not in the drawing"
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("box(es)"));
}

/// A skin reaches the drawing, and a skin that will not read stops it
/// before anything is written.
#[test]
fn it_is_painted_the_way_the_rest_of_the_tool_paints() {
    let svg = dir().join("painted.svg");
    let json = whole_document();
    let painted = |skin: &str| {
        sysml(&[
            "import",
            json.to_str().unwrap(),
            "--diagram",
            svg.to_str().unwrap(),
            "--skin",
            skin,
        ])
    };
    let (ok, refused) = (painted("contrast"), painted("chartreuse"));
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("chartreuse"));
}

/// A document that refers to the library and does not carry it.
///
/// Every definition implicitly specializes something in the library, so
/// `export` without `--include-library` writes references to elements the
/// document does not carry. They are elements of the standard libraries,
/// under the `@id`s KerML 9.1 makes normative, and the libraries are the
/// projects every model uses (10.3): the copy this tool holds says what
/// each one is, so what `export` writes by default `import` reads -- and
/// says how much of it was a reference out.
#[test]
fn a_document_that_refers_to_the_library_is_read_against_it() {
    let source = written("partial.sysml", "package P {\n  part def A;\n}\n");
    let json = dir().join("partial.json");
    assert!(sysml(&[
        "export",
        source.to_str().unwrap(),
        "-o",
        json.to_str().unwrap()
    ])
    .status
    .success());

    let out = sysml(&["--format", "json", "import", json.to_str().unwrap()]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let said: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(said["ok"], true);
    assert_eq!(said["roots"], 1);
    assert_eq!(said["counts"]["PartDefinition"], 1);
    // `Parts::Part`, which `A` specializes without saying so, and nothing
    // of it counted as the document's
    assert_eq!(said["library_references"], 1, "{said}");
    assert_eq!(said["elements"], 4, "{said}");

    // without a library to ask, the reference is to nothing, and is
    // refused by its id
    let bare = sysml(&["--no-library", "import", json.to_str().unwrap()]);
    assert!(!bare.status.success());
    let said = String::from_utf8_lossy(&bare.stderr);
    assert!(said.contains("does not carry it"), "{said}");
}

/// A document from another tool names library elements by the same
/// `@id`s: this one is `datatype ScalarValue specializes Base::DataValue`
/// with the UUIDs the official serialization of the library carries.
#[test]
fn a_document_naming_the_library_by_its_normative_ids_is_read() {
    let document = serde_json::json!([
        { "@type": "Namespace", "@id": "e9156599-be3d-508e-9c80-1cfb1b417ed9",
          "ownedRelationship": [{ "@id": "1cecd337-acef-524c-847a-1f3e7a2e65e9" }] },
        { "@type": "OwningMembership", "@id": "1cecd337-acef-524c-847a-1f3e7a2e65e9",
          "ownedRelatedElement": [{ "@id": "40bb440c-5036-58e1-8675-5afccb8b8f1d" }] },
        { "@type": "LibraryPackage", "@id": "40bb440c-5036-58e1-8675-5afccb8b8f1d",
          "declaredName": "Mine", "ownedRelationship": [{ "@id": "6dd9c745-d7a8-5a13-95cd-6699db79d69d" }] },
        { "@type": "OwningMembership", "@id": "6dd9c745-d7a8-5a13-95cd-6699db79d69d",
          "ownedRelatedElement": [{ "@id": "02bb7571-101a-5e2f-8d15-d5d58dd03ea1" }] },
        { "@type": "DataType", "@id": "02bb7571-101a-5e2f-8d15-d5d58dd03ea1",
          "declaredName": "ScalarValue", "isAbstract": true,
          "ownedRelationship": [{ "@id": "6be1bf8f-1922-523c-8c81-e95522d99285" }] },
        { "@type": "Subclassification", "@id": "6be1bf8f-1922-523c-8c81-e95522d99285",
          "subclassifier": { "@id": "02bb7571-101a-5e2f-8d15-d5d58dd03ea1" },
          "superclassifier": { "@id": "eeef8c48-5018-5f4f-b1d7-a199b05d86ed" } },
    ]);
    let json = written("foreign.json", &document.to_string());
    let text = dir().join("foreign.kerml");
    let out = sysml(&[
        "import",
        json.to_str().unwrap(),
        "-o",
        text.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let notation = std::fs::read_to_string(&text).unwrap();
    assert!(
        notation.contains("abstract datatype ScalarValue :> Base::DataValue;"),
        "{notation}"
    );
}

/// The two ways a file fails before any of it is a model: it is not
/// there, and it is there and is not JSON.
#[test]
fn what_is_not_a_document_is_said_to_be_one_rather_than_panicked_over() {
    let missing = dir().join("nothing-here.json");
    let _ = std::fs::remove_file(&missing);
    let out = sysml(&["import", missing.to_str().unwrap()]);
    assert!(!out.status.success());
    assert!(!String::from_utf8_lossy(&out.stderr).is_empty());

    let garbage = written("not.json", "part def A;\n");
    let out = sysml(&["import", garbage.to_str().unwrap()]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not JSON"));

    // JSON, and not a document: the standard writes an array of elements
    let wrong = written("object.json", "{\"@type\": \"Package\"}\n");
    let out = sysml(&["import", wrong.to_str().unwrap()]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("array"));
}

/// A document holding no definition draws nothing, and says so rather
/// than writing an empty picture.
#[test]
fn a_document_with_nothing_in_it_to_draw_is_refused() {
    let empty = written("empty.json", "[]\n");
    let svg = dir().join("empty.svg");
    let out = sysml(&[
        "import",
        empty.to_str().unwrap(),
        "--diagram",
        svg.to_str().unwrap(),
    ]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("nothing to draw"));

    // and counting it is not an error: a document may legitimately be empty
    let counted = sysml(&["import", empty.to_str().unwrap()]);
    assert!(counted.status.success());
    assert!(String::from_utf8_lossy(&counted.stdout).contains("total elements"));
}

/// `--skin` is about the drawing, so asking for one without asking for a
/// drawing is a mistake the argument parser catches rather than a setting
/// that quietly does nothing.
#[test]
fn a_skin_without_a_drawing_is_refused_by_the_parser() {
    let out = sysml(&[
        "import",
        Path::new("x.json").to_str().unwrap(),
        "--skin",
        "mono",
    ]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--diagram"));
}

/// What a supertype imports publicly is among the memberships it hands
/// down, and only the resolver knows what an import brought in -- so the
/// CLI has to say which imports were public when it hands the model to
/// the interchange. Saying what every import brought in, all at once,
/// would have `Derived :> Base` inherit nothing of the `public
/// import Lib::*;` in `Base`.
#[test]
fn a_subtype_written_out_inherits_what_its_supertype_imports_publicly() {
    let source = written(
        "public-import.sysml",
        "package Q {\n  package Lib { part def X; }\n  package Other { part def Y; }\n  \
         part def Base { public import Lib::*; private import Other::*; }\n  \
         part def Derived :> Base;\n}\n",
    );
    let out = sysml(&["export", source.to_str().unwrap()]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let document: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let objects = document.as_array().unwrap();
    let named = |name: &str| {
        objects
            .iter()
            .find(|it| it["declaredName"] == name)
            .unwrap()
    };
    let inherited = named("Derived")["inheritedMembership"].as_array().unwrap();
    assert!(inherited.contains(&named("X")["owningMembership"]));
    assert!(!inherited.contains(&named("Y")["owningMembership"]));
}
