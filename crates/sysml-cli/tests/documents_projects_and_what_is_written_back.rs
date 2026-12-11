//! Model interchange as KerML clause 10 has it, end to end: what `sysml
//! export` writes for a model resolved against the library, what `sysml
//! import` makes of it again, and the project archive around several of
//! them.
//!
//! The interchange crate's own tests ask what a model says of itself;
//! these ask what needs the library to answer, and what only shows once a
//! document has been written, read and written out as the notation.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{json, Value};

fn sysml(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sysml"))
        .args(args)
        .output()
        .unwrap()
}

fn scratch(name: &str) -> PathBuf {
    let at =
        std::env::temp_dir().join(format!("sysml-cli-clause-10-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&at);
    std::fs::create_dir_all(&at).unwrap();
    at
}

fn written(dir: &Path, name: &str, text: &str) -> PathBuf {
    let at = dir.join(name);
    std::fs::write(&at, text).unwrap();
    at
}

/// The document `sysml export` writes for `file`.
fn exported(file: &Path) -> Vec<Value> {
    let out = sysml(&["export", file.to_str().unwrap()]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

/// `text`, exported and then imported as the notation: the text, and
/// what `import` said on the way.
fn there_and_back(dir: &Path, name: &str, text: &str) -> (String, String) {
    let source = written(dir, name, text);
    let json = dir.join(format!("{name}.json"));
    let out = sysml(&[
        "export",
        source.to_str().unwrap(),
        "-o",
        json.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = sysml(&["import", json.to_str().unwrap(), "-o", "-"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn named<'a>(objects: &'a [Value], name: &str) -> &'a Value {
    objects
        .iter()
        .find(|it| it["declaredName"] == name)
        .unwrap_or_else(|| panic!("`{name}` is written"))
}

fn says(text: &str, lines: &[&str]) {
    for line in lines {
        assert!(
            text.lines().any(|it| it.trim() == *line),
            "no line `{line}` in\n{text}"
        );
    }
}

/// One file is one root namespace and its ownership tree (KerML 10.2):
/// the document names nothing it owns that it does not carry -- not the
/// packages of the library the model was resolved against -- and its
/// `ownedRelationship`s run as the text did, what a declaration says of
/// itself before what is in its body, and what is implied after both.
#[test]
fn a_document_is_one_root_namespace_and_follows_the_text() {
    let dir = scratch("root");
    let file = written(
        &dir,
        "m.kerml",
        "package P {\n\tclassifier A;\n\tfeature g : A;\n\tclassifier B specializes A {\n\
         \t\tdoc /* d */\n\t\tfeature x : A [1] subsets g { doc /* e */ }\n\t}\n}\n",
    );
    let objects = exported(&file);
    let roots: Vec<&Value> = objects
        .iter()
        .filter(|it| it["@type"] == "Namespace")
        .collect();
    assert_eq!(roots.len(), 1);
    assert_eq!(
        roots[0]["ownedMember"],
        json!([{ "@id": named(&objects, "P")["@id"] }])
    );
    let carried = |id: &Value| objects.iter().find(|it| it["@id"] == id["@id"]);
    for object in &objects {
        for owned in object["ownedRelationship"].as_array().unwrap() {
            assert!(
                carried(owned).is_some(),
                "{} owns what is not here",
                object["@type"]
            );
        }
    }
    let order = |name: &str| -> Vec<String> {
        named(&objects, name)["ownedRelationship"]
            .as_array()
            .unwrap()
            .iter()
            .map(|owned| {
                let owned = carried(owned).unwrap();
                let implied = match owned["isImplied"] == true {
                    true => " (implied)",
                    false => "",
                };
                format!("{}{implied}", owned["@type"].as_str().unwrap())
            })
            .collect()
    };
    assert_eq!(
        order("B"),
        ["Subclassification", "OwningMembership", "FeatureMembership"]
    );
    assert_eq!(
        order("x"),
        [
            "FeatureTyping",
            "OwningMembership",
            "Subsetting",
            "OwningMembership",
            // `checkFeatureFeatureMembershipTypeFeaturing`
            "TypeFeaturing (implied)"
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// What the library has to be there to answer. `deriveUsageMayTimeVary`:
/// a usage may vary in time where the type that owns it specializes
/// `Occurrences::Occurrence` -- a part of a part, and not a part of a
/// package -- and `isVariable` is the same value, since the one
/// redefines the other. `x * 2.0` invokes `DataFunctions::'*'`, which
/// Table 5 lists as model-level evaluable, and is typed by nothing else.
#[test]
fn what_the_library_decides_is_derived_against_it() {
    let dir = scratch("derived");
    let file = written(
        &dir,
        "m.sysml",
        "package M {\n\tpart def V { part w : V; attribute m = 1.5 * 2.0; }\n\tpart v : V;\n}\n",
    );
    let objects = exported(&file);
    let (w, v) = (named(&objects, "w"), named(&objects, "v"));
    assert_eq!(w["mayTimeVary"], true);
    assert_eq!(w["isVariable"], true);
    assert_eq!(v["mayTimeVary"], false);
    assert_eq!(v["isVariable"], false);

    let times = objects
        .iter()
        .find(|it| it["@type"] == "OperatorExpression")
        .unwrap();
    assert!(times["instantiatedType"].is_object(), "{times}");
    assert_eq!(times["function"], times["instantiatedType"]);
    assert_eq!(times["isModelLevelEvaluable"], true);
    assert!(times["result"].is_object());
    assert_eq!(times["argument"].as_array().unwrap().len(), 2);
    // nothing with a value of 1..1 multiplicity that the model can say is
    // left null
    assert!(named(&objects, "m")["featureTarget"].is_object());
    let _ = std::fs::remove_dir_all(&dir);
}

/// "Export the model as closely as possible, informing the user of any
/// changes from the original model" (KerML 10.2): each of these was once
/// written back as something else without a word.
#[test]
fn what_is_written_back_says_what_the_model_said() {
    let dir = scratch("back");
    let (text, _) = there_and_back(
        &dir,
        "v.sysml",
        "package RT {\n\trequirement def R;\n\trequirement r : R;\n\
         \tverification def VP {\n\t\tobjective { verify r; }\n\t}\n}\n",
    );
    says(&text, &["verify r;"]);

    let (text, said) = there_and_back(
        &dir,
        "k.kerml",
        "package RK {\n\tclass B { feature f : B; feature x1; }\n\tbehavior Beh { out feature y; }\n\
         \tclass K {\n\t\tstep a : Beh; feature b : B;\n\t\tflow a.y to b.x1;\n\
         \t\tvar connector vc from a to b;\n\t}\n\tfeature b : B;\n\tfeature bf chains b.f;\n}\n",
    );
    says(
        &text,
        &[
            "flow from a.y to b.x1;",
            "var connector vc from a to b;",
            "feature bf chains b.f;",
        ],
    );
    assert!(!said.contains("not written"), "{said}");

    // a relationship stated in a package is a statement there, and no
    // heading of the package: `PackageDeclaration = 'package'
    // Identification`
    let (text, _) = there_and_back(
        &dir,
        "p.kerml",
        "package Classifiers {\n\tclassifier A;\n\tclassifier B;\n\
         \tspecialization Super subclassifier B specializes A;\n}\n",
    );
    says(
        &text,
        &[
            "package Classifiers {",
            "specialization Super subclassifier B specializes A;",
        ],
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A document of stored properties alone (`includesDerived = false`,
/// which the official serialization of the library is) says a
/// multiplicity and a value only as what is owned: both are written from
/// that. And where something cannot be written, the text says so where it
/// would have stood, as well as the list beside it.
#[test]
fn a_document_of_stored_properties_alone_is_written_from_what_is_owned() {
    let dir = scratch("stored");
    let source = written(
        &dir,
        "c.kerml",
        "package P {\n\tclassifier A { feature f : A [1..*] ordered; feature h : A; }\n\
         \tclassifier B specializes A { in feature g : A = h; }\n}\n",
    );
    let mut objects = exported(&source);
    for object in &mut objects {
        let kind = sysml_model::ElementKind::from_name(object["@type"].as_str().unwrap()).unwrap();
        let fields = object.as_object_mut().unwrap();
        fields.retain(|name, _| {
            name.starts_with('@') || kind.feature(name).is_some_and(|meta| !meta.derived)
        });
    }
    let stored = written(
        &dir,
        "stored.json",
        &Value::Array(objects.clone()).to_string(),
    );
    let out = sysml(&["import", stored.to_str().unwrap(), "-o", "-"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    says(
        &text,
        &["feature f : A [1..*] ordered;", "in feature g : A = h;"],
    );

    // a literal that lost its value cannot be written, and the bound it
    // was is marked rather than dropped
    for object in &mut objects {
        if object["@type"] == "LiteralInteger" {
            object.as_object_mut().unwrap().remove("value");
        }
    }
    let broken = written(&dir, "broken.json", &Value::Array(objects).to_string());
    let out = sysml(&["import", broken.to_str().unwrap(), "-o", "-"]);
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    says(
        &text,
        &["feature f : A //* not written: multiplicity */ ordered;"],
    );
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        said.contains("a multiplicity in f is not written"),
        "{said}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Several files are a project (KerML 10.1): written to a `.kpar`, each
/// root namespace is a model interchange file of its own beside the
/// `.project.json` and `.meta.json` 10.3 requires, the index leads from
/// each top-level name to its file, and the library the model refers to
/// is a project it uses. Each file reads back on its own where it refers
/// to nothing but the library.
#[test]
fn several_files_are_exported_as_a_project_archive() {
    let dir = scratch("kpar");
    let a = written(&dir, "a.sysml", "package A {\n\tpart def X;\n}\n");
    let b = written(&dir, "b.sysml", "package <BB> B {\n\tattribute def Y;\n}\n");
    let archive = dir.join("fleet.kpar");
    let out = sysml(&[
        "export",
        a.to_str().unwrap(),
        b.to_str().unwrap(),
        "-o",
        archive.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let read = sysml_cli::kpar::read(&std::fs::read(&archive).unwrap()).unwrap();
    assert_eq!(read.project["name"], "fleet");
    assert_eq!(read.project["version"], "0.0.0");
    let used: Vec<&str> = read.project["usage"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| it["resource"].as_str().unwrap())
        .collect();
    assert!(
        used.contains(&"https://www.omg.org/spec/SysML/20250201/Systems-Library.kpar"),
        "{used:?}"
    );
    assert_eq!(
        read.meta["index"],
        json!({ "A": "a.json", "B": "b.json", "BB": "b.json" })
    );
    assert_eq!(
        read.meta["metamodel"],
        "https://www.omg.org/spec/SysML/20250201"
    );
    assert!(read.meta["created"].as_str().unwrap().ends_with('Z'));
    let names: Vec<&str> = read.members.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["a.json", "b.json"]);
    // every model interchange file with the SHA-256 of it (Table 13)
    for (name, content) in &read.members {
        assert_eq!(
            read.meta["checksum"][name],
            json!({ "value": sysml_cli::kpar::sha256(content), "algorithm": "SHA256" })
        );
    }
    assert_eq!(read.meta["checksum"].as_object().unwrap().len(), 2);
    // and the version is the one it is told
    let versioned = dir.join("versioned.kpar");
    let out = sysml(&[
        "export",
        a.to_str().unwrap(),
        "--project-version",
        "2.1.0",
        "-o",
        versioned.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let told = sysml_cli::kpar::read(&std::fs::read(&versioned).unwrap()).unwrap();
    assert_eq!(told.project["version"], "2.1.0");
    for (name, content) in &read.members {
        let document: Vec<Value> = serde_json::from_slice(content).unwrap();
        let roots = document
            .iter()
            .filter(|it| it["@type"] == "Namespace")
            .count();
        assert_eq!(roots, 1, "{name} is one root namespace");
        let member = written(&dir, name, std::str::from_utf8(content).unwrap());
        let out = sysml(&["import", member.to_str().unwrap()]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // and a directory is given the same files
    let apart = dir.join("apart");
    std::fs::create_dir_all(&apart).unwrap();
    let out = sysml(&[
        "export",
        a.to_str().unwrap(),
        b.to_str().unwrap(),
        "-o",
        apart.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(apart.join("a.json").exists() && apart.join("b.json").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A project archive is read for what it holds: `check` of one of the
/// archives the standard publishes its libraries in loads the models in
/// it. Skipped when the release is not checked out.
#[test]
fn a_project_archive_of_the_notation_is_checked_like_its_files() {
    let archive = Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../vendor/sysml-v2-release/sysml.library.kpar/\
         Kernel_Data_Type_Library-1.1.0-dev.20260501.kpar",
    );
    if !archive.exists() {
        eprintln!("skipping: {} not checked out", archive.display());
        return;
    }
    let read = sysml_cli::kpar::read(&std::fs::read(&archive).unwrap()).unwrap();
    assert_eq!(read.project["name"], "Kernel Data Type Library");
    assert_eq!(read.members.len(), 3);
    assert_eq!(read.meta["index"]["ScalarValues"], "ScalarValues.kerml");
    // every archive of the release states a SHA-256 of each of its
    // models, and each is the checksum of the model it holds
    let mut checked = 0;
    for entry in std::fs::read_dir(archive.parent().unwrap()).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|it| it == "kpar") {
            let read = sysml_cli::kpar::read(&std::fs::read(&path).unwrap())
                .unwrap_or_else(|why| panic!("{}: {why}", path.display()));
            for (name, content) in &read.members {
                assert_eq!(
                    read.meta["checksum"][name]["value"],
                    sysml_cli::kpar::sha256(content).as_str(),
                    "{name}"
                );
                checked += 1;
            }
        }
    }
    assert!(checked >= 94, "{checked}");

    let out = sysml(&["--format", "json", "parse", archive.to_str().unwrap()]);
    // `parse` reads files as text and says so of an archive; `check`
    // loads what is in it
    assert!(!out.status.success());
    let out = sysml(&["--format", "json", "check", archive.to_str().unwrap()]);
    let said: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
    assert_eq!(said["ok"], true, "{said}");
    assert_eq!(said["parse_errors"], json!([]));
    // the names its three models write, every one resolved
    assert!(said["references"].as_u64().unwrap() > 50, "{said}");
    assert_eq!(said["unresolved"], json!([]));

    // what is not a project archive is refused for what it lacks
    let dir = scratch("not-kpar");
    let fake = written(&dir, "fake.kpar", "package P;");
    let out = sysml(&["check", fake.to_str().unwrap()]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("not a ZIP archive"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The archive `export` writes is one `import` reads: its model
/// interchange files as one document, since an element of one names those
/// of another, and as the notation where that is asked for.
#[test]
fn a_project_archive_written_is_imported() {
    let dir = scratch("kpar-imported");
    let a = written(&dir, "a.sysml", "package A { part def X; }\n");
    let b = written(&dir, "b.sysml", "package B { part x : A::X; }\n");
    let archive = dir.join("ab.kpar");
    let run = |args: &[&str]| {
        let out = sysml(args);
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        (out.status.success(), out.stdout, stderr)
    };
    let archive = archive.to_str().unwrap();
    let (ok, _, said) = run(&[
        "export",
        a.to_str().unwrap(),
        b.to_str().unwrap(),
        "-o",
        archive,
    ]);
    assert!(ok, "{said}");

    let (ok, out, said) = run(&["--format", "json", "import", archive]);
    assert!(ok, "{said}");
    let read: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(read["roots"], 2, "{read}");
    assert_eq!(read["counts"]["PartDefinition"], 1, "{read}");

    let back = dir.join("ab.sysml");
    let (ok, _, said) = run(&["import", archive, "-o", back.to_str().unwrap()]);
    assert!(ok, "{said}");
    let text = std::fs::read_to_string(&back).unwrap();
    assert!(text.contains("part x : A::X;"), "{text}");
    let (ok, _, said) = run(&["check", back.to_str().unwrap()]);
    assert!(ok, "{said}");

    // what reads only the notation says what does read it
    for command in ["check", "export", "stats"] {
        let (ok, _, said) = run(&[command, archive]);
        assert!(!ok, "{command}");
        assert!(said.contains("`sysml import` reads an archive"), "{said}");
    }

    // and an archive of the notation is counted, and not imported
    let notation = dir.join("n.kpar");
    std::fs::write(
        &notation,
        sysml_cli::kpar::zip(&[
            (
                ".project.json".to_string(),
                br#"{"name":"N","version":"1"}"#.to_vec(),
            ),
            (
                ".meta.json".to_string(),
                br#"{"index":{},"created":"c"}"#.to_vec(),
            ),
            ("a.sysml".to_string(), b"package A { part def X; }".to_vec()),
        ]),
    )
    .unwrap();
    let notation = notation.to_str().unwrap();
    let (ok, out, said) = run(&["--format", "json", "stats", notation]);
    assert!(ok, "{said}");
    let counted: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(counted["counts"]["PartDefinition"], 1, "{counted}");
    let (ok, _, said) = run(&["import", notation]);
    assert!(!ok);
    assert!(
        said.contains("`a.sysml` is in the textual notation"),
        "{said}"
    );

    // and one that holds both says which of them is not read
    let both = dir.join("both.kpar");
    let mut members = vec![
        (
            ".project.json".to_string(),
            br#"{"name":"N","version":"1"}"#.to_vec(),
        ),
        (
            ".meta.json".to_string(),
            br#"{"index":{},"created":"c"}"#.to_vec(),
        ),
    ];
    members.push(("a.sysml".to_string(), b"package A;".to_vec()));
    members.push(("b.json".to_string(), b"[]".to_vec()));
    std::fs::write(&both, sysml_cli::kpar::zip(&members)).unwrap();
    let (_, _, said) = run(&["check", both.to_str().unwrap()]);
    assert!(said.contains("`b.json` is a model in JSON"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A model that is not the one its archive's `.meta.json` took a checksum
/// of is not loaded: `check` says which file and what both checksums are,
/// and fails. The container's own CRC is of the file as it stands, and
/// says nothing against a file that was replaced.
#[test]
fn a_project_archive_whose_model_was_replaced_is_refused() {
    let dir = scratch("kpar-tampered");
    let a = written(&dir, "a.sysml", "package A {\n\tpart def X;\n}\n");
    let archive = dir.join("a.kpar");
    let out = sysml(&[
        "export",
        a.to_str().unwrap(),
        "-o",
        archive.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // the same archive around another model under the same name: the
    // notation, which `check` would load, where the checksum is of the
    // JSON that was written
    let read = sysml_cli::kpar::read(&std::fs::read(&archive).unwrap()).unwrap();
    let stated = read.meta["checksum"]["a.json"]["value"].clone();
    let mut meta = read.meta.clone();
    meta["checksum"] = json!({ "a.sysml": { "value": stated, "algorithm": "SHA256" } });
    meta["index"] = json!({ "A": "a.sysml" });
    let replaced = b"package A { part def Y; }\n".to_vec();
    let found = sysml_cli::kpar::sha256(&replaced);
    let tampered = dir.join("tampered.kpar");
    std::fs::write(
        &tampered,
        sysml_cli::kpar::zip(&[
            (
                ".project.json".to_string(),
                serde_json::to_vec(&read.project).unwrap(),
            ),
            (".meta.json".to_string(), serde_json::to_vec(&meta).unwrap()),
            ("a.sysml".to_string(), replaced),
        ]),
    )
    .unwrap();
    let out = sysml(&["check", tampered.to_str().unwrap()]);
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        said.contains("`a.sysml` is not the file its checksum was taken of"),
        "{said}"
    );
    assert!(said.contains(stated.as_str().unwrap()), "{said}");
    assert!(said.contains(&found), "{said}");

    // and with the checksum of the model that is there, it is loaded
    meta["checksum"]["a.sysml"]["value"] = json!(found);
    std::fs::write(
        &tampered,
        sysml_cli::kpar::zip(&[
            (
                ".project.json".to_string(),
                serde_json::to_vec(&read.project).unwrap(),
            ),
            (".meta.json".to_string(), serde_json::to_vec(&meta).unwrap()),
            (
                "a.sysml".to_string(),
                b"package A { part def Y; }\n".to_vec(),
            ),
        ]),
    )
    .unwrap();
    let out = sysml(&["check", tampered.to_str().unwrap()]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `deriveInvocationExpressionArgument`: "in an order corresponding to the
/// order of the input parameters of the instantiatedType that the
/// ownedFeatures redefine", and of a constructor, of its features --
/// whatever order the text names them in. And the function an operator
/// stands for is the library's of that name, evaluable or not.
#[test]
fn an_invocation_is_of_what_it_invokes_in_the_order_that_takes_it() {
    let dir = scratch("invoked");
    let file = written(
        &dir,
        "m.sysml",
        "package M {\n\
         \tprivate import ScalarValues::*;\n\
         \tcalc def Sub { in a : Real; in b : Real; a - b }\n\
         \tattribute def AD { attribute u : Real; attribute w : Real; }\n\
         \tattribute x = Sub(b = 1.5, a = 2.5);\n\
         \tattribute y = new AD(w = 1.5, u = 2.5);\n\
         \tattribute z = 3 [SI::kg];\n\
         \tattribute t = all AD;\n\
         \tattribute n = ~x;\n\
         }\n",
    );
    let objects = exported(&file);
    let by_id = |it: &Value| {
        objects
            .iter()
            .find(|object| object["@id"] == it["@id"])
            .unwrap_or_else(|| panic!("{it} is written"))
    };
    for kind in ["InvocationExpression", "ConstructorExpression"] {
        let of = objects.iter().find(|it| it["@type"] == kind).unwrap();
        let values: Vec<f64> = of["argument"]
            .as_array()
            .unwrap()
            .iter()
            .map(|it| by_id(it)["value"].as_f64().unwrap())
            .collect();
        assert_eq!(values, [2.5, 1.5], "{kind}");
    }
    for operator in ["[", "all", "~"] {
        let of = objects
            .iter()
            .find(|it| it["operator"] == operator)
            .unwrap();
        assert!(of["instantiatedType"]["@id"].is_string(), "`{operator}`");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A connection of two things has two ends, whatever says so: what the
/// library's `binaryConnections` brings in of its own is what the two
/// stand in the place of.
#[test]
fn a_connection_of_two_things_has_two_ends() {
    let dir = scratch("ends");
    let file = written(
        &dir,
        "m.sysml",
        "package M { part a; part b; connection c connect a to b; connect a to b; }\n",
    );
    let connections: Vec<Value> = exported(&file)
        .into_iter()
        .filter(|it| it["@type"] == "ConnectionUsage")
        .collect();
    assert_eq!(connections.len(), 2);
    for it in connections {
        assert_eq!(it["connectorEnd"].as_array().unwrap().len(), 2, "{it}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A name that resolves to nothing leaves a relationship out of the
/// document, and nothing in the document says so: `export` says it on
/// stderr. The document and the exit code are what they were.
#[test]
fn an_export_of_a_model_with_a_name_unresolved_says_so() {
    let dir = scratch("unresolved");
    let file = written(&dir, "m.sysml", "package P { part a : Nope; }\n");
    let out = sysml(&["export", file.to_str().unwrap()]);
    assert!(out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("warning: 1 name(s) in this model"), "{said}");
    assert!(serde_json::from_slice::<Value>(&out.stdout).is_ok());
    let file = written(&dir, "m.sysml", "package P { part a; }\n");
    let out = sysml(&["export", file.to_str().unwrap()]);
    assert!(out.status.success());
    assert!(out.stderr.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Writing over the model that was read would leave nothing of it.
#[test]
fn a_command_does_not_write_over_what_it_reads() {
    let dir = scratch("over");
    let text = "package P { part def A; }\n";
    let file = written(&dir, "m.sysml", text);
    let path = file.to_str().unwrap();
    let roundabout = format!("{}/./m.sysml", dir.display());
    let whole = dir.to_str().unwrap();
    for args in [
        vec!["export", path, "-o", path],
        vec!["export", path, "-o", &roundabout],
        vec!["diagram", whole, "-o", path],
        vec!["rustgen", path, "-o", path],
        vec!["import", path, "-o", path],
    ] {
        let out = sysml(&args);
        assert!(!out.status.success(), "{args:?}");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains("is one of the files to read"), "{said}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "{args:?}");
    }
    // a file beside it is nobody's source, there already or not
    let beside = dir.join("m.json");
    for _ in 0..2 {
        let out = sysml(&["export", path, "-o", beside.to_str().unwrap()]);
        assert!(out.status.success());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--format json` has a failure be a document too: a program is told
/// what `stderr` tells a person.
#[test]
fn a_failure_is_json_where_json_was_asked_for() {
    let dir = scratch("json-failure");
    let good = written(&dir, "good.sysml", "package G { part def A; }\n");
    let broken = written(&dir, "broken.sysml", "package P { part def ; } }\n");
    let dangling = written(&dir, "dangling.sysml", "package D { part a : Nope; }\n");
    let missing = dir.join("missing.sysml");
    let svg = dir.join("d.svg");
    let (good, broken, dangling, missing, svg) = (
        good.to_str().unwrap(),
        broken.to_str().unwrap(),
        dangling.to_str().unwrap(),
        missing.to_str().unwrap(),
        svg.to_str().unwrap(),
    );
    let nowhere = format!("{}/no/such/directory.json", dir.display());
    for (args, key) in [
        (vec!["export", missing], "unreadable"),
        (vec!["export", broken], "broken"),
        (vec!["export", good, "-o", &nowhere], "error"),
        (vec!["fmt", missing], "unreadable"),
        (vec!["fmt", good, broken], "broken"),
        (vec!["diagram", missing], "unreadable"),
        (vec!["diagram", good, "--internal", "Nope"], "error"),
        (vec!["diagram", good, "--skin", "nope"], "error"),
        (vec!["diagram", dangling, "-o", svg], "unresolved"),
        (vec!["rustgen", missing], "unreadable"),
        (vec!["rustgen", broken], "broken"),
        (vec!["rustgen", dangling], "unresolved"),
    ] {
        let out = sysml(&[&["--format", "json"], args.as_slice()].concat());
        assert!(!out.status.success(), "{args:?}");
        let said: Value =
            serde_json::from_slice(&out.stdout).unwrap_or_else(|why| panic!("{args:?}: {why}"));
        assert_eq!(said["command"], args[0], "{said}");
        assert_eq!(said["ok"], false, "{said}");
        assert!(said["unreadable"].is_array(), "{said}");
        let found = &said[key];
        assert!(
            !found.is_null() && *found != json!([]),
            "{args:?}, {key}: {said}"
        );
        assert!(!out.stderr.is_empty(), "{args:?}");
    }
    // and what does not fail writes what it is for
    let out = sysml(&["--format", "json", "fmt", good]);
    assert!(out.status.success());
    assert!(out.stdout.starts_with(b"package G"));
    let _ = std::fs::remove_dir_all(&dir);
}
