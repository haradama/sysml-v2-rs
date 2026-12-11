//! The command line where a file cannot be written or read, or would be
//! written over what it was made from -- and the files a directory or an
//! archive is given.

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
    let at = std::env::temp_dir().join(format!("sysml-cli-wrong-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&at);
    std::fs::create_dir_all(&at).unwrap();
    at
}

fn put(dir: &Path, name: &str, text: &str) -> String {
    let at = dir.join(name);
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(&at, text).unwrap();
    at.to_str().unwrap().to_string()
}

/// What a command that fails says on stderr.
fn refused(args: &[&str]) -> String {
    let out = sysml(args);
    assert!(!out.status.success(), "{args:?}");
    String::from_utf8(out.stderr).unwrap()
}

/// What a command answers a program with, whichever way it went.
fn answered(args: &[&str]) -> Value {
    let args: Vec<&str> = ["--format", "json"].iter().chain(args).copied().collect();
    serde_json::from_slice(&sysml(&args).stdout).unwrap()
}

#[test]
fn files_of_one_name_are_told_apart_in_a_directory() {
    let dir = scratch("apart");
    let one = put(&dir, "one/m.sysml", "package One;\n");
    let two = put(&dir, "two/m.sysml", "package Two;\n");
    let into = dir.join("out");
    std::fs::create_dir_all(&into).unwrap();
    let export = ["export", &one, &two, "-o", into.to_str().unwrap()];
    assert!(sysml(&export).status.success());
    let held = |name: &str| std::fs::read_to_string(into.join(name)).unwrap();
    assert!(held("m.json").contains("\"One\""));
    assert!(held("m-2.json").contains("\"Two\""));
    // and one that cannot be written is said
    std::fs::remove_file(into.join("m.json")).unwrap();
    std::fs::create_dir_all(into.join("m.json")).unwrap();
    assert!(refused(&export).contains("cannot write"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_archive_of_kerml_alone_says_so() {
    let dir = scratch("kerml");
    let file = put(&dir, "m.kerml", "package M { class C; }\n");
    let into = dir.join("m.kpar");
    let out = sysml(&["export", &file, "-o", into.to_str().unwrap()]);
    assert!(out.status.success());
    let archive = sysml_cli::kpar::read(&std::fs::read(&into).unwrap()).unwrap();
    assert_eq!(
        archive.meta["metamodel"],
        "https://www.omg.org/spec/KerML/20250201"
    );
    let nowhere = dir.join("nowhere/m.kpar");
    let why = refused(&["export", &file, "-o", nowhere.to_str().unwrap()]);
    assert!(why.contains("cannot write"), "{why}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_document_written_as_notation_is_reported_to_a_program() {
    let dir = scratch("notation");
    let json = json!([{ "@type": "Package", "@id": "p", "declaredName": "P" }]);
    let file = put(&dir, "m.json", &json.to_string());
    let into = dir.join("m.sysml");
    let said = answered(&["import", &file, "-o", into.to_str().unwrap()]);
    assert_eq!(said["ok"], true);
    assert_eq!(said["dialect"], "sysml");
    assert_eq!(std::fs::read_to_string(&into).unwrap(), "package P;\n");
    let nowhere = dir.join("nowhere/m.sysml");
    let why = refused(&["import", &file, "-o", nowhere.to_str().unwrap()]);
    assert!(why.contains("cannot write"), "{why}");
    // and one that cannot be read at all
    let file = put(&dir, "m.kpar", "no archive");
    let said = answered(&["import", &file]);
    assert_eq!(said["ok"], false);
    let why = said["unreadable"][0]["error"].as_str().unwrap();
    assert!(why.contains("not a ZIP archive"), "{why}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_document_that_needs_a_library_that_is_not_there_is_refused() {
    let dir = scratch("library");
    let json = json!([
        { "@type": "PartDefinition", "@id": "p", "ownedRelationship": [{ "@id": "s" }] },
        { "@type": "Subclassification", "@id": "s",
          "superclassifier": { "@id": "8bb0a6bf-9c65-4d1b-8d1c-000000000000" } },
    ]);
    let file = put(&dir, "m.json", &json.to_string());
    let out = Command::new(env!("CARGO_BIN_EXE_sysml"))
        .env("SYSML_LIBRARY_PATH", "/nowhere/library")
        .args(["--format", "json", "import", &file])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let said: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(said["unreadable"][0]["path"], "/nowhere/library");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nothing_is_written_over_what_it_was_made_from() {
    let dir = scratch("over");
    let json = put(&dir, "m.json", "{}");
    let model = put(&dir, "m.sysml", "package P;\n");
    for args in [
        ["import-rust", &json, "-o", &json].as_slice(),
        &["import-code", &json, "-o", &json],
        &["codegen", &model, "--lang", "python", "-o", &model],
    ] {
        let why = refused(args);
        assert!(why.contains("is one of the files to read"), "{why}");
    }
    // nor into a directory that is not there
    let nowhere = dir.join("nowhere/plan.json");
    let why = refused(&["import-code", "--schema", "-o", nowhere.to_str().unwrap()]);
    assert!(why.contains("cannot write"), "{why}");
    let _ = std::fs::remove_dir_all(&dir);
}
