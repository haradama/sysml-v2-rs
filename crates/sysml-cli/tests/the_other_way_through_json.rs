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

const VEHICLES: &str =
    "package Vehicles {\n  part def PowerSource;\n  part def Engine :> PowerSource;\n}\n";

/// The document `export` writes for a model, asked for as `options` say.
fn exported(name: &str, model: &str, options: &[&str]) -> PathBuf {
    let source = written(&format!("{name}.sysml"), model);
    let json = dir().join(format!("{name}.json"));
    let beside = aside(&json);
    let mut args = vec!["export", source.to_str().unwrap()];
    args.extend(options);
    args.extend(["-o", beside.to_str().unwrap()]);
    let out = sysml(&args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    std::fs::rename(&beside, &json).unwrap();
    json
}

/// What is asked of a document that carries the whole library, which is
/// two gigabytes of text.
///
/// One test, so that it is written once: a runner that gives each test a
/// process of its own would have each write it again. Both are asked at
/// once, which holds only while the document is never built whole as a
/// `serde_json::Value` on the way out or in.
#[test]
fn a_document_that_carries_the_library_is_read_and_counted() {
    let json = exported("whole", VEHICLES, &["--include-library"]);
    std::thread::scope(|scope| {
        scope.spawn(|| a_document_this_tool_wrote_is_a_document_it_reads(&json));
        scope.spawn(|| it_says_the_same_to_a_program(&json));
    });
}

fn a_document_this_tool_wrote_is_a_document_it_reads(json: &Path) {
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
fn it_says_the_same_to_a_program(json: &Path) {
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
    let json = exported("drawn", VEHICLES, &[]);
    let svg = dir().join("drawn.svg");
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

/// What `diagram` draws of a file, and what `import` draws of the document
/// `export` writes for it, each with what it said.
fn both_ways(name: &str, model: &str) -> [(String, String); 2] {
    let json = exported(name, model, &[]);
    let source = dir().join(format!("{name}.sysml"));
    [
        ["diagram", source.to_str().unwrap(), "-o"],
        ["import", json.to_str().unwrap(), "--diagram"],
    ]
    .map(|[command, from, to]| {
        let svg = dir().join(format!("{name}-{command}.svg"));
        // (`diagram` draws a model with a name in it that resolves to
        // nothing, and fails)
        let out = sysml(&[command, from, to, svg.to_str().unwrap()]);
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        (std::fs::read_to_string(&svg).expect(&said), said)
    })
}

/// A drawing of a document has every line and label a drawing of the
/// file it was exported from has: they are one model.
#[test]
fn a_document_is_drawn_as_the_file_it_came_from_is() {
    let [(here, _), (there, said)] = both_ways(
        "same-drawing",
        "package P {\n\
         \tprivate import ScalarValues::Real;\n\
         \tport def PD;\n\
         \tinterface def I { end a : PD; end b : ~PD; }\n\
         \tpart def A { port p : PD; attribute m : Real[0..*] = 1.5; }\n\
         \tpart a : A; part b : A;\n\
         \tconnect a.p to b.p;\n\
         \tallocate a to b;\n\
         \trequirement r; satisfy r by a;\n\
         \tdependency from a to b;\n\
         }\n",
    );
    assert_eq!(here, there);
    assert!(there.matches("class=\"edge").count() >= 5, "{there}");
    assert!(!said.contains("warning"), "{said}");
}

/// Where the document cannot be read as notation, it is drawn from what
/// is stored in it, and the drawing is not passed off as a whole one.
#[test]
fn a_document_the_notation_cannot_say_is_drawn_with_a_warning() {
    // `#nothing` names nothing, and without it `def D;` is no notation
    let model = "#nothing def D;\npart def A;\npart def B :> A { port p; }\n\
                 part a : A; part b : B; part c : B;\n\
                 connect a to b; connect b.p to c.p;\n";
    let [(here, _), (there, said)] = both_ways("no-notation", model);
    assert!(
        said.contains("some lines and labels may be missing"),
        "{said}"
    );
    for svg in [here, there] {
        assert_eq!(svg.matches("url(#specialization)").count(), 1, "{svg}");
        let plain = svg.lines().filter(|line| line.contains("class=\"edge\""));
        let connections = plain.filter(|line| !line.contains("marker")).count();
        assert_eq!(connections, 2, "{svg}");
    }
}

/// A document of the library's own would declare the library twice over,
/// and one of KerML is drawn as KerML.
#[test]
fn a_document_of_the_library_or_of_kerml_is_drawn_too() {
    let [_, (svg, said)] = both_ways(
        "of-the-library",
        "standard library package L { part def A; part def B :> A; }\n",
    );
    assert!(
        said.contains("some lines and labels may be missing"),
        "{said}"
    );
    assert!(svg.contains("url(#specialization)"), "{svg}");

    let source = written("drawn.kerml", "classifier A;\nclassifier B :> A;\n");
    let (json, svg) = (
        dir().join("drawn-kerml.json"),
        dir().join("drawn-kerml.svg"),
    );
    let from = [source.to_str().unwrap(), json.to_str().unwrap()];
    assert!(sysml(&["export", from[0], "-o", from[1]]).status.success());
    let out = sysml(&["import", from[1], "--diagram", svg.to_str().unwrap()]);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && !said.contains("warning"), "{said}");
    let svg = std::fs::read_to_string(&svg).unwrap();
    assert!(svg.contains("url(#specialization)"), "{svg}");

    // and what is drawn is resolved against the library, so one that will
    // not load stops it
    let json = exported("no-library", "part def A;\n", &["--no-library"]);
    let out = Command::new(env!("CARGO_BIN_EXE_sysml"))
        .args(["import", json.to_str().unwrap(), "--diagram", "-"])
        .env("SYSML_LIBRARY_PATH", "/nowhere/library")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
}

/// And where it reads but a name in it comes to nothing, that is said.
#[test]
fn a_document_naming_what_is_not_in_it_says_so_when_it_is_drawn() {
    let [_, (_, said)] = both_ways(
        "names-nothing",
        "private import Elsewhere::*;\npart def A;\nassert constraint { missing == 2 }\n",
    );
    assert!(
        said.contains("warning: 1 name(s) in this document"),
        "{said}"
    );
    assert!(said.contains("a NamespaceImport in"), "{said}");
    assert!(said.contains("is not drawn"), "{said}");
}

/// A skin reaches the drawing, and a skin that will not read stops it
/// before anything is written.
#[test]
fn it_is_painted_the_way_the_rest_of_the_tool_paints() {
    let json = exported("painted", VEHICLES, &[]);
    let svg = dir().join("painted.svg");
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

/// The elements of the standard library as they are exported, against the
/// release's own serialization of them: one id is one element, so an
/// expression built in another shape than the grammar gives it shows as
/// ids the release has and the export has not.
#[test]
fn the_library_is_exported_with_the_ids_the_release_publishes() {
    let vendor = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/sysml-v2-release");
    let published = vendor.join("sysml.library.xmi");
    if !published.exists() {
        eprintln!("skipping: {} not checked out", published.display());
        return;
    }
    // read as it is written, a line at a time and only the line that says
    // which element an object is: the whole of it is two gigabytes
    let mut export = Command::new(env!("CARGO_BIN_EXE_sysml"))
        .args(["export", "--no-library"])
        .arg(vendor.join("sysml.library"))
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut exported: std::collections::HashSet<String> = std::collections::HashSet::new();
    let lines = std::io::BufReader::new(export.stdout.take().unwrap());
    for line in std::io::BufRead::lines(lines) {
        let line = line.unwrap();
        let id = line.strip_prefix("    \"@id\": \"");
        exported.extend(id.and_then(|it| it.split('"').next()).map(str::to_string));
    }
    assert!(export.wait().unwrap().success());

    let (mut all, mut absent) = (0usize, Vec::new());
    let mut pending = vec![published];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for id in text.split("xmi:id=\"").skip(1) {
                let id = id.split('"').next().unwrap();
                all += 1;
                if !exported.contains(id) {
                    absent.push(id.to_string());
                }
            }
        }
    }
    assert!(all > 100_000, "{all}");
    // most of these are the empty `Multiplicity` the release writes where
    // the notation says nothing
    assert!(absent.len() <= 250, "{} of {all}", absent.len());
}

/// `x->f {...}`, `x->f '+'`, a call through a path and an alias's
/// documentation, written back from what they are.
#[test]
fn what_the_grammar_gives_a_shape_of_its_own_comes_back() {
    let model = written(
        "shapes.sysml",
        "package K {
            private import ControlFunctions::*;
            part def V {
                attribute xs [*];
                attribute j = xs->select { in x; x > 1 };
                attribute r = xs->reduce ScalarFunctions::'+';
            }
            calc def F { in a; return b; }
            part q { calc f : F; }
            attribute z = q.f(1);
            alias Al for V { doc /* d */ }
        }\n",
    );
    let json = dir().join("shapes.json");
    let out = sysml(&[
        "export",
        model.to_str().unwrap(),
        "-o",
        json.to_str().unwrap(),
    ]);
    assert!(out.status.success(), "{out:?}");
    let out = sysml(&["import", json.to_str().unwrap(), "-o", "-"]);
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    for line in [
        "xs->select { in x; x > 1 }",
        "xs->reduce ScalarFunctions::'+'",
        "attribute z = q.f(1);",
        "doc /* d */",
    ] {
        assert!(said.contains(line), "no `{line}` in\n{said}");
    }
    let back = dir().join("shapes-back.sysml");
    std::fs::write(&back, &said).unwrap();
    let out = sysml(&["check", back.to_str().unwrap()]);
    assert!(out.status.success(), "{out:?}");
}
