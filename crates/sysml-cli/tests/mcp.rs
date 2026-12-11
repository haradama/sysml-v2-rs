//! The server as a client meets it: a session over the stdio transport,
//! and every way a call can be refused.

use std::io::{Cursor, Write};
use std::process::{Command, Stdio};

use serde_json::{json, Value};
use sysml_corpus::library;

/// Drive `serve` over the lines given and read the answers back.
fn session(lines: &[Value]) -> Vec<Value> {
    let input: String = lines
        .iter()
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    talk(&input)
}

/// Drive a server that was given the standard library.
///
/// The constraints the specification states are written against the
/// library, so a server without it is not asked them at all -- which is
/// the answer, and not a model that broke none of them.
fn with_library(library: &std::path::Path, lines: &[Value]) -> Vec<Value> {
    let input: String = lines
        .iter()
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    let mut server = sysml_cli::mcp::Server::new(Some(library));
    let mut out: Vec<u8> = Vec::new();
    sysml_cli::mcp::serve(&mut server, Cursor::new(input.as_bytes()), &mut out).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).expect("every answer is JSON"))
        .collect()
}

/// Drive a server that holds a project, the way a launcher starts one.
fn in_project(dir: &std::path::Path, lines: &[Value]) -> Vec<Value> {
    let input: String = lines
        .iter()
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    let mut server = sysml_cli::mcp::Server::with_project(None, Some(dir));
    let mut out: Vec<u8> = Vec::new();
    sysml_cli::mcp::serve(&mut server, Cursor::new(input.as_bytes()), &mut out).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).expect("every answer is JSON"))
        .collect()
}

/// Drive a server with no standard library.
///
/// Loading and resolving one is the whole of what starting a server
/// costs, and most of these tests are about the protocol, the shape of
/// an answer or a refusal rather than about a library name. The ones
/// that are about the library say so: `with_library` for a given one,
/// `Server::new(None)` for the copy built in.
fn talk(input: &str) -> Vec<Value> {
    let mut server = sysml_cli::mcp::Server::without_library(None);
    let mut out: Vec<u8> = Vec::new();
    sysml_cli::mcp::serve(&mut server, Cursor::new(input.as_bytes()), &mut out).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).expect("every answer is JSON"))
        .collect()
}

/// The JSON a tool answered with, out of its content.
fn answered(response: &Value) -> Value {
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .expect("a text content");
    serde_json::from_str(text).expect("the content is JSON")
}

fn call(name: &str, arguments: Value) -> Value {
    json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": name, "arguments": arguments },
    })
}

#[test]
fn a_client_handshakes_lists_and_calls() {
    let answers = session(&[
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
               "params": {"protocolVersion": "2024-11-05"}}),
        // a notification is told, not asked, and is not answered
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}),
    ]);
    assert_eq!(answers.len(), 3, "the notification drew no answer");

    // the version the client asked for is the one it is answered in
    assert_eq!(answers[0]["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(answers[0]["result"]["serverInfo"]["name"], "sysml-mcp");
    assert!(answers[0]["result"]["capabilities"]["tools"].is_object());
    // and the library and project as resources, the workflows as prompts:
    // 2024-11-05 has both, so they are said in the oldest revision too
    assert!(answers[0]["result"]["capabilities"]["resources"].is_object());
    assert!(answers[0]["result"]["capabilities"]["prompts"].is_object());
    // What reaches a model that has not called anything yet. A server
    // whose whole point is that the answer comes from the library rather
    // than from memory is worth nothing to a client that writes first
    // and asks later, so this is where it is told not to.
    let said = answers[0]["result"]["instructions"]
        .as_str()
        .expect("the client is told what the server is for");
    assert!(said.contains("`check`"), "{said}");
    assert!(said.contains("Before you write"), "{said}");
    // and the other half of the same failure: a model that answers a
    // question about the language from memory rather than from here
    assert!(said.contains("`notation`"), "{said}");
    assert!(said.contains("has not got it"), "{said}");
    assert_eq!(answers[1]["result"], json!({}));

    let tools: Vec<&str> = answers[2]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        tools,
        [
            "check",
            "visible_names",
            "outline",
            "generate_rust",
            "import_rust",
            "import_code",
            "notation",
            "generation_plan",
            "library_search",
            "relations",
            "find",
            "format",
            "definition",
            "references",
            "rename",
            "diagram",
            "impact",
            "trace",
            "export_json",
            "import_json",
            "api_projects",
            "api_branches",
            "api_commits",
            "api_elements"
        ]
    );
    // a client builds its call from the schema, so it has to be there
    assert!(answers[2]["result"]["tools"][1]["inputSchema"]["properties"]["line"].is_object());
}

#[test]
fn initialize_without_a_version_is_answered_in_ours() {
    let answers = session(&[json!({"jsonrpc": "2.0", "id": 1, "method": "initialize"})]);
    assert_eq!(answers[0]["result"]["protocolVersion"], "2025-06-18");
}

#[test]
fn check_answers_for_the_syntax_first_and_the_names_after() {
    // what does not parse is said to not parse, and nothing is claimed
    // about names in a tree that was never built
    let answers = session(&[call(
        "check",
        json!({ "text": "package P {\n\tpart def A;\n" }),
    )]);
    let found = answered(&answers[0]);
    assert_eq!(found["ok"], false);
    assert_eq!(found["parse_errors"][0]["line"], 3);
    assert!(found["parse_errors"][0]["message"].is_string());
    assert!(found["unresolved"].is_null());

    // and what parses is answered for by name
    let answers = session(&[call(
        "check",
        json!({ "text": "package P {\n\tpart def A;\n\tpart b : Missing;\n}\n" }),
    )]);
    let found = answered(&answers[0]);
    assert_eq!(found["ok"], false);
    assert_eq!(found["unresolved"][0]["name"], "Missing");
    assert_eq!(found["unresolved"][0]["line"], 3);
    assert_eq!(found["unresolved"][0]["column"], 11);
    assert_eq!(found["references"], 1);

    // a model with nothing wrong says so
    let answers = session(&[call(
        "check",
        json!({ "text": "package P {\n\tpart def A;\n\tpart b : A;\n}\n" }),
    )]);
    let found = answered(&answers[0]);
    assert_eq!(found["ok"], true);
    assert_eq!(found["resolved"], 1);
}

#[test]
fn a_file_is_read_from_disk_and_its_name_picks_the_dialect() {
    let dir = std::env::temp_dir().join("sysml-mcp-test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("read.kerml");
    std::fs::write(&path, "package P {\n\tclassifier A;\n}\n").unwrap();
    let answers = session(&[call("check", json!({ "path": path.to_str().unwrap() }))]);
    assert_eq!(answered(&answers[0])["ok"], true);

    // and a file that is not there is refused by name
    let answers = session(&[call("check", json!({ "path": "/nowhere/x.sysml" }))]);
    assert_eq!(answers[0]["result"]["isError"], true);
    assert!(answered(&answers[0])["error"]
        .as_str()
        .unwrap()
        .contains("cannot read"));
}

#[test]
fn visible_names_answers_for_the_point_it_is_asked_about() {
    let text = "package P {\n\tpart def Vehicle;\n\tpart def Wheel;\n\tpart car : \n}\n";
    let answers = session(&[call(
        "visible_names",
        json!({ "text": text, "line": 4, "column": 13 }),
    )]);
    let visible = answered(&answers[0]);
    let names: Vec<&str> = visible["visible"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"Vehicle"), "{names:?}");
    assert!(names.contains(&"Wheel"), "{names:?}");
    assert!(visible["visible"][0]["kind"].is_string());

    // a point the text does not reach is refused, not guessed at
    for (line, column) in [(99, 1), (1, 99), (0, 1), (1, 0)] {
        let answers = session(&[call(
            "visible_names",
            json!({ "text": text, "line": line, "column": column }),
        )]);
        assert_eq!(answers[0]["result"]["isError"], true, "{line}:{column}");
    }
}

#[test]
fn library_search_answers_out_of_the_library_it_was_given() {
    // with no library there is nothing to find, and saying so is the
    // honest answer
    let answers = session(&[call("library_search", json!({ "query": "Mass" }))]);
    assert_eq!(answered(&answers[0])["found"], json!([]));

    // the query and the limit are both optional, and the limit is capped
    let answers = session(&[call("library_search", json!({ "limit": 9000 }))]);
    assert_eq!(answered(&answers[0])["found"], json!([]));
}

#[test]
fn library_search_finds_what_the_library_declares() {
    let library = library();
    let mut server = sysml_cli::mcp::Server::new(Some(&library));
    let response = server
        .handle(&call(
            "library_search",
            json!({ "query": "massvalue", "limit": 3 }),
        ))
        .expect("a request is answered");
    let found = answered(&response);
    let first = &found["found"][0];
    assert!(
        first["name"].as_str().unwrap().contains("MassValue"),
        "{found}"
    );

    // what was asked for exactly comes first: searching `Natural` and
    // being handed two SI units before `ScalarValues::Natural` is an
    // answer that has to be read through rather than used
    let response = server
        .handle(&call(
            "library_search",
            json!({ "query": "natural", "limit": 3 }),
        ))
        .expect("a request is answered");
    assert_eq!(
        answered(&response)["found"][0]["name"],
        "ScalarValues::Natural",
        "{}",
        answered(&response)
    );
    assert!(first["kind"].is_string());
    assert!(first["documentation"].is_string());

    // and a model that names the library resolves against it
    let response = server
        .handle(&call(
            "check",
            json!({ "text": "package P {\n\tprivate import ScalarValues::*;\n\tattribute m : Real;\n}\n" }),
        ))
        .expect("a request is answered");
    assert_eq!(answered(&response)["ok"], true);
}

#[test]
fn what_the_server_cannot_do_it_says_rather_than_guesses() {
    let answers = session(&[
        json!({"jsonrpc": "2.0", "id": 1, "method": "no/such/method"}),
        call("no_such_tool", json!({})),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {}}),
        call("check", json!({})),
        call("visible_names", json!({ "text": "package P;\n" })),
    ]);
    assert_eq!(answers[0]["error"]["code"], -32601);
    // an unknown tool is the client's mistake, a refused call the model's
    assert_eq!(answers[1]["error"]["code"], -32602);
    assert_eq!(answers[2]["error"]["code"], -32602);
    assert!(answered(&answers[3])["error"]
        .as_str()
        .unwrap()
        .contains("`text` or `path`"));
    assert!(answered(&answers[4])["error"]
        .as_str()
        .unwrap()
        .contains("`line`"));
}

#[test]
fn a_line_that_is_not_a_message_does_not_end_the_session() {
    let answers = talk("not json at all\n\n{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"ping\"}\n");
    assert_eq!(answers.len(), 2, "the blank line was passed over");
    assert_eq!(answers[0]["error"]["code"], -32700);
    assert_eq!(answers[1]["id"], 7);

    // a message that is no request at all is passed over in silence
    assert!(talk("{\"jsonrpc\":\"2.0\"}\n").is_empty());
    assert!(talk("{\"method\":42}\n").is_empty());
}

#[test]
fn the_binary_speaks_it_over_its_own_stdio() {
    let binary = env!("CARGO_BIN_EXE_sysml");

    let out = Command::new(binary)
        .args(["mcp", "--help"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("Model Context Protocol"));

    let out = Command::new(binary)
        .args(["mcp", "--nonsense"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("unexpected argument"));

    // a library small enough to load in a test, said both ways a client
    // may say it
    let dir = std::env::temp_dir().join("sysml-mcp-library");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("tiny.sysml"),
        "package Tiny {\n\tpart def Widget;\n}\n",
    )
    .unwrap();
    for spoken in [vec!["--library", dir.to_str().unwrap()], vec![]] {
        let mut child = Command::new(binary)
            .arg("mcp")
            .args(&spoken)
            .env("SYSML_LIBRARY_PATH", &dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(
                b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":\
                  {\"name\":\"library_search\",\"arguments\":{\"query\":\"widget\"}}}\n",
            )
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        let answer: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(answered(&answer)["found"][0]["name"], "Tiny::Widget");
    }

    // and `--no-library` wins over both of those, for a client that
    // means to ask what a model says on its own terms
    let mut child = Command::new(binary)
        .args(["--no-library", "mcp"])
        .env("SYSML_LIBRARY_PATH", &dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":\
              {\"name\":\"library_search\",\"arguments\":{\"query\":\"widget\"}}}\n",
        )
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let answer: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(answered(&answer)["found"], json!([]));
}

/// A model is rarely one file. `alongside` names the others so that the
/// references between them resolve; without it the server would report
/// every one of them as a name it cannot find, which is the answer an
/// agent would act on.
#[test]
fn a_model_that_spans_files_is_checked_against_the_rest_of_it() {
    let dir = std::env::temp_dir().join("sysml-mcp-alongside");
    std::fs::create_dir_all(&dir).unwrap();
    let other = dir.join("parts.sysml");
    std::fs::write(&other, "package Parts {\n\tpart def Wheel;\n}\n").unwrap();
    let text = "package Car {\n\tprivate import Parts::*;\n\tpart w : Wheel;\n}\n";

    // on its own, `Wheel` is a name nothing answers to
    let alone = answered(&session(&[call("check", json!({ "text": text }))])[0]);
    assert_eq!(alone["ok"], false, "{alone}");
    assert!(
        alone["unresolved"]
            .as_array()
            .unwrap()
            .iter()
            .any(|u| u["name"] == "Wheel"),
        "{alone}"
    );

    // told where the rest of the model is, it resolves
    let together = answered(
        &session(&[call(
            "check",
            json!({ "text": text, "alongside": [other.to_str().unwrap()] }),
        )])[0],
    );
    assert_eq!(together["ok"], true, "{together}");

    // and the same file is what `visible_names` can see from inside it
    let names = answered(
        &session(&[call(
            "visible_names",
            json!({
                "text": text, "line": 3, "column": 13,
                "alongside": [other.to_str().unwrap()],
            }),
        )])[0],
    );
    assert!(
        names["visible"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["name"] == "Wheel"),
        "{names}"
    );

    // a companion that is not there is named, not passed over: a check
    // that quietly dropped it would answer about a different model
    for tool in ["check", "visible_names"] {
        let missing = session(&[call(
            tool,
            json!({ "text": text, "line": 1, "column": 1, "alongside": ["/nowhere/parts.sysml"] }),
        )]);
        assert_eq!(missing[0]["result"]["isError"], true, "{missing:?}");
        assert!(
            answered(&missing[0])["error"]
                .as_str()
                .unwrap()
                .contains("cannot read"),
            "{missing:?}"
        );
    }
}

/// JSON-RPC lets a server fall silent only for a notification. Anything
/// else that carries an id is waited on, so an answer has to come back
/// even when there is nothing sensible to answer.
#[test]
fn a_message_that_carries_an_id_is_always_answered() {
    // an id and no method: nothing to do, and something to say
    let answers = session(&[json!({"jsonrpc": "2.0", "id": 1})]);
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["error"]["code"], -32600);
    assert_eq!(answers[0]["id"], 1);

    // a method that is not a name is no method at all
    let answers = session(&[json!({"jsonrpc": "2.0", "id": 2, "method": 42})]);
    assert_eq!(answers[0]["error"]["code"], -32600);
    assert_eq!(answers[0]["id"], 2);

    // an empty batch is no request, and neither is a bare value
    for message in ["[]", "7"] {
        let answers = talk(&format!("{message}\n"));
        assert_eq!(answers.len(), 1, "{message}");
        assert_eq!(answers[0]["error"]["code"], -32600, "{message}");
        assert_eq!(answers[0]["id"], Value::Null, "{message}");
    }
}

/// A line of bytes that are not UTF-8 is not JSON either, and saying so
/// is the answer; ending the session would take down whatever else the
/// client had in flight.
#[test]
fn a_line_that_is_not_text_is_a_parse_error_not_the_end() {
    let mut server = sysml_cli::mcp::Server::without_library(None);
    let mut out: Vec<u8> = Vec::new();
    let mut input: Vec<u8> = b"\xff\xfe not text\n".to_vec();
    input.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"ping\"}\n");
    sysml_cli::mcp::serve(&mut server, Cursor::new(input), &mut out).unwrap();
    let answers: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(answers.len(), 2);
    assert_eq!(answers[0]["error"]["code"], -32700);
    assert_eq!(answers[1]["id"], 7, "the session went on");
}

/// A version this server cannot speak is not promised back.
#[test]
fn only_a_revision_the_server_speaks_is_echoed() {
    let answers = session(&[
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
               "params": {"protocolVersion": "2999-01-01"}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "initialize",
               "params": {"protocolVersion": "2025-03-26"}}),
    ]);
    assert_eq!(answers[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(answers[1]["result"]["protocolVersion"], "2025-03-26");
}

/// Where the library is, and whether there is one at all, decides how
/// much of an answer is worth believing -- so `check` says.
#[test]
fn check_says_which_library_it_answered_against() {
    let without = answered(&session(&[call("check", json!({ "text": "package P;\n" }))])[0]);
    assert!(without["library"].is_null(), "{without}");

    let dir = std::env::temp_dir().join("sysml-mcp-library-said");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("tiny.sysml"), "package Tiny {\n\tpart def W;\n}\n").unwrap();
    let mut server = sysml_cli::mcp::Server::new(Some(&dir));
    let response = server
        .handle(&call("check", json!({ "text": "package P;\n" })))
        .expect("a request is answered");
    assert_eq!(answered(&response)["library"], dir.to_str().unwrap());

    // and one that will not load falls back to the copy built in --
    // a path that is not there, and a file that will not open. The
    // warning goes to the launcher's log; what the client is told is
    // which library actually answered, so a wrong path costs it the
    // library it meant rather than every name in its model.
    let built_in = format!("built in ({})", sysml_stdlib::RELEASE);
    let mut nowhere = sysml_cli::mcp::Server::new(Some(std::path::Path::new("/nowhere/library")));
    let response = nowhere
        .handle(&call("check", json!({ "text": "package P;\n" })))
        .expect("a request is answered");
    assert_eq!(answered(&response)["library"], built_in);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let shut = std::env::temp_dir().join("sysml-mcp-library-shut");
        std::fs::create_dir_all(&shut).unwrap();
        let hidden = shut.join("hidden.sysml");
        std::fs::write(&hidden, "package Hidden;\n").unwrap();
        std::fs::set_permissions(&hidden, std::fs::Permissions::from_mode(0o000)).unwrap();
        let mut server = sysml_cli::mcp::Server::new(Some(&shut));
        let response = server
            .handle(&call("check", json!({ "text": "package P;\n" })))
            .expect("a request is answered");
        assert_eq!(answered(&response)["library"], built_in);
        std::fs::set_permissions(&hidden, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
}

/// The reference counts cover every file the check opened, so the
/// findings do too -- each under the path of the file it is in. An
/// `alongside` file whose own names resolve to nothing must not be
/// counted and then left out, or the answer would read `ok` with a
/// reference missing from it.
#[test]
fn a_finding_in_a_companion_file_is_reported_under_its_own_path() {
    let dir = std::env::temp_dir().join("sysml-mcp-companion");
    std::fs::create_dir_all(&dir).unwrap();
    let other = dir.join("parts.sysml");
    std::fs::write(&other, "package Parts {\n\tpart w : Nowhere;\n}\n").unwrap();
    let text = "package Car {\n\tpart def Body;\n}\n";

    let found = answered(
        &session(&[call(
            "check",
            json!({ "text": text, "alongside": [other.to_str().unwrap()] }),
        )])[0],
    );
    assert_eq!(found["ok"], false, "{found}");
    assert_eq!(found["references"], 1, "{found}");
    assert_eq!(found["unresolved"][0]["name"], "Nowhere", "{found}");
    assert_eq!(found["unresolved"][0]["path"], other.to_str().unwrap());
    assert_eq!(found["unresolved"][0]["line"], 2, "{found}");

    // and a syntax error in one is placed in that file, not in this one
    std::fs::write(&other, "package Parts {\n\tpart w : ;\n").unwrap();
    let found = answered(
        &session(&[call(
            "check",
            json!({ "text": text, "alongside": [other.to_str().unwrap()] }),
        )])[0],
    );
    assert_eq!(found["ok"], false, "{found}");
    assert_eq!(found["parse_errors"][0]["path"], other.to_str().unwrap());
}

/// A directory of model files, emptied first so a run does not read what
/// the last one left.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A model of any size is spread over files, and a call that has to
/// restate all of them is one a client gets wrong: a file left out reads
/// as a page of unresolved names, and what the client believes then is
/// that the model is broken.
#[test]
fn a_project_is_the_model_a_call_that_names_no_source_is_about() {
    let dir = scratch("sysml-mcp-project");
    std::fs::write(
        dir.join("parts.sysml"),
        "package Parts {\n\tpart def Wheel;\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("car.sysml"),
        "package Car {\n\tprivate import Parts::*;\n\tpart w : Wheel;\n}\n",
    )
    .unwrap();

    // `Wheel` is declared in one file and used in the other, so it
    // resolving at all is the proof that both were opened -- it and the
    // path the import writes are the two references there are
    let answer = answered(&in_project(&dir, &[call("check", json!({}))])[0]);
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["references"], 2, "{answer}");
    assert_eq!(answer["project"], dir.display().to_string(), "{answer}");
}

/// The file a call brings replaces the one on disk rather than joining
/// it. Added beside it, every declaration in it would be made twice.
#[test]
fn a_file_the_call_brings_stands_in_for_the_one_on_disk() {
    let dir = scratch("sysml-mcp-overlay");
    std::fs::write(
        dir.join("parts.sysml"),
        "package Parts {\n\tpart def Wheel;\n}\n",
    )
    .unwrap();
    let car = dir.join("car.sysml");
    std::fs::write(
        &car,
        "package Car {\n\tprivate import Parts::*;\n\tpart w : Wheel;\n}\n",
    )
    .unwrap();

    let edited = "package Car {\n\tprivate import Parts::*;\n\tpart w : Wheel;\n\tpart b : NoSuchThing;\n}\n";
    let answer = answered(
        &in_project(
            &dir,
            &[call(
                "check",
                json!({ "path": car.to_str().unwrap(), "text": edited, "name": car.to_str().unwrap() }),
            )],
        )[0],
    );

    // the edit is what was checked: the import's path, `Wheel` and
    // `NoSuchThing`, and not the references the copy on disk would have
    // brought with it
    assert_eq!(answer["references"], 3, "{answer}");
    let unresolved = answer["unresolved"].as_array().unwrap();
    assert_eq!(unresolved.len(), 1, "{answer}");
    assert_eq!(unresolved[0]["name"], "NoSuchThing", "{answer}");
    // and the sibling on disk still answers for `Wheel`
    assert_eq!(answer["resolved"], 2, "{answer}");
}

/// ... however the call spells the file. A name relative to the project's
/// root is the project's file, though the server runs somewhere else:
/// compared against the project's files as written it would match none
/// of them, and the copy on disk would be loaded beside the edit -- so an
/// edit deleting a definition another file uses would be answered `ok`.
#[test]
fn a_file_the_call_brings_stands_in_however_it_is_spelled() {
    let dir = scratch("sysml-mcp-overlay-spelled");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(
        dir.join("lib.sysml"),
        "package Lib {\n\tpart def Wheel;\n\tpart def Axle;\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("sub/car.sysml"),
        "package Car {\n\tprivate import Lib::*;\n\tpart w : Wheel;\n\tpart x : Axle;\n}\n",
    )
    .unwrap();
    let without_axle = "package Lib {\n\tpart def Wheel;\n}\n";
    // `path` beside the text says what `name` does: passed over, the file
    // on disk was read as well as the text that replaces it
    for (said, name) in [
        ("name", "lib.sysml"),
        ("name", "./lib.sysml"),
        ("path", "lib.sysml"),
        ("path", dir.join("lib.sysml").to_str().unwrap()),
    ] {
        let mut arguments = json!({ "text": without_axle });
        arguments[said] = json!(name);
        let answer = answered(&in_project(&dir, &[call("check", arguments)])[0]);
        assert_eq!(answer["ok"], false, "{name}: {answer}");
        let unresolved: Vec<&str> = answer["unresolved"]
            .as_array()
            .unwrap()
            .iter()
            .map(|it| it["name"].as_str().unwrap())
            .collect();
        assert_eq!(unresolved, ["Axle"], "{name}: {answer}");
    }

    // and a file named twice among the others is loaded once, as is one
    // that is also the call's own: loaded twice, every definition in it
    // was declared twice and every count doubled
    let lib = dir.join("lib.sysml");
    let car = dir.join("sub/car.sysml");
    let answer = answered(
        &in_project(
            &dir,
            &[call(
                "check",
                json!({
                    "path": lib.to_str().unwrap(),
                    "alongside": [lib.to_str().unwrap(), car.to_str().unwrap(), car.to_str().unwrap()],
                }),
            )],
        )[0],
    );
    assert_eq!(answer["references"], 3, "{answer}");
    assert_eq!(answer["resolved"], 3, "{answer}");
}

/// A name that reaches the wrong kind of thing is said to, and is not
/// offered an import or another spelling: neither would mend it.
#[test]
fn a_name_of_the_wrong_kind_of_thing_says_so() {
    let mut server = sysml_cli::mcp::Server::new(None);
    let answer = answered(
        &server
            .handle(&call(
                "check",
                json!({ "text": "package P {\n\tpart def A;\n\tpart b :> A;\n}\n" }),
            ))
            .unwrap(),
    );
    let unresolved = answer["unresolved"].as_array().unwrap();
    assert_eq!(unresolved.len(), 1, "{answer}");
    assert!(
        unresolved[0]["wrong_kind"]
            .as_str()
            .is_some_and(|it| it.contains("`PartDefinition`")),
        "{answer}"
    );
    assert!(unresolved[0].get("declared_as").is_none(), "{answer}");
}

/// The agent asking these questions is the one writing the files.
#[test]
fn the_project_is_read_again_after_it_changes() {
    let dir = scratch("sysml-mcp-refresh");
    let car = dir.join("car.sysml");
    std::fs::write(&car, "package Car {\n\tpart def Wheel;\n}\n").unwrap();
    assert_eq!(
        answered(&in_project(&dir, &[call("check", json!({}))])[0])["ok"],
        true
    );

    std::fs::write(&car, "package Car {\n\tpart w : NoSuchThing;\n}\n").unwrap();
    let answer = answered(&in_project(&dir, &[call("check", json!({}))])[0]);
    assert_eq!(answer["ok"], false, "{answer}");
}

/// A position is in a file, and a project is a great many of them.
#[test]
fn a_position_has_to_name_the_file_it_is_in() {
    let dir = scratch("sysml-mcp-position");
    std::fs::write(
        dir.join("car.sysml"),
        "package Car {\n\tpart def Wheel;\n}\n",
    )
    .unwrap();

    let refused = in_project(
        &dir,
        &[call("visible_names", json!({ "line": 1, "column": 1 }))],
    );
    assert_eq!(refused[0]["result"]["isError"], true, "{refused:?}");
    assert!(
        answered(&refused[0])["error"]
            .as_str()
            .unwrap()
            .contains("a position is in a file"),
        "{refused:?}"
    );
}

/// With no project and no source there is nothing to answer about, and
/// the refusal says both ways out rather than only the one.
#[test]
fn a_call_with_nothing_to_answer_about_says_both_ways_out() {
    let refused = session(&[call("check", json!({}))]);
    assert_eq!(refused[0]["result"]["isError"], true, "{refused:?}");
    let why = answered(&refused[0])["error"].as_str().unwrap().to_string();
    assert!(why.contains("`text` or `path`"), "{why}");
    assert!(why.contains("--project"), "{why}");
}

/// Re-reading a model file answers a different question: what a
/// definition inherits is not written in the text.
#[test]
fn an_outline_says_what_a_definition_inherits_as_well_as_what_it_declares() {
    let text = "package P {\n\tpart def Source;\n\tpart def Car :> Source {\n\t\tpart w : Source;\n\t}\n}\n";
    let outline = answered(&session(&[call("outline", json!({ "text": text, "depth": 3 }))])[0]);
    let package = &outline["elements"][0];
    assert_eq!(package["kind"], "Package", "{outline}");
    let car = package["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|it| it["name"] == "P::Car")
        .expect("the definition is described");
    // what the text says it specializes, and where it is written
    assert_eq!(car["specializes"][0], "P::Source", "{car}");
    assert_eq!(car["line"], 3, "{car}");
    // and what is inside it, with the type resolved to its full name
    assert_eq!(car["members"][0]["name"], "P::Car::w", "{car}");
    assert_eq!(car["members"][0]["type"], "P::Source", "{car}");

    // depth is what stops it: a level past it is named, not described
    let shallow = answered(&session(&[call("outline", json!({ "text": text, "depth": 1 }))])[0]);
    assert!(shallow["elements"][0]["members"][0]["members"].is_null());

    // a directed feature says which way it goes: an action's parameters
    // are half of what its signature is
    let action = answered(
        &session(&[call(
            "outline",
            json!({
                "text": "package P {\n\tattribute def Metres;\n\taction def Go {\n\t\tin speed : Metres;\n\t}\n}\n",
                "depth": 3,
            }),
        )])[0],
    );
    let parameter = &action["elements"][0]["members"][1]["members"][0];
    assert_eq!(parameter["name"], "P::Go::speed", "{action}");
    assert_eq!(parameter["direction"], "in", "{action}");

    // and a definition's inherited features are asked for, not assumed
    let deep = answered(
        &session(&[call(
            "outline",
            json!({ "text": text, "within": "P::Car", "depth": 1, "inherited": true }),
        )])[0],
    );
    assert!(
        deep["elements"][0]["members"]
            .as_array()
            .unwrap()
            .iter()
            .any(|it| it["name"] == "P::Car::w"),
        "{deep}"
    );
}

/// A name in the standard library is something to look at before it is
/// used, and doing so needs no model of one's own.
#[test]
fn an_outline_describes_the_library_with_no_model_at_all() {
    let library = library();
    let mut server = sysml_cli::mcp::Server::new(Some(&library));
    let described = answered(
        &server
            .handle(&call(
                "outline",
                json!({ "within": "Parts::Part", "depth": 1 }),
            ))
            .expect("a request is answered"),
    );
    let part = &described["elements"][0];
    assert_eq!(part["kind"], "PartDefinition", "{described}");
    assert_eq!(part["specializes"][0], "Items::Item", "{described}");

    // a name nothing answers to is refused, not guessed at
    let refused = server
        .handle(&call("outline", json!({ "within": "Parts::NoSuchThing" })))
        .expect("a request is answered");
    assert_eq!(refused["result"]["isError"], true, "{refused}");

    // and with neither a model nor a name there is nothing to describe
    let nothing = server
        .handle(&call("outline", json!({})))
        .expect("a request is answered");
    assert_eq!(nothing["result"]["isError"], true, "{nothing}");
}

/// The skeleton is the generator's to write; the gaps are not. What
/// comes back second is the work list.
#[test]
fn generate_rust_says_what_the_model_left_for_a_person() {
    // `->reduce` names a function like any other name, which has to be in
    // scope -- the corpus imports `ControlFunctions::forAll` for the same --
    // and this session reads no library
    let text = "package P {\n\
                \tcalc def reduce { in xs; in f; }\n\
                \tcalc def max { in a; in b; }\n\
                \tattribute def Metres;\n\
                \tabstract calc def Fade {\n\t\tin heat : Metres;\n\t\treturn : Metres;\n\t}\n\
                \tcalc def Odd {\n\t\tin xs : Metres[*];\n\t\treturn : Metres = xs->reduce max;\n\t}\n\
                }\n";
    let answer = answered(&session(&[call("generate_rust", json!({ "text": text }))])[0]);
    assert!(answer["rust"].as_str().unwrap().contains("pub trait Fade"));

    let open = answer["open"].as_array().unwrap();
    let trait_left = open
        .iter()
        .find(|it| it["kind"] == "trait")
        .expect("the abstract definition is on the list");
    assert_eq!(trait_left["sysml"], "Fade", "{answer}");
    assert!(trait_left["rust"].as_str().unwrap().contains("Fade"));
    let todo = open
        .iter()
        .find(|it| it["kind"] == "todo")
        .expect("the untranslatable formula is on the list");
    assert_eq!(todo["sysml"], "Odd", "{answer}");
    // the model's own words, so what has to be written is stated
    assert!(todo["why"].as_str().unwrap().contains("reduce"), "{answer}");

    // a state machine's decisions are the same kind of debt, under a
    // name of their own because they come with defaults
    let machine = answered(
        &session(&[call(
            "generate_rust",
            json!({ "text": "package P {\n\tstate def Machine {\n\t\tentry; then off;\n\t\tstate off;\n\t\tstate on;\n\t\ttransition first off then on;\n\t}\n}\n" }),
        )])[0],
    );
    assert_eq!(machine["open"][0]["kind"], "hooks", "{machine}");
    assert_eq!(machine["open"][0]["rust"], "MachineHooks", "{machine}");

    // and what has no generated shape at all is named rather than left
    // to be found by reading the file for comments
    let dropped = answered(
        &session(&[call(
            "generate_rust",
            json!({ "text": "package P {\n\tpart def Car {\n\t\tport p;\n\t}\n}\n" }),
        )])[0],
    );
    assert_eq!(dropped["open"][0]["kind"], "skipped", "{dropped}");
    assert_eq!(dropped["open"][0]["sysml"], "Car", "{dropped}");
}

/// Generated code would quietly be missing whatever the model misspelt,
/// so a model that does not resolve is refused rather than written from.
#[test]
fn generate_rust_refuses_a_model_that_does_not_resolve() {
    let refused = session(&[call(
        "generate_rust",
        json!({ "text": "package P {\n\tpart def Car { attribute a : NoSuchType; }\n}\n" }),
    )]);
    assert_eq!(refused[0]["result"]["isError"], true, "{refused:?}");
    let why = answered(&refused[0])["error"].as_str().unwrap().to_string();
    assert!(why.contains("NoSuchType"), "{why}");
    assert!(why.contains("check"), "{why}");
}

/// Nor is a model the parser could only guess at: every name in it may
/// resolve, and what it declares is still not what was written.
#[test]
fn generate_rust_refuses_a_model_that_does_not_parse() {
    let refused = session(&[call(
        "generate_rust",
        json!({ "text": "package P { part def A { attribute y : ScalarValues::Real = ; } part def C;" }),
    )]);
    assert_eq!(refused[0]["result"]["isError"], true, "{refused:?}");
    let why = answered(&refused[0])["error"].as_str().unwrap().to_string();
    assert!(why.contains("does not parse"), "{why}");
}

/// The mapping from a Rust API to SysML is not obvious, and a model that
/// gets it wrong says so only when the generated code will not compile.
#[test]
fn import_rust_states_a_crate_and_says_what_it_could_not() {
    let fixture = std::path::Path::new("../sysml-rust/tests/fixtures/inventory_store.rustdoc.json");
    let Ok(json) = std::fs::read_to_string(fixture) else {
        return; // the fixture belongs to the crate that owns the importer
    };

    // from a path, against the library, so the answer can say whether
    // every name in what it wrote resolves
    {
        let library = library();
        let mut server = sysml_cli::mcp::Server::new(Some(&library));
        let imported = answered(
            &server
                .handle(&call(
                    "import_rust",
                    json!({ "rustdoc": fixture.to_str().unwrap(), "package": "Warehouse" }),
                ))
                .expect("a request is answered"),
        );
        assert!(imported["sysml"]
            .as_str()
            .unwrap()
            .contains("package Warehouse"));
        assert_eq!(imported["checked"]["ok"], true, "{}", imported["checked"]);
        // and what had no SysML shape is named rather than missing
        assert!(!imported["skipped"].as_array().unwrap().is_empty());
    }

    // or written out in the call
    let inline = answered(&session(&[call("import_rust", json!({ "json": json }))])[0]);
    // the notation says which language it is about rather than being
    // Rust's own, so a model bound to another language is written the
    // same way
    let written = inline["sysml"].as_str().unwrap();
    assert!(written.contains("metadata def code"), "{written:.400}");
    assert!(
        written.contains(":>> writtenIn = \"rust\";"),
        "{written:.400}"
    );

    // with neither, the refusal says what writes the file
    let refused = session(&[call("import_rust", json!({}))]);
    assert_eq!(refused[0]["result"]["isError"], true, "{refused:?}");
    assert!(
        answered(&refused[0])["error"]
            .as_str()
            .unwrap()
            .contains("cargo +nightly rustdoc"),
        "{refused:?}"
    );

    // and a file that is not rustdoc's is refused by the importer
    for bad in [
        json!({ "json": "not json" }),
        json!({ "rustdoc": "/nowhere.json" }),
    ] {
        let refused = session(&[call("import_rust", bad)]);
        assert_eq!(refused[0]["result"]["isError"], true, "{refused:?}");
    }
}

/// What `import_rust` reads off rustdoc, any reader of any language may
/// say as JSON -- the caller included, for a language no tool reads yet
/// -- and the answer is checked the same way.
#[test]
fn import_code_states_any_language_from_a_surface() {
    let surface = json!({
        "language": "python",
        "module": "inventory",
        "items": [
            { "kind": "record", "name": "StockQuery", "path": "inventory.StockQuery",
              "fields": [ { "name": "sku", "type": "String" },
                          { "name": "warehouses", "type": "Integer", "multiplicity": "many" } ] },
            { "kind": "interface", "name": "InventoryStore", "path": "inventory.InventoryStore",
              "methods": [ { "name": "get_stock", "path": "inventory.InventoryStore.get_stock",
                             "receiver": "self", "fallible": true,
                             "parameters": [ { "name": "query", "type": "StockQuery" } ],
                             "result": { "type": "StockQuery" } } ] },
            { "kind": "function", "name": "count", "path": "inventory.count",
              "parameters": [ { "name": "of", "type": "Basket" } ] }
        ]
    });

    // the JSON itself, as an object, against the library
    let library = library();
    let mut server = sysml_cli::mcp::Server::new(Some(&library));
    let imported = answered(
        &server
            .handle(&call(
                "import_code",
                json!({ "surface": surface, "package": "Warehouse" }),
            ))
            .expect("a request is answered"),
    );
    let written = imported["sysml"].as_str().unwrap();
    assert!(written.contains("package Warehouse {"), "{written}");
    assert!(written.contains(":>> writtenIn = \"python\";"), "{written}");
    assert!(written.contains("action def GetStock {"), "{written}");
    assert!(
        written.contains("attribute warehouses : Integer[*];"),
        "{written}"
    );
    assert_eq!(imported["checked"]["ok"], true, "{}", imported["checked"]);
    // a signature naming what the surface never declared is refused
    // and named, so the package resolves rather than dangling
    assert_eq!(
        imported["skipped"],
        json!(["inventory.count -- names `Basket`, which the surface does not declare"])
    );

    // the same JSON as text, and from a file
    let as_text = answered(
        &session(&[call(
            "import_code",
            json!({ "surface": surface.to_string() }),
        )])[0],
    );
    assert!(as_text["sysml"]
        .as_str()
        .unwrap()
        .contains("package InventoryApi {"));
    let dir = std::env::temp_dir().join("sysml-mcp-import-code");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("inventory.surface.json");
    std::fs::write(&path, surface.to_string()).unwrap();
    let from_file = answered(
        &session(&[call(
            "import_code",
            json!({ "path": path.to_str().unwrap() }),
        )])[0],
    );
    assert_eq!(from_file["sysml"], as_text["sysml"]);

    // the tool's own schema is the surface's, so a client builds the call
    // from what a front end's author reads; its definitions sit where a
    // `$ref` in it points
    let listed = session(&[json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})]);
    let tool = listed[0]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "import_code")
        .expect("the tool is listed");
    let schema = &tool["inputSchema"];
    assert!(
        schema["properties"]["surface"]["properties"]["items"].is_object(),
        "{schema}"
    );
    assert!(schema["$defs"].is_object(), "{schema}");
    assert!(
        schema["properties"]["surface"].get("$defs").is_none(),
        "{schema}"
    );
    assert!(
        schema["properties"]["surface"].get("$schema").is_none(),
        "{schema}"
    );

    // with neither, the refusal says what to give
    let refused = session(&[call("import_code", json!({}))]);
    assert_eq!(refused[0]["result"]["isError"], true, "{refused:?}");
    assert!(
        answered(&refused[0])["error"]
            .as_str()
            .unwrap()
            .contains("--schema"),
        "{refused:?}"
    );
    // and what is not a surface is refused by name, however it came
    for bad in [
        json!({ "surface": "not json" }),
        json!({ "surface": { "language": "python" } }),
        json!({ "surface": { "language": "python", "module": "m", "colour": "blue" } }),
        json!({ "path": "/nowhere.surface.json" }),
        json!({ "path": path.with_file_name("bad.json").to_str().unwrap() }),
    ] {
        std::fs::write(path.with_file_name("bad.json"), "{ \"module\": 1 }").unwrap();
        let refused = session(&[call("import_code", bad.clone())]);
        assert_eq!(refused[0]["result"]["isError"], true, "{bad}: {refused:?}");
    }
}

/// Modelling a system of any size means asking whether the concept is
/// already there, and the answer is not in the library.
#[test]
fn a_search_can_be_asked_of_the_model_as_well_as_the_library() {
    let text = "package P {\n\tpart def PowerSource;\n}\n";

    let mine = answered(
        &session(&[call(
            "library_search",
            json!({ "query": "powersource", "scope": "model", "text": text }),
        )])[0],
    );
    assert_eq!(mine["found"][0]["name"], "P::PowerSource", "{mine}");
    assert_eq!(mine["found"][0]["kind"], "PartDefinition", "{mine}");

    // both scopes answer from one call, and the library half of it is
    // empty here because nothing in it is called that
    let both = answered(
        &session(&[call(
            "library_search",
            json!({ "query": "powersource", "scope": "both", "text": text }),
        )])[0],
    );
    assert_eq!(both["found"].as_array().unwrap().len(), 1, "{both}");

    // asking about a model without giving one is refused
    let refused = session(&[call(
        "library_search",
        json!({ "query": "powersource", "scope": "model" }),
    )]);
    assert_eq!(refused[0]["result"]["isError"], true, "{refused:?}");
}

/// One file of a project that cannot be read is not the answer being
/// about a different model without saying so.
#[test]
fn a_project_file_that_cannot_be_read_is_left_out_and_said_so() {
    let dir = scratch("sysml-mcp-unreadable");
    std::fs::write(
        dir.join("car.sysml"),
        "package Car {\n\tpart def Wheel;\n}\n",
    )
    .unwrap();
    let locked = dir.join("locked.sysml");
    std::fs::write(&locked, "package Locked {}\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    }
    if std::fs::read_to_string(&locked).is_ok() {
        return; // running as root, and there is nothing to prove
    }

    // nor is a directory of it
    let below = dir.join("below");
    std::fs::create_dir_all(&below).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&below, std::fs::Permissions::from_mode(0o000)).unwrap();
    }

    // the rest of the project is still the model
    let answer = answered(&in_project(&dir, &[call("check", json!({}))])[0]);
    assert_eq!(answer["ok"], true, "{answer}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&below, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// Beyond every name resolving, the specification states constraints a
/// model has to satisfy, and `check` runs them.
#[test]
fn check_runs_the_constraints_the_specification_states() {
    let library = library();
    // a control node at the top of a file is wrong in two ways the
    // specification names: a control node is composite, and what owns
    // one is an action
    let broken = answered(
        &with_library(
            &library,
            &[call("check", json!({ "text": "action a;\njoin j;\n" }))],
        )[0],
    );
    assert_eq!(broken["ok"], false, "{broken}");
    // the names still all resolve: this is the other half of the answer
    assert_eq!(
        broken["unresolved"].as_array().unwrap().len(),
        0,
        "{broken}"
    );
    assert_eq!(broken["rules"]["asked"], true, "{broken}");
    let violations = broken["rules"]["violations"].as_array().unwrap();
    let named: Vec<&str> = violations
        .iter()
        .map(|it| it["rule"].as_str().unwrap())
        .collect();
    assert_eq!(
        named,
        [
            "validateControlNodeOwningType",
            "validateControlNodeIsComposite"
        ],
        "{broken}"
    );
    assert!(violations.iter().all(|it| it["element"] == "j"), "{broken}");
    assert!(violations[1]["says"]
        .as_str()
        .unwrap()
        .contains("composite"));

    // and a model that breaks none of them says so, with a count of
    // what could not be asked at all
    let sound = answered(
        &with_library(
            &library,
            &[call("check", json!({ "text": "part def Car;\n" }))],
        )[0],
    );
    assert_eq!(sound["ok"], true, "{sound}");
    assert_eq!(sound["rules"]["asked"], true, "{sound}");
    assert_eq!(sound["rules"]["violations"], json!([]), "{sound}");
    assert!(
        sound["rules"]["unevaluated"].as_u64().unwrap() > 0,
        "{sound}"
    );
    for (count, named) in [
        ("unevaluated", "unevaluated_rules"),
        ("partly", "partly_rules"),
    ] {
        let rules = sound["rules"][named].as_array().unwrap();
        assert_eq!(sound["rules"][count], rules.len(), "{sound}");
        assert!(
            rules
                .iter()
                .all(|it| it["rule"].is_string() && it["why"].is_string()),
            "{sound}"
        );
    }
}

/// The same model, checked by a server that was given no library: the
/// constraints are not put at all, and the answer says so rather than
/// reporting a model that broke none of them.
///
/// This is what the constraints are worth without the library they are
/// written against -- `validateControlNodeOwningType` is about an
/// `ActionDefinition` the model reaches through `Actions::Action` --
/// and an agent reading an empty `violations` as a clean bill is
/// reading a question that was never asked.
#[test]
fn without_the_library_the_constraints_are_not_put_at_all() {
    let answer = answered(&session(&[call("check", json!({ "text": "action a;\njoin j;\n" }))])[0]);
    assert_eq!(answer["rules"]["asked"], false, "{answer}");
    assert_eq!(answer["rules"]["violations"], json!([]), "{answer}");
    assert_eq!(answer["rules"]["held"], 0, "{answer}");
}

/// A root package of one's own under a name the standard library has
/// already taken is reported, the way the command line and the language
/// server report it.
///
/// Both sides still resolve -- each name is read on the side of the
/// library boundary it was written on -- so this is not an unresolved
/// name and not a broken constraint. It is the third thing `check` has
/// to say, and the MCP server used not to say it at all: an agent
/// writing `package Parts` of its own was told the model was sound.
/// A name declared twice is answered where it is declared again, with
/// which name and where the first is -- what an agent needs to fix it.
#[test]
fn check_says_which_name_is_declared_again_and_where_first() {
    let library = library();
    let said = answered(
        &with_library(
            &library,
            &[call(
                "check",
                json!({ "text": "package P {\n\tpart def A;\n\tpart def A;\n}\n", "name": "twice.sysml" }),
            )],
        )[0],
    );
    let violations = said["rules"]["violations"].as_array().unwrap();
    assert_eq!(violations.len(), 1, "{said}");
    let repeat = &violations[0];
    assert_eq!(repeat["rule"], "validateNamespaceDistinguishibility");
    assert_eq!(repeat["line"], 3, "{said}");
    assert!(repeat["detail"].as_str().unwrap().contains("`A`"), "{said}");
    assert!(
        repeat["first"].as_str().unwrap().ends_with(":2:11"),
        "{said}"
    );
}

#[test]
fn check_reports_a_root_package_named_after_a_library_one() {
    let library = library();
    let answer = answered(
        &with_library(
            &library,
            &[call(
                "check",
                json!({ "text": "package Parts {\n\tpart def Mine;\n}\n" }),
            )],
        )[0],
    );
    let collisions = answer["collisions"].as_array().unwrap();
    assert_eq!(collisions.len(), 1, "{answer}");
    assert!(
        collisions[0]["message"]
            .as_str()
            .unwrap()
            .contains("standard library"),
        "{answer}"
    );
    // it is placed the way every other finding is
    assert_eq!(collisions[0]["line"], 1, "{answer}");
    assert!(collisions[0]["column"].is_number(), "{answer}");
}

/// And a model with a name that resolves to nothing is not asked them
/// either: a constraint put to a model with a hole in it answers about
/// the hole.
#[test]
fn a_dangling_name_stops_the_constraints_before_they_complain_about_the_hole() {
    let library = library();
    let answer = answered(
        &with_library(
            &library,
            &[call(
                "check",
                json!({ "text": "part def Boiler {\n\tref part pump : NoSuchType;\n\tconnect pump to nothingHere;\n}\n" }),
            )],
        )[0],
    );
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(
        !answer["unresolved"].as_array().unwrap().is_empty(),
        "{answer}"
    );
    assert_eq!(answer["rules"]["asked"], false, "{answer}");
    assert_eq!(answer["rules"]["violations"], json!([]), "{answer}");
}

/// Asked for nothing in particular, `notation` answers what there is to
/// ask about -- which is what a caller with prose in front of it needs
/// before it can ask anything more precise.
#[test]
fn notation_lists_what_it_can_show() {
    let answers = session(&[call("notation", json!({}))]);
    let found = answered(&answers[0]);
    let listed = found["constructs"].as_array().expect("a list");
    let named: Vec<&str> = listed.iter().map(|it| it["of"].as_str().unwrap()).collect();
    assert!(named.contains(&"requirement"), "{named:?}");
    assert!(named.contains(&"state"), "{named:?}");
    // the list is for choosing from, so each says when it is wanted
    assert!(listed.iter().all(|it| it["when"].is_string()), "{found}");
    // and none of them carries its example, which is what makes the
    // list something a caller can read at all
    assert!(listed.iter().all(|it| it["sysml"].is_null()), "{found}");
}

/// Asked about one, it answers the example -- and the example is SysML
/// the toolchain agrees with, which is the whole point of shipping one.
#[test]
fn notation_shows_an_example_that_checks() {
    let answers = session(&[call("notation", json!({ "of": "Requirement" }))]);
    let found = answered(&answers[0]);
    assert_eq!(found["of"], "requirement", "asking is not case-sensitive");
    let example = found["sysml"].as_str().expect("an example");
    assert!(example.contains("requirement def"), "{example}");

    let library = library();
    let mut server = sysml_cli::mcp::Server::new(Some(&library));
    let response = server
        .handle(&call("check", json!({ "text": example })))
        .expect("a request is answered");
    let said = answered(&response);
    assert_eq!(said["ok"], true, "{said}");
    assert_eq!(said["rules"]["violations"], json!([]), "{said}");
}

/// Asked about something it has no example of, it says so and says what
/// it does have, rather than answering with silence.
#[test]
fn notation_asked_for_what_it_has_not_got_says_what_it_has() {
    let answers = session(&[call("notation", json!({ "of": "class diagram" }))]);
    assert_eq!(answers[0]["result"]["isError"], true);
    let why = answered(&answers[0])["error"].as_str().unwrap().to_string();
    assert!(why.contains("class diagram"), "{why}");
    assert!(why.contains("requirement"), "{why}");
}

/// A server told where no library is has one anyway: the copy built into
/// the binary.
///
/// An agent's launcher often has nowhere to put a path -- `.mcp.json`
/// names a command and little else -- and a server that answers
/// `library_search` with nothing reads as "the library does not declare
/// that", which is a wrong answer rather than a missing one.
#[test]
fn a_server_told_nothing_answers_out_of_the_copy_built_in() {
    let mut server = sysml_cli::mcp::Server::new(None);
    let found = answered(
        &server
            .handle(&call("library_search", json!({ "query": "MassValue" })))
            .expect("a request is answered"),
    );
    assert!(
        found["found"]
            .as_array()
            .unwrap()
            .iter()
            .any(|it| it["name"] == "ISQBase::MassValue"),
        "{found}"
    );

    // and it says so, since which library answered decides how much of
    // an answer is worth believing
    let said = answered(
        &server
            .handle(&call("check", json!({ "text": "package P;\n" })))
            .expect("a request is answered"),
    );
    assert_eq!(
        said["library"],
        format!("built in ({})", sysml_stdlib::RELEASE),
        "{said}"
    );
}

/// A library of two documented definitions, for the searches that are
/// about what a definition says rather than what it is called.
///
/// Written under a directory of the caller's own: three tests wrote the
/// same file at once, and a server started between one test's truncate
/// and its write read an empty library and searched it for nothing.
fn saying_library(under: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("sysml-mcp-documented-{under}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("tiny.sysml"),
        "package Tiny {\n\
         \tattribute def Widget { doc /* a thing that spins */ }\n\
         \tattribute def Spinner {\n\
         \t\tdoc /* also a thing that spins, and called a widget in the trade */\n\
         \t}\n\
         }\n",
    )
    .unwrap();
    dir
}

/// Searching the documentation is how a caller finds a definition whose
/// name it does not know, which is the position anybody transcribing a
/// specification is in.
#[test]
fn library_search_can_look_at_what_a_definition_says() {
    let dir = saying_library("says");
    let mut server = sysml_cli::mcp::Server::new(Some(&dir));
    let found = answered(
        &server
            .handle(&call(
                "library_search",
                json!({ "query": "spins", "in": "documentation" }),
            ))
            .expect("a request is answered"),
    );
    assert_eq!(found["searched"], "documentation");
    let named: Vec<&str> = found["found"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| it["name"].as_str().unwrap())
        .collect();
    // the shorter documentation first: the one that is mostly about it
    assert_eq!(named, ["Tiny::Widget", "Tiny::Spinner"]);
}

/// And it looks there by itself when nothing is named what was asked
/// for. An empty answer reads as "the library does not have one", which
/// is what sends a model off to invent its own.
#[test]
fn a_name_that_finds_nothing_falls_back_to_the_documentation() {
    let dir = saying_library("falls-back");
    let mut server = sysml_cli::mcp::Server::new(Some(&dir));

    // a name it does know is answered as a name, and says so
    let found = answered(
        &server
            .handle(&call("library_search", json!({ "query": "widget" })))
            .expect("a request is answered"),
    );
    assert_eq!(found["searched"], "names");
    assert_eq!(found["found"][0]["name"], "Tiny::Widget");

    // one it does not is answered out of the documentation
    let found = answered(
        &server
            .handle(&call("library_search", json!({ "query": "spins" })))
            .expect("a request is answered"),
    );
    assert_eq!(found["searched"], "documentation");
    assert_eq!(found["found"][0]["name"], "Tiny::Widget");

    // and one that is in neither is still nothing, said as a name
    // search, since that is the question that was asked
    let found = answered(
        &server
            .handle(&call("library_search", json!({ "query": "torque" })))
            .expect("a request is answered"),
    );
    assert_eq!(found["searched"], "documentation");
    assert_eq!(found["found"], json!([]));
}

/// Asked for both, the names come first and nothing is listed twice.
#[test]
fn both_puts_the_names_first_and_says_each_once() {
    let dir = saying_library("both");
    let mut server = sysml_cli::mcp::Server::new(Some(&dir));
    let found = answered(
        &server
            .handle(&call(
                "library_search",
                json!({ "query": "widget", "in": "both" }),
            ))
            .expect("a request is answered"),
    );
    let named: Vec<&str> = found["found"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| it["name"].as_str().unwrap())
        .collect();
    assert_eq!(named, ["Tiny::Widget", "Tiny::Spinner"]);
}

/// The model can be searched the same way, and what the model says is
/// kept apart from what the library says only by `scope`.
#[test]
fn the_model_is_searched_by_what_it_says_too() {
    let dir = std::env::temp_dir().join("sysml-mcp-documented-project");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("model.sysml"),
        "package App {\n\tpart def Pump { doc /* moves the coolant round */ }\n}\n",
    )
    .unwrap();
    let answers = in_project(
        &dir,
        &[call(
            "library_search",
            json!({ "query": "coolant", "scope": "model" }),
        )],
    );
    let found = answered(&answers[0]);
    assert_eq!(found["searched"], "documentation");
    assert_eq!(found["found"][0]["name"], "App::Pump");
}

/// A name that resolved to nothing is answered with what it might have
/// meant, which is two different answers: a name declared somewhere is a
/// right name nothing imported, and a name declared nowhere is a wrong
/// one with a right one beside it. Told only that both missed, a client
/// has to work that out one name at a time.
#[test]
fn check_says_what_a_name_that_missed_might_have_meant() {
    let declared = answered(
        &session(&[call(
            "check",
            json!({ "text": "package Q { part def Wheel; }\n\
                             package P { part def Car { part w : Wheel; } }\n" }),
        )])[0],
    );
    let missed = &declared["unresolved"][0];
    assert_eq!(missed["name"], "Wheel", "{declared}");
    assert_eq!(missed["declared_as"][0], "Q::Wheel", "{declared}");
    assert!(missed["did_you_mean"].is_null(), "{declared}");

    let misspelt = answered(
        &session(&[call(
            "check",
            json!({ "text": "package P { part def Wheel; part def Car { part w : Wheeel; } }\n" }),
        )])[0],
    );
    let missed = &misspelt["unresolved"][0];
    assert_eq!(missed["did_you_mean"][0], "P::Wheel", "{misspelt}");
    assert!(missed["declared_as"].is_null(), "{misspelt}");
}

/// A search that finds an alias says what it is an alias for, and
/// answers about the thing rather than about the name: an agent handed
/// `Rueda` and nothing else would write it and mean nothing by it.
#[test]
fn a_search_that_finds_an_alias_says_what_it_stands_for() {
    let dir = std::env::temp_dir().join("sysml-mcp-alias");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("model.sysml"),
        "package P {\n\
         \tpart def Wheel { doc /* the round one */ }\n\
         \talias Rueda for Wheel;\n\
         }\n",
    )
    .unwrap();
    let answers = in_project(
        &dir,
        &[call(
            "library_search",
            json!({ "query": "Rueda", "scope": "model" }),
        )],
    );
    let found = answered(&answers[0]);
    let first = &found["found"][0];
    assert_eq!(first["name"], "P::Rueda", "{found}");
    assert_eq!(first["alias_for"], "P::Wheel", "{found}");
    assert_eq!(first["kind"], "PartDefinition", "{found}");
    // and what the thing itself says, since the alias says nothing
    assert_eq!(first["documentation"], "the round one", "{found}");
}

/// The plan says what a model implies for code, in no language in
/// particular -- and says the things a reader of the SysML would have to
/// guess at.
#[test]
fn generation_plan_says_what_the_model_implies() {
    // with the library, since what `ScalarValues::String` bottoms out in
    // is a question about the library and not about the model
    let answers = with_library(
        &library(),
        &[call(
            "generation_plan",
            json!({ "text": "package Cars {\n\
                         \tpart def Wheel;\n\
                         \tpart def Car {\n\
                         \t\tpart wheels : Wheel[4];\n\
                         \t\tref part spare : Wheel;\n\
                         \t\tattribute name : ScalarValues::String;\n\
                         \t}\n\
                         }\n" }),
        )],
    );
    let plan = answered(&answers[0]);
    let car = plan["definitions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|it| it["of"] == "Cars::Car")
        .expect("the model's own definitions are planned");
    assert_eq!(car["shape"], "record", "{car}");

    let wheels = &car["features"][0];
    assert_eq!(wheels["name"], "wheels");
    assert_eq!(wheels["kind"], "PartUsage");
    assert_eq!(wheels["type"], "Cars::Wheel");
    // four of them, exactly: an array and not a list
    assert_eq!(wheels["multiplicity"]["lower"], 4, "{wheels}");
    assert_eq!(wheels["multiplicity"]["upper"], 4, "{wheels}");
    // the car is made of them
    assert_eq!(wheels["composite"], true, "{wheels}");
    // and the model said nothing about uniqueness, which is the
    // specification saying they are unique
    assert_eq!(wheels["unique"], true, "{wheels}");

    // a `ref part` is referred to rather than owned, which is the
    // difference between a field and a pointer in most languages
    let spare = &car["features"][1];
    assert_eq!(spare["composite"], false, "{spare}");

    // and what a library type bottoms out in, which its name does not say
    let name = &car["features"][2];
    assert_eq!(name["primitive"], "String", "{name}");
}

/// `within` plans one definition instead of the whole model, which is
/// how a caller writes a file at a time.
#[test]
fn generation_plan_can_be_asked_about_one_definition() {
    let answers = session(&[call(
        "generation_plan",
        json!({
            "text": "package P { part def A; part def B; }\n",
            "within": "P::B",
        }),
    )]);
    let plan = answered(&answers[0]);
    let named: Vec<&str> = plan["definitions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| it["of"].as_str().unwrap())
        .collect();
    assert_eq!(named, ["P::B"], "{plan}");
}

/// The plan the server hands over says whether the model behind it
/// resolves, since a feature whose type resolved to nothing arrives
/// with no type at all.
#[test]
fn a_plan_over_the_protocol_says_whether_the_model_resolves() {
    let answers = session(&[call(
        "generation_plan",
        json!({ "text": "package P { part def Tank { attribute fuel : MassValu; } }\n" }),
    )]);
    let plan = answered(&answers[0]);
    assert_eq!(plan["checked"]["ok"], false, "{plan}");
    assert_eq!(plan["checked"]["unresolved"][0], "MassValu", "{plan}");
}

/// A model that makes one of every link `relations` and `find` name, with
/// one requirement nothing verifies and one function nothing is allocated.
const LINKED: &str = "\
package Linked {
    part def Engine;
    part def BigEngine :> Engine;
    part def Car { part engine : Engine; }
    requirement <'R-1'> fast;
    requirement <'R-2'> cheap;
    action drive { action start; action go; first start then go; }
    part car : Car {
        part :>> engine : BigEngine;
        part wheel;
        connect engine to wheel;
    }
    allocate drive.go to car.engine;
    satisfy fast by car.engine;
    verification <'T-1'> fastTest { objective { verify fast; } }
}
package User {
    private import Linked::*;
    part spare : Engine;
}
";

/// The links of one element out of a `relations` answer, as
/// `relation other-name` pairs.
fn links(answer: &Value, side: &str) -> Vec<String> {
    answer[side]
        .as_array()
        .unwrap_or_else(|| panic!("no `{side}` in {answer}"))
        .iter()
        .map(|it| {
            format!(
                "{} {}",
                it["relation"].as_str().unwrap(),
                it["element"]["name"].as_str().unwrap()
            )
        })
        .collect()
}

/// `verify requirement r : R;` declares what it verifies, and what is
/// verified by it is `R`.
#[test]
fn a_requirement_verified_where_it_is_declared_is_the_one_it_is_of() {
    let text = "package P { requirement def R; \
                verification t { objective { verify requirement r : R; } } }";
    let mut server = sysml_cli::mcp::Server::new(None);
    let asked = call("relations", json!({ "text": text, "element": "P::R" }));
    let answer = answered(&server.handle(&asked).expect("a request is answered"));
    assert!(
        links(&answer, "incoming").contains(&"verifies P::t".to_string()),
        "{answer}"
    );
}

#[test]
fn relations_says_what_an_element_is_linked_to_both_ways() {
    let mut server = sysml_cli::mcp::Server::new(None);
    let mut ask = |element: &str| {
        answered(
            &server
                .handle(&call(
                    "relations",
                    json!({ "text": LINKED, "element": element }),
                ))
                .expect("a request is answered"),
        )
    };

    // asked by its short name, the way a trace matrix names it
    let fast = ask("R-1");
    assert_eq!(fast["element"]["name"], "Linked::fast", "{fast}");
    let incoming = links(&fast, "incoming");
    assert!(
        incoming.contains(&"satisfies Linked::car::engine".to_string()),
        "{fast}"
    );
    assert!(
        incoming.contains(&"verifies Linked::fastTest".to_string()),
        "{fast}"
    );
    assert_eq!(fast["incoming"][0]["at"], "model.sysml:14", "{fast}");

    let engine = ask("Linked::car::engine");
    let outgoing = links(&engine, "outgoing");
    for expected in [
        "satisfies Linked::fast",
        "typed_by Linked::BigEngine",
        "redefines Linked::Car::engine",
        "connected_to Linked::car::wheel",
    ] {
        assert!(
            outgoing.contains(&expected.to_string()),
            "{expected} missing from {engine}"
        );
    }
    assert!(
        links(&engine, "incoming").contains(&"allocated_to Linked::drive::go".to_string()),
        "{engine}"
    );

    let big = ask("Linked::BigEngine");
    assert!(
        links(&big, "outgoing").contains(&"specializes Linked::Engine".to_string()),
        "{big}"
    );
    assert!(links(&ask("Linked::drive::start"), "outgoing")
        .contains(&"then Linked::drive::go".to_string()));

    // who uses a definition, across packages and through an import
    let users = links(&ask("Linked::Engine"), "incoming");
    for expected in [
        "specializes Linked::BigEngine",
        "typed_by Linked::Car::engine",
        "typed_by User::spare",
    ] {
        assert!(
            users.contains(&expected.to_string()),
            "{expected} missing from {users:?}"
        );
    }
    assert!(links(&ask("User"), "outgoing").contains(&"imports Linked".to_string()));
}

#[test]
fn relations_refuses_a_name_that_is_nothing() {
    let answers = session(&[call(
        "relations",
        json!({ "text": LINKED, "element": "Nope" }),
    )]);
    assert_eq!(answers[0]["result"]["isError"], true, "{answers:?}");
    let answers = session(&[call("relations", json!({ "text": LINKED }))]);
    assert_eq!(answers[0]["result"]["isError"], true, "{answers:?}");
}

#[test]
fn find_filters_by_kind_namespace_name_and_a_missing_link() {
    let mut server = sysml_cli::mcp::Server::new(None);
    let mut find = |filters: Value| -> Vec<String> {
        let mut arguments = filters;
        arguments["text"] = json!(LINKED);
        let found = answered(&server.handle(&call("find", arguments)).expect("answered"));
        found["found"]
            .as_array()
            .unwrap_or_else(|| panic!("{found}"))
            .iter()
            .map(|it| it["name"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(
        find(json!({ "kind": "requirement" })),
        ["Linked::fast", "Linked::cheap"]
    );
    assert_eq!(
        find(json!({ "kind": "PartDef" })),
        ["Linked::Engine", "Linked::BigEngine", "Linked::Car"]
    );
    assert_eq!(
        find(json!({ "kind": "RequirementUsage", "without": "verifies" })),
        ["Linked::cheap"]
    );
    assert_eq!(
        find(
            json!({ "kind": "ActionUsage", "within": "Linked::drive", "without": "allocated_to" })
        ),
        ["Linked::drive::start"]
    );
    assert_eq!(find(json!({ "query": "R-2" })), ["Linked::cheap"]);
    assert_eq!(find(json!({ "within": "User" })), ["User::spare"]);
    assert_eq!(find(json!({ "kind": "PartUsage", "limit": 1 })).len(), 1);
}

/// The links `LINKED` makes none of: a satisfaction that is negated or
/// names no feature, a perform, a subsetting, a reference subsetting, a
/// bare mention, and a KerML conjugation.
const LINKED_OTHERWISE: &str = "\
package Other {
    part def Engine;
    requirement <'R-1'> fast { doc /* Quick enough. */ }
    action drive;
    part car {
        part engine : Engine;
        assert not satisfy fast by engine;
        perform drive;
    }
    part bus { satisfy fast; }
    part spare :> car;
    ref part link ::> car;
    attribute top = car;
    connect (car, spare, link);
}
package Twin { requirement <'R-1'> slow; }
";

#[test]
fn relations_names_every_other_link_and_find_says_what_is_documented() {
    let mut server = sysml_cli::mcp::Server::new(None);
    let mut ask = |arguments: Value| {
        answered(
            &server
                .handle(&call("relations", arguments))
                .expect("a request is answered"),
        )
    };

    let fast = links(
        &ask(json!({ "text": LINKED_OTHERWISE, "element": "Other::fast" })),
        "incoming",
    );
    assert_eq!(
        fast,
        [
            "does_not_satisfy Other::car::engine",
            // `satisfy` without `by` is said by what it is written in
            "satisfies Other::bus",
        ]
    );
    let car = ask(json!({ "text": LINKED_OTHERWISE, "element": "Other::car" }));
    assert!(
        links(&car, "outgoing").contains(&"performs Other::drive".to_string()),
        "{car}"
    );
    let incoming = links(&car, "incoming");
    for expected in [
        "subsets Other::spare",
        "references Other::link",
        "mentions Other::top",
    ] {
        assert!(
            incoming.contains(&expected.to_string()),
            "{expected} missing from {incoming:?}"
        );
    }
    // a connection of three ends is not a link between two of them
    assert!(
        !incoming.iter().any(|it| it.starts_with("connected_to")),
        "{incoming:?}"
    );

    let conjugated = ask(json!({
        "text": "package K { type A; type B conjugates A; type C ~ A; type D disjoint from A; }",
        "name": "k.kerml",
        "element": "K::A",
    }));
    assert_eq!(
        links(&conjugated, "incoming"),
        [
            "conjugates K::B",
            "conjugates K::C",
            // a relationship there is no name for here is only a mention
            "mentions K::D",
        ]
    );

    // a short name two requirements share names neither of them
    let shared = server
        .handle(&call(
            "relations",
            json!({ "text": LINKED_OTHERWISE, "element": "R-1" }),
        ))
        .expect("a request is answered");
    assert_eq!(shared["result"]["isError"], true, "{shared}");
    let said = shared["result"]["content"][0]["text"].as_str().unwrap();
    assert!(said.contains("Other::fast, Twin::slow"), "{said}");

    let found = answered(
        &server
            .handle(&call(
                "find",
                json!({ "text": LINKED_OTHERWISE, "kind": "Requirement" }),
            ))
            .expect("answered"),
    );
    assert_eq!(found["total"], 2, "{found}");
    assert_eq!(
        found["found"][0]["documentation"], "Quick enough.",
        "{found}"
    );
    assert!(found["found"][1].get("documentation").is_none(), "{found}");
}

/// A column is characters, as the command line's text report counts it
/// and as `visible_names` takes it back: were the JSON to count bytes,
/// a finding after a wide character would be placed columns away from the
/// same finding in the terminal.
#[test]
fn a_column_is_counted_in_characters_both_ways() {
    let text = "package P {\n\tpart def A;\n\tpart x : 'é😀名'; part y : Missing;\n}\n";
    let found = answered(&session(&[call("check", json!({ "text": text }))])[0]);
    let missing = found["unresolved"]
        .as_array()
        .unwrap()
        .iter()
        .find(|it| it["name"] == "Missing")
        .expect("the unresolved name is reported")
        .clone();
    assert_eq!(missing["line"], 3, "{found}");
    assert_eq!(missing["column"], 27, "{found}");
    assert_eq!(missing["end_column"], 34, "{found}");

    // and the place a finding gives is a place `visible_names` takes
    let visible = answered(
        &session(&[call(
            "visible_names",
            json!({ "text": text, "line": 3, "column": 27 }),
        )])[0],
    );
    assert!(
        visible["visible"]
            .as_array()
            .unwrap()
            .iter()
            .any(|it| it["name"] == "A"),
        "{visible}"
    );
    // a column past the last character of the line is refused, as one
    // past the last byte was
    let past = session(&[call(
        "visible_names",
        json!({ "text": "part 'é';", "line": 1, "column": 11 }),
    )]);
    assert_eq!(past[0]["result"]["isError"], true, "{past:?}");
}

/// A violation is placed as the command line places one -- path, line
/// and column -- and its element is named the way it has to be written.
#[test]
fn a_violation_says_where_it_is_and_names_its_element_writably() {
    let library = library();
    let text = "package P {\n\tpart 'é😀' { objective o2; }\n}\n";
    let said = answered(&with_library(&library, &[call("check", json!({ "text": text }))])[0]);
    let violation = &said["rules"]["violations"][0];
    assert_eq!(violation["element"], "P::'é😀'::o2", "{said}");
    assert_eq!(violation["path"], "model.sysml", "{said}");
    assert_eq!(violation["line"], 2, "{said}");
    assert_eq!(violation["column"], 24, "{said}");
}

/// An argument of the wrong type was read as absent: `alongside` given
/// one path as a string checked the model without it, and `text` given
/// as a number answered about something else.
#[test]
fn an_argument_of_the_wrong_type_is_refused_not_ignored() {
    for (arguments, about) in [
        (
            json!({ "text": "part def A;", "alongside": "lib.sysml" }),
            "alongside",
        ),
        (
            json!({ "text": "part def A;", "alongside": [7] }),
            "alongside",
        ),
        (json!({ "text": 42 }), "text"),
        (json!({ "text": "part def A;", "name": false }), "name"),
        (json!({ "path": ["a.sysml"] }), "path"),
    ] {
        let answers = session(&[call("check", arguments.clone())]);
        assert_eq!(answers[0]["result"]["isError"], true, "{arguments}");
        let why = answered(&answers[0])["error"].as_str().unwrap().to_string();
        assert!(why.contains(&format!("`{about}`")), "{arguments}: {why}");
    }
    // null is as good as leaving it out
    let answers = session(&[call(
        "check",
        json!({ "text": "part def A;", "alongside": null, "name": null }),
    )]);
    assert_eq!(answered(&answers[0])["ok"], true, "{answers:?}");
}

/// `depth: 0` was answered as 1, and a negative depth as the default.
#[test]
fn an_outline_of_depth_zero_is_the_element_alone() {
    let text = "package P {\n\tpart def A {\n\t\tpart b;\n\t}\n}\n";
    let alone = answered(&session(&[call("outline", json!({ "text": text, "depth": 0 }))])[0]);
    assert_eq!(alone["elements"][0]["name"], "P", "{alone}");
    assert!(alone["elements"][0]["members"].is_null(), "{alone}");
    let one = answered(&session(&[call("outline", json!({ "text": text, "depth": 1 }))])[0]);
    assert_eq!(one["elements"][0]["members"][0]["name"], "P::A", "{one}");

    for depth in [json!(-1), json!("2"), json!(1.5)] {
        let answers = session(&[call("outline", json!({ "text": text, "depth": depth }))]);
        assert_eq!(answers[0]["result"]["isError"], true, "{depth}");
        let why = answered(&answers[0])["error"].as_str().unwrap().to_string();
        assert!(why.contains("`depth`"), "{why}");
    }
}

/// Revision 2025-03-26, which the server says it speaks, has a server
/// take a batch: an array of requests, answered with an array.
#[test]
fn a_batch_is_answered_with_a_batch() {
    let batch = json!([
        {"jsonrpc": "2.0", "id": 1, "method": "ping"},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "no/such/method"},
        [{"jsonrpc": "2.0", "id": 3, "method": "ping"}],
    ]);
    let answers = session(&[batch]);
    assert_eq!(answers.len(), 1, "{answers:?}");
    let answers = answers[0].as_array().expect("a batch answer is an array");
    // the notification draws nothing, and the rest are answered in order
    assert_eq!(answers.len(), 3, "{answers:?}");
    assert_eq!(answers[0]["id"], 1);
    assert_eq!(answers[0]["result"], json!({}));
    assert_eq!(answers[1]["id"], 2);
    assert_eq!(answers[1]["error"]["code"], -32601);
    // a batch inside a batch is not a request
    assert_eq!(answers[2]["error"]["code"], -32600);

    // a batch of notifications draws no answer at all
    let answers = session(&[json!([{"jsonrpc": "2.0", "method": "notifications/initialized"}])]);
    assert!(answers.is_empty(), "{answers:?}");
}

/// Inside a comment or a string no name is written, so none is offered.
#[test]
fn nothing_is_visible_inside_a_comment_or_a_string() {
    let text = "package P {\n\tpart def A;\n\t/* prose */\n\t// a note\n\tattribute s = \"words\";\n\tpart b : ;\n}\n";
    for (line, column) in [(3, 6), (4, 6), (5, 18)] {
        let visible = answered(
            &session(&[call(
                "visible_names",
                json!({ "text": text, "line": line, "column": column }),
            )])[0],
        );
        assert_eq!(visible["visible"], json!([]), "{line}:{column}");
    }
    // and outside one, what is in scope is
    let visible = answered(
        &session(&[call(
            "visible_names",
            json!({ "text": text, "line": 6, "column": 11 }),
        )])[0],
    );
    assert!(
        visible["visible"]
            .as_array()
            .unwrap()
            .iter()
            .any(|it| it["name"] == "A"),
        "{visible}"
    );
}

/// A relation no link is ever called filtered nothing out, so `without:
/// "verified"` -- one letter from `verifies` -- answered that every
/// requirement was unverified. It is refused, with the names there are.
#[test]
fn find_refuses_a_relation_that_is_not_one() {
    let answers = session(&[call(
        "find",
        json!({ "text": LINKED, "kind": "RequirementUsage", "without": "verified" }),
    )]);
    assert_eq!(answers[0]["result"]["isError"], true, "{answers:?}");
    let why = answered(&answers[0])["error"].as_str().unwrap().to_string();
    assert!(why.contains("`verified`"), "{why}");
    assert!(why.contains("`verifies`"), "{why}");
    assert!(why.contains("`allocated_to`"), "{why}");
}

/// A relative `path` or `alongside` names a file the way a relative `name`
/// does: from the project's root. Read from the server's own directory
/// instead, a server started anywhere else -- as these tests start it,
/// from the crate -- could not read `sub/car.sysml` while `name:
/// "sub/car.sysml"` matched it.
#[test]
fn a_relative_path_is_read_from_the_projects_root() {
    let dir = scratch("sysml-mcp-relative");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::create_dir_all(dir.join("extra")).unwrap();
    std::fs::write(
        dir.join("sub/car.sysml"),
        "package Car {\n\tprivate import Bits::*;\n\tpart w : Wheel;\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("bits.sysml"),
        "package Bits {\n\tpart def Wheel;\n}\n",
    )
    .unwrap();
    assert!(!std::path::Path::new("sub/car.sysml").exists());

    let answer =
        answered(&in_project(&dir, &[call("check", json!({ "path": "sub/car.sysml" }))])[0]);
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["references"], 2, "{answer}");

    let answer = answered(
        &in_project(
            &dir,
            &[call(
                "check",
                json!({
                    "text": "package Use {\n\tpart v :> Car::w;\n}\n",
                    "alongside": ["sub/car.sysml"],
                }),
            )],
        )[0],
    );
    // `Car` is the project's already; named again it is the same file,
    // read once, from where the project has it
    assert_eq!(answer["ok"], true, "{answer}");
}

/// A project that is not a directory is refused when the server starts,
/// where its launcher reads stderr and the exit code. Started with an
/// empty project it would answer every call by saying to start it with
/// `--project`, the very thing it was started with.
#[test]
fn a_project_that_is_not_a_directory_is_refused_at_startup() {
    let dir = scratch("sysml-mcp-not-a-project");
    let file = dir.join("one.sysml");
    std::fs::write(&file, "part def One;\n").unwrap();
    for project in [dir.join("missing"), file] {
        let out = Command::new(env!("CARGO_BIN_EXE_sysml"))
            .args([
                "--no-library",
                "mcp",
                "--project",
                project.to_str().unwrap(),
            ])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(!out.status.success(), "{project:?}");
        assert!(out.stdout.is_empty(), "{project:?}");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains(project.to_str().unwrap()), "{said}");
    }
    // and a directory is what a project is
    let out = Command::new(env!("CARGO_BIN_EXE_sysml"))
        .args(["--no-library", "mcp", "--project", dir.to_str().unwrap()])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Every tool says it only reads, so a client may run it without asking
/// its user each time -- and none of them is anything but that. The ones
/// that ask a model server say they reach past this machine, and only
/// they do.
#[test]
fn every_tool_says_it_only_reads() {
    let answers = session(&[json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})]);
    let tools = answers[0]["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|tool| tool["name"] == "format"));
    let open: Vec<&str> = tools
        .iter()
        .filter(|tool| tool["annotations"]["openWorldHint"] == true)
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        open,
        [
            "api_projects",
            "api_branches",
            "api_commits",
            "api_elements"
        ]
    );
    for tool in tools {
        let said = &tool["annotations"];
        assert_eq!(said["readOnlyHint"], true, "{tool}");
        assert_eq!(said["destructiveHint"], false, "{tool}");
        assert_eq!(said["idempotentHint"], true, "{tool}");
        assert!(said["title"].is_string(), "{tool}");
    }
}

/// An answer is structured content as well as text, the two the same:
/// a client of the 2025-06-18 revision hands the first to its model as
/// data, and an older one reads only the second.
#[test]
fn an_answer_is_structured_as_well_as_written() {
    let answers = session(&[
        call("check", json!({ "text": "part def A;" })),
        call("check", json!({ "text": 42 })),
    ]);
    for answer in &answers {
        let structured = &answer["result"]["structuredContent"];
        assert!(structured.is_object(), "{answer}");
        assert_eq!(&answered(answer), structured, "{answer}");
    }
    assert_eq!(answers[1]["result"]["isError"], true);
    assert!(answers[1]["result"]["structuredContent"]["error"].is_string());
}

/// `format` answers the file as `sysml fmt` lays it out, writes nothing,
/// and refuses text it cannot parse rather than re-spacing a guess.
#[test]
fn format_answers_the_laid_out_text_and_writes_nothing() {
    let dir = scratch("sysml-mcp-format");
    let file = dir.join("a.sysml");
    let written = "package P{part def A;part a:A;}\n";
    std::fs::write(&file, written).unwrap();
    let answers = session(&[
        call("format", json!({ "path": file.to_str().unwrap() })),
        call(
            "format",
            json!({ "text": "package P {\n    part def A;\n}\n" }),
        ),
        call("format", json!({ "text": "package P { part def }" })),
        call("format", json!({})),
    ]);
    let laid_out = answered(&answers[0]);
    assert_eq!(laid_out["changed"], true, "{laid_out}");
    assert_eq!(
        laid_out["formatted"],
        "package P {\n    part def A;\n    part a : A;\n}\n"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), written);
    assert_eq!(answered(&answers[1])["changed"], false);
    for refused in &answers[2..] {
        assert_eq!(refused["result"]["isError"], true, "{refused}");
    }
    assert!(answered(&answers[2])["error"]
        .as_str()
        .unwrap()
        .contains("does not parse"));
}

/// `focus` reports on the file a call names and leaves what is wrong
/// elsewhere in the project unsaid, though it is still resolved against.
/// Without it, an edit to one file of many would be answered with what
/// is wrong in all of them.
#[test]
fn a_focused_check_reports_on_the_file_it_names() {
    let dir = scratch("sysml-mcp-focus");
    std::fs::write(
        dir.join("parts.sysml"),
        "package Parts {\n\tpart def Wheel;\n\tpart broken : NoSuchThing;\n}\n",
    )
    .unwrap();
    let car = dir.join("car.sysml");
    let text =
        "package Car {\n\tprivate import Parts::*;\n\tpart w : Wheel;\n\tpart t : Tyre;\n}\n";
    std::fs::write(&car, text).unwrap();
    let path = car.to_str().unwrap();
    let answers = in_project(
        &dir,
        &[
            call("check", json!({ "path": path })),
            call("check", json!({ "path": path, "focus": true })),
            call("check", json!({ "focus": true })),
        ],
    );
    let names = |answer: &Value| -> Vec<String> {
        answer["unresolved"]
            .as_array()
            .unwrap()
            .iter()
            .map(|it| it["name"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(names(&answered(&answers[0])), ["NoSuchThing", "Tyre"]);
    let focused = answered(&answers[1]);
    // `Wheel` still resolves from the sibling, and only the edit's own
    // miss is reported
    assert_eq!(names(&focused), ["Tyre"], "{focused}");
    assert_eq!(answers[2]["result"]["isError"], true);
}

/// A small project to navigate: a definition in one file, used in the
/// other as a type, through a redefinition that borrows a name, and at
/// the end of a feature chain.
fn navigated(name: &str) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let dir = scratch(name);
    let parts = dir.join("parts.sysml");
    std::fs::write(
        &parts,
        "package Chassis {\n\tpart def Wheel {\n\t\tdoc /* What a car rolls on. */\n\t\tattribute mass;\n\t}\n}\n",
    )
    .unwrap();
    let car = dir.join("car.sysml");
    std::fs::write(
        &car,
        "package Car {\n\tprivate import Chassis::*;\n\tpart def Car {\n\t\tpart w : Wheel [4];\n\t}\n\tpart def Racer :> Car {\n\t\tpart :>> w;\n\t}\n\tpart r : Racer {\n\t\tattribute m = r.w.mass;\n\t}\n}\n",
    )
    .unwrap();
    (dir, parts, car)
}

/// What a name resolves to and where that is declared, asked at the name
/// or by the element's own name -- including one the standard library
/// declares and re-exports under another package.
#[test]
fn definition_says_where_a_name_is_declared_and_what_it_is() {
    let (dir, parts, car) = navigated("sysml-mcp-definition");
    let car_path = car.to_str().unwrap();
    let answers = in_project(
        &dir,
        &[
            // the `Wheel` in `part w : Wheel [4];`
            call(
                "definition",
                json!({ "path": car_path, "line": 4, "column": 13 }),
            ),
            call("definition", json!({ "element": "Car::Car::w" })),
            call("definition", json!({ "element": "ISQ::MassValue" })),
            call(
                "definition",
                json!({ "path": car_path, "line": 1, "column": 1 }),
            ),
            call("definition", json!({})),
        ],
    );
    let wheel = answered(&answers[0]);
    assert_eq!(wheel["element"], "Chassis::Wheel", "{wheel}");
    assert_eq!(wheel["kind"], "PartDefinition", "{wheel}");
    assert_eq!(wheel["documentation"], "What a car rolls on.", "{wheel}");
    let declared = &wheel["declared"];
    assert_eq!(
        declared["path"],
        std::fs::canonicalize(&parts).unwrap().to_str().unwrap(),
        "{wheel}"
    );
    assert_eq!(
        (
            &declared["line"],
            &declared["column"],
            &declared["end_column"]
        ),
        (&json!(2), &json!(11), &json!(16)),
        "{wheel}"
    );
    assert_eq!(declared["text"], "part def Wheel {", "{wheel}");

    let w = answered(&answers[1]);
    assert_eq!(w["kind"], "PartUsage", "{w}");
    assert_eq!(w["type"], "Chassis::Wheel", "{w}");
    assert_eq!(w["declared"]["line"], 4, "{w}");

    // `ISQ::MassValue` is how a model names it, and `ISQ` only
    // re-exports it: the answer is where it is declared
    let mass = answered(&answers[2]);
    assert_eq!(answers[2]["result"]["isError"], false, "{mass}");
    assert!(
        mass["declared"]["path"].as_str().unwrap().contains("ISQ"),
        "{mass}"
    );

    // a keyword is not a name, and a call has to say what it asks about
    assert_eq!(answers[3]["result"]["isError"], true);
    assert!(answered(&answers[3])["error"]
        .as_str()
        .unwrap()
        .contains("nothing is named there"));
    assert_eq!(answers[4]["result"]["isError"], true);
    assert!(answered(&answers[4])["error"]
        .as_str()
        .unwrap()
        .contains("`element`"));
}

/// Every place an element is named: the declaration first and marked,
/// then what reaches it through a redefinition that borrows its name and
/// through a feature chain -- none of which a search for the text tells
/// apart from a name that only shares the spelling.
#[test]
fn references_lists_the_declaration_and_every_use() {
    let (dir, _, car) = navigated("sysml-mcp-references");
    let car_path = car.to_str().unwrap();
    let answers = in_project(
        &dir,
        &[
            call("references", json!({ "element": "Car::Car::w" })),
            // asked at a use, it is the same element
            call(
                "references",
                json!({ "path": car_path, "line": 10, "column": 19 }),
            ),
            call("references", json!({ "element": "ScalarValues::Real" })),
        ],
    );
    let w = answered(&answers[0]);
    assert_eq!(w["element"], "Car::Car::w", "{w}");
    let places: Vec<(i64, i64, bool)> = w["references"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| {
            (
                it["line"].as_i64().unwrap(),
                it["column"].as_i64().unwrap(),
                it["declaration"] == true,
            )
        })
        .collect();
    assert_eq!(
        places,
        [(4, 8, true), (7, 12, false), (10, 19, false)],
        "{w}"
    );
    assert_eq!(w["references"][1]["text"], "part :>> w;", "{w}");
    assert_eq!(answered(&answers[1])["references"], w["references"]);

    // the library names its own scalars everywhere, and none of that is
    // the model's: counted, not listed
    let real = answered(&answers[2]);
    let listed = real["references"].as_array().unwrap();
    assert_eq!(listed.len(), 1, "{real}");
    assert_eq!(listed[0]["declaration"], true, "{real}");
    assert_eq!(listed[0]["library"], true, "{real}");
    assert!(real["in_library"].as_u64().unwrap() > 0, "{real}");
}

/// Apply one file's edits as `rename` answers them, last first.
fn applied(text: &str, edits: &Value) -> String {
    let mut out = text.to_string();
    let mut edits: Vec<&Value> = edits.as_array().unwrap().iter().collect();
    edits.sort_by_key(|edit| edit["offset"].as_u64().unwrap());
    for edit in edits.into_iter().rev() {
        let from = edit["offset"].as_u64().unwrap() as usize;
        let to = edit["end_offset"].as_u64().unwrap() as usize;
        out.replace_range(from..to, edit["new_text"].as_str().unwrap());
    }
    out
}

/// A rename is answered as every edit it takes, across files and through
/// what borrows the name, quoted where the name needs it -- and tried: the
/// edits made in memory and the model resolved again. Nothing is written.
#[test]
fn rename_answers_every_edit_and_writes_none_of_them() {
    let (dir, parts, car) = navigated("sysml-mcp-rename");
    let before = (
        std::fs::read_to_string(&parts).unwrap(),
        std::fs::read_to_string(&car).unwrap(),
    );
    let car_path = car.to_str().unwrap();
    let answers = in_project(
        &dir,
        &[
            // at a use of `w`, two files away from nothing
            call(
                "rename",
                json!({ "path": car_path, "line": 7, "column": 12, "new_name": "wheels" }),
            ),
            call(
                "rename",
                json!({ "element": "Chassis::Wheel", "new_name": "'Road Wheel'" }),
            ),
        ],
    );
    let wheels = answered(&answers[0]);
    assert_eq!(wheels["element"], "Car::Car::w", "{wheels}");
    assert_eq!(wheels["edits"], 3, "{wheels}");
    assert_eq!(wheels["written"], false, "{wheels}");
    assert_eq!(wheels["checked"]["ok"], true, "{wheels}");
    let files = wheels["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{wheels}");
    let renamed = applied(&before.1, &files[0]["edits"]);
    assert!(renamed.contains("part wheels : Wheel [4];"), "{renamed}");
    assert!(renamed.contains("part :>> wheels;"), "{renamed}");
    assert!(renamed.contains("r.wheels.mass"), "{renamed}");

    // a name that has to be quoted is, in every file it is written in
    let road = answered(&answers[1]);
    assert_eq!(road["checked"]["ok"], true, "{road}");
    let files = road["files"].as_array().unwrap();
    assert_eq!(files.len(), 2, "{road}");
    for file in files {
        for edit in file["edits"].as_array().unwrap() {
            assert_eq!(edit["new_text"], "'Road Wheel'", "{road}");
        }
    }

    // and what was answered is what the model says once it is written:
    // both files, edited and checked where they were written
    let written = scratch("sysml-mcp-rename-written");
    for file in files {
        let path = std::path::Path::new(file["path"].as_str().unwrap());
        let text = std::fs::read_to_string(path).unwrap();
        std::fs::write(
            written.join(path.file_name().unwrap()),
            applied(&text, &file["edits"]),
        )
        .unwrap();
    }
    let checked = answered(&in_project(&written, &[call("check", json!({}))])[0]);
    assert_eq!(checked["ok"], true, "{checked}");
    assert_eq!(checked["resolved"], checked["references"], "{checked}");

    // nothing on disk moved
    assert_eq!(std::fs::read_to_string(&parts).unwrap(), before.0);
    assert_eq!(std::fs::read_to_string(&car).unwrap(), before.1);
}

/// A name of one notation's keywords is a name in the other, and is
/// quoted where it is written into a file that would read it as the
/// keyword.
#[test]
fn rename_quotes_the_name_in_each_file_as_that_file_needs() {
    let dir = scratch("sysml-mcp-rename-dialects");
    std::fs::write(
        dir.join("base.kerml"),
        "package Base {\n\tclassifier Thing;\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("use.sysml"),
        "package Use {\n\tprivate import Base::*;\n\tpart t : Thing;\n}\n",
    )
    .unwrap();
    let answer = answered(
        &in_project(
            &dir,
            &[call(
                "rename",
                json!({ "element": "Base::Thing", "new_name": "part" }),
            )],
        )[0],
    );
    assert_eq!(answer["checked"]["ok"], true, "{answer}");
    let written: Vec<(bool, String)> = answer["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| {
            (
                file["path"].as_str().unwrap().ends_with(".kerml"),
                file["edits"][0]["new_text"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        written,
        [(true, "part".to_string()), (false, "'part'".to_string())],
        "{answer}"
    );
}

/// What would not be a rename is refused, and says why.
#[test]
fn rename_refuses_what_would_not_be_a_rename() {
    let (dir, _, _) = navigated("sysml-mcp-rename-refused");
    let refused = |arguments: Value| -> String {
        let answer = &in_project(&dir, &[call("rename", arguments)])[0];
        assert_eq!(answer["result"]["isError"], true, "{answer}");
        answered(answer)["error"].as_str().unwrap().to_string()
    };
    let w = |new_name: &str| json!({ "element": "Car::Car::w", "new_name": new_name });
    assert!(refused(w("part")).contains("keyword"));
    assert!(refused(w("two words")).contains("not a name"));
    assert!(refused(w("''")).contains("empty name"));
    // `Wheel` is imported into the package `w` is declared in, so every
    // `w` written there would bind to it
    assert!(refused(w("Wheel")).contains("already visible"));
    assert!(
        refused(json!({ "element": "ScalarValues::Real", "new_name": "R" }))
            .contains("standard library")
    );
    assert!(refused(json!({ "element": "Car::Car::w" })).contains("`new_name`"));
}

/// The project as a long-lived server keeps it, after an edit on disk,
/// answers as a server started afresh does -- for a check of the whole
/// project, a question about one element, and a check of an edit brought
/// as text.
#[test]
fn a_kept_project_answers_as_a_fresh_server_would() {
    let (dir, _, car) = navigated("sysml-mcp-kept");
    let car_path = car.to_str().unwrap().to_string();
    let asked = || {
        vec![
            call("check", json!({})),
            call("references", json!({ "element": "Chassis::Wheel" })),
            call(
                "check",
                json!({ "text": "package Car {\n\tpart x : Wheel;\n}\n", "name": car_path }),
            ),
            call("find", json!({ "kind": "PartUsage" })),
        ]
    };
    let mut kept = sysml_cli::mcp::Server::with_project(None, Some(&dir));
    let answer = |server: &mut sysml_cli::mcp::Server, request: &Value| {
        server.handle(request).unwrap()["result"]["structuredContent"].clone()
    };
    let first: Vec<Value> = asked().iter().map(|r| answer(&mut kept, r)).collect();
    // asked twice, the same
    let again: Vec<Value> = asked().iter().map(|r| answer(&mut kept, r)).collect();
    assert_eq!(first, again);
    assert_eq!(first[0]["ok"], true, "{}", first[0]);

    std::fs::write(
        &car,
        "package Car {\n\tprivate import Chassis::*;\n\tpart def Car {\n\t\tpart w : Wheel;\n\t\tpart v : Wheel;\n\t\tpart t : Tyre;\n\t}\n}\n",
    )
    .unwrap();
    let after: Vec<Value> = asked().iter().map(|r| answer(&mut kept, r)).collect();
    let mut fresh = sysml_cli::mcp::Server::with_project(None, Some(&dir));
    let expected: Vec<Value> = asked().iter().map(|r| answer(&mut fresh, r)).collect();
    assert_eq!(after, expected);
    // and the edit was seen at all: `Tyre` is new, and so is `v`
    assert_eq!(after[0]["ok"], false, "{}", after[0]);
    assert_ne!(after[1], first[1]);
}

/// A file written beside the project or taken away between calls is in,
/// or out of, the next answer.
#[test]
fn a_file_added_or_removed_on_disk_is_seen() {
    let dir = scratch("sysml-mcp-kept-files");
    std::fs::write(
        dir.join("car.sysml"),
        "package Car {\n\tprivate import Chassis::*;\n\tpart w : Wheel;\n}\n",
    )
    .unwrap();
    let mut server = sysml_cli::mcp::Server::with_project(None, Some(&dir));
    let mut check = || answered(&server.handle(&call("check", json!({}))).unwrap());
    assert_eq!(check()["ok"], false);

    let parts = dir.join("parts.sysml");
    std::fs::write(&parts, "package Chassis {\n\tpart def Wheel;\n}\n").unwrap();
    let added = check();
    assert_eq!(added["ok"], true, "{added}");

    std::fs::remove_file(&parts).unwrap();
    let removed = check();
    assert_eq!(removed["ok"], false, "{removed}");
    assert!(
        removed["unresolved"]
            .as_array()
            .unwrap()
            .iter()
            .any(|it| it["name"] == "Wheel"),
        "{removed}"
    );
}

/// The bytes base64 says, for reading back what an image content carries.
fn unbase64(said: &str) -> Vec<u8> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => panic!("not base64: {c}"),
    };
    let mut out = Vec::new();
    for chunk in said.as_bytes().chunks(4) {
        let given: Vec<u8> = chunk
            .iter()
            .copied()
            .filter(|&c| c != b'=')
            .map(value)
            .collect();
        let n = given
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &v)| n | u32::from(v) << (18 - 6 * i));
        for i in 0..given.len().saturating_sub(1) {
            out.push((n >> (16 - 8 * i)) as u8);
        }
    }
    out
}

/// A model that draws as each of the views: definitions related every
/// way, one with an inside, and one with an interaction.
const DRAWN: &str = "\
package Drawn {
    part def Wheel { port hub; }
    part def Axle { port mount; }
    part def Car {
        part w : Wheel;
        part a : Axle;
        connect w.hub to a.mount;
    }
    part def SportsCar :> Car;
    item def Ask;
    part def A { event occurrence sent; }
    part def B { event occurrence got; }
    occurrence def Talk {
        ref part a : A;
        ref part b : B;
        message ask of Ask from a.sent to b.got;
    }
}
";

/// `diagram` answers the drawing `sysml diagram` makes, with what is in
/// it said in words, and writes nothing.
#[test]
fn diagram_answers_each_view_and_says_what_it_drew() {
    let answers = session(&[
        call("diagram", json!({ "text": DRAWN })),
        call(
            "diagram",
            json!({ "text": DRAWN, "view": "internal", "element": "Drawn::Car" }),
        ),
        call(
            "diagram",
            json!({ "text": DRAWN, "view": "sequence", "element": "Drawn::Talk" }),
        ),
        call("diagram", json!({ "text": DRAWN, "view": "browser" })),
        call(
            "diagram",
            json!({ "text": DRAWN, "skin": "mono", "image": true }),
        ),
    ]);
    let definitions = answered(&answers[0]);
    assert_eq!(definitions["view"], "definitions");
    let svg = definitions["svg"].as_str().unwrap();
    assert!(svg.starts_with("<svg xmlns="), "{svg}");
    let boxes = definitions["drawn"]["boxes"].as_array().unwrap();
    for named in ["Drawn::Car", "Drawn::SportsCar", "Drawn::Wheel"] {
        assert!(
            boxes.contains(&json!(named)),
            "{named} missing from {boxes:?}"
        );
    }
    assert_eq!(
        definitions["drawn"]["lines"]["specialization"], 1,
        "{definitions}"
    );
    assert_eq!(definitions["warnings"], json!([]));
    // the answer is the text alone unless a picture is asked for
    assert_eq!(answers[0]["result"]["content"].as_array().unwrap().len(), 1);

    // the parts of Car and the one connection between them, not the
    // definitions themselves -- as `--internal` draws it
    let internal = answered(&answers[1]);
    let svg = internal["svg"].as_str().unwrap();
    assert_eq!(svg.matches("<rect class=\"box\"").count(), 2, "{svg}");
    assert!(svg.contains(">w : Wheel</text>"), "{svg}");
    assert_eq!(internal["drawn"]["lines"]["connection"], 1, "{internal}");

    let sequence = answered(&answers[2]);
    assert_eq!(
        sequence["drawn"]["lifelines"],
        json!(["Drawn::Talk::a", "Drawn::Talk::b"]),
        "{sequence}"
    );
    assert_eq!(sequence["drawn"]["messages"], 1);
    assert!(sequence["svg"]
        .as_str()
        .unwrap()
        .contains(">ask of Ask</text>"));

    let browser = answered(&answers[3]);
    assert!(browser["drawn"]["rows"].as_u64().unwrap() > 10, "{browser}");

    // asked for, the same SVG comes as an image too, after the text
    let content = answers[4]["result"]["content"].as_array().unwrap();
    assert_eq!(content.len(), 2);
    assert_eq!(content[1]["type"], "image");
    assert_eq!(content[1]["mimeType"], "image/svg+xml");
    let pictured = unbase64(content[1]["data"].as_str().unwrap());
    let svg = answered(&answers[4])["svg"].as_str().unwrap().to_string();
    assert_eq!(String::from_utf8(pictured).unwrap(), svg);
    // and the skin asked for is the one it is painted in
    assert_ne!(svg, definitions["svg"].as_str().unwrap());
}

/// A drawing of a model that does not resolve is drawn, as the command
/// line draws it, and the answer says what it leaves out; a view that
/// cannot be drawn says why.
#[test]
fn diagram_says_what_it_could_not_draw() {
    let answers = session(&[
        call(
            "diagram",
            json!({ "text": "package P { part def A { part b : Nope; } }" }),
        ),
        call("diagram", json!({ "text": DRAWN, "view": "internal" })),
        call(
            "diagram",
            json!({ "text": DRAWN, "view": "sequence", "element": "Drawn::A" }),
        ),
        call("diagram", json!({ "text": DRAWN, "view": "pie" })),
        call("diagram", json!({ "text": DRAWN, "skin": "paisley" })),
        call(
            "diagram",
            json!({ "text": DRAWN, "view": "internal", "element": "Drawn::Nope" }),
        ),
    ]);
    let drawn = answered(&answers[0]);
    assert_eq!(drawn["drawn"]["boxes"], json!(["P::A"]), "{drawn}");
    assert!(
        drawn["warnings"][0]
            .as_str()
            .unwrap()
            .contains("resolve to nothing"),
        "{drawn}"
    );
    for (refused, says) in answers[1..].iter().zip([
        "name it as `element`",
        "declares no interaction",
        "no view `pie`",
        "no skin `paisley`",
        "nothing is named `Drawn::Nope`",
    ]) {
        assert_eq!(refused["result"]["isError"], true, "{refused}");
        let why = answered(refused)["error"].as_str().unwrap().to_string();
        assert!(why.contains(says), "{why}");
    }
}

/// The elements an `impact` answer reached, as `name@depth`.
fn reached(answer: &Value) -> Vec<String> {
    answer["reached"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"))
        .iter()
        .map(|it| format!("{}@{}", it["name"].as_str().unwrap(), it["depth"]))
        .collect()
}

/// `impact` follows links transitively, both ways, and says which chain
/// of them reached each element.
#[test]
fn impact_follows_what_a_change_reaches_and_says_how() {
    let mut server = sysml_cli::mcp::Server::new(None);
    let mut ask = |arguments: Value| {
        let mut arguments = arguments;
        arguments["text"] = json!(LINKED);
        answered(&server.handle(&call("impact", arguments)).expect("answered"))
    };

    let engine = ask(json!({ "element": "Linked::Engine" }));
    let found = reached(&engine);
    for expected in [
        // what names it
        "Linked::BigEngine@1",
        "Linked::Car::engine@1",
        "User::spare@1",
        // what names those, and the whole a changed feature belongs to
        "Linked::car::engine@2",
        "Linked::Car@2",
        // what the changed engine claims has to be claimed again: the
        // requirement it satisfies, and the test that verifies that
        "Linked::fast@3",
        "Linked::drive::go@3",
        "Linked::fastTest@4",
    ] {
        assert!(
            found.contains(&expected.to_string()),
            "{expected} missing from {found:?}"
        );
    }
    // each with the chain of links that reached it, each where it is written
    let fast = &engine["reached"]
        .as_array()
        .unwrap()
        .iter()
        .find(|it| it["name"] == "Linked::fast")
        .unwrap()["via"];
    let chain: Vec<String> = fast
        .as_array()
        .unwrap()
        .iter()
        .map(|it| format!("{} {} {}", it["from"], it["relation"], it["to"]).replace('"', ""))
        .collect();
    assert_eq!(
        chain,
        [
            "Linked::BigEngine specializes Linked::Engine",
            "Linked::car::engine typed_by Linked::BigEngine",
            "Linked::car::engine satisfies Linked::fast",
        ]
    );
    assert_eq!(fast[2]["at"], "model.sysml:14");
    assert_eq!(engine["stopped_at_depth"], false);

    // one step is what `relations` answers, and the walk says it stopped
    let near = ask(json!({ "element": "Linked::Engine", "depth": 1 }));
    assert_eq!(
        reached(&near),
        [
            "Linked::BigEngine@1",
            "Linked::Car::engine@1",
            "User::spare@1"
        ]
    );
    assert_eq!(near["stopped_at_depth"], true);

    // only the links asked for
    let typed = ask(json!({ "element": "Linked::Engine", "relations": ["typed_by"] }));
    assert_eq!(reached(&typed), ["Linked::Car::engine@1", "User::spare@1"]);

    // the other way: what the car rests on, its members' links included
    let car = ask(json!({ "element": "Linked::car", "direction": "depends_on" }));
    let found = reached(&car);
    for expected in [
        "Linked::Car@1",
        "Linked::BigEngine@1",
        "Linked::fast@1",
        "Linked::Engine@2",
    ] {
        assert!(
            found.contains(&expected.to_string()),
            "{expected} missing from {found:?}"
        );
    }
    // nothing that rests on the car is among what it rests on
    assert!(
        !found.iter().any(|it| it.starts_with("Linked::drive")),
        "{found:?}"
    );
}

/// A cycle is walked once, and the standard library is where a walk
/// ends: listed where it is reached, not followed.
#[test]
fn impact_walks_a_cycle_once_and_stops_at_the_library() {
    let mut server = sysml_cli::mcp::Server::new(None);
    let text = "\
package Loop {
    private import ISQ::*;
    part def A { attribute m : MassValue; part b : B; }
    part def B { part a : A; }
}
";
    let mut ask = |arguments: Value| {
        let mut arguments = arguments;
        arguments["text"] = json!(text);
        answered(&server.handle(&call("impact", arguments)).expect("answered"))
    };
    let affected = ask(json!({ "element": "Loop::A", "depth": 32 }));
    let found = reached(&affected);
    let mut once = found.clone();
    once.sort();
    once.dedup();
    assert_eq!(once.len(), found.len(), "{found:?}");
    assert!(found.contains(&"Loop::B::a@1".to_string()), "{found:?}");
    assert!(found.contains(&"Loop::B@2".to_string()), "{found:?}");
    assert!(
        !found.iter().any(|it| it.starts_with("Loop::A@")),
        "{found:?}"
    );

    let rests = ask(json!({ "element": "Loop::A", "direction": "depends_on" }));
    let mass = rests["reached"]
        .as_array()
        .unwrap()
        .iter()
        .find(|it| it["name"].as_str().unwrap().ends_with("MassValue"))
        .unwrap_or_else(|| panic!("{rests}"));
    assert_eq!(mass["library"], true, "{mass}");
    assert_eq!(mass["depth"], 1, "{mass}");
    // and what the library's mass value rests on is not walked into
    assert!(
        !rests["reached"]
            .as_array()
            .unwrap()
            .iter()
            .any(|it| it["library"] == true && it["depth"] != 1),
        "{rests}"
    );

    let answers = session(&[
        call("impact", json!({ "text": LINKED })),
        call(
            "impact",
            json!({ "text": LINKED, "element": "Linked::Engine", "direction": "sideways" }),
        ),
        call(
            "impact",
            json!({ "text": LINKED, "element": "Linked::Engine", "relations": ["likes"] }),
        ),
        call(
            "impact",
            json!({ "text": LINKED, "element": "Linked::Engine", "depth": 0 }),
        ),
    ]);
    for refused in &answers {
        assert_eq!(refused["result"]["isError"], true, "{refused}");
    }
}

/// A trace: requirements of every shape, satisfied and verified every
/// way, and the objective a case is for, which is not one of them.
const TRACED: &str = "\
package Safety {
    part def Boiler;
    requirement def <'R.1'> SafePressure {
        doc /* The boiler shall stay below its rated pressure. */
        subject boiler : Boiler;
    }
    requirement <'R.2'> quiet { doc /* Quiet enough to sleep beside. */ subject b : Boiler; }
    requirement <'R.3'> cheap : SafePressure;
    requirement <'R.4'> safe : SafePressure;
    part def Plant {
        part boiler : Boiler;
        satisfy requirement <'V.1'> pressure : SafePressure by boiler;
        satisfy quiet by boiler;
        assert not satisfy safe by boiler;
    }
    verification def <'T.1'> PressureTest {
        subject boiler : Boiler;
        objective {
            verify cheap;
            verify quiet;
        }
    }
}
package Other { requirement <'O.1'> tidy; }
";

#[test]
fn trace_answers_the_matrix_and_what_it_is_missing() {
    let answers = session(&[
        call("trace", json!({ "text": TRACED })),
        call("trace", json!({ "text": TRACED, "within": "Other" })),
    ]);
    let matrix = answered(&answers[0]);
    let rows = matrix["requirements"].as_array().unwrap();
    let names: Vec<&str> = rows.iter().map(|it| it["name"].as_str().unwrap()).collect();
    // every requirement, and neither the satisfactions nor the objective
    assert_eq!(
        names,
        [
            "Safety::SafePressure",
            "Safety::quiet",
            "Safety::cheap",
            "Safety::safe",
            "Other::tidy"
        ],
        "{matrix}"
    );
    let row = |name: &str| rows.iter().find(|it| it["name"] == name).unwrap();
    let pressure = row("Safety::SafePressure");
    assert_eq!(pressure["short_name"], "R.1");
    assert_eq!(
        pressure["documentation"],
        "The boiler shall stay below its rated pressure."
    );
    assert_eq!(pressure["satisfied_by"][0]["name"], "Safety::Plant::boiler");
    assert_eq!(pressure["satisfied_by"][0]["at"], "model.sysml:12");
    let cheap = row("Safety::cheap");
    assert_eq!(cheap["verified_by"][0]["name"], "Safety::PressureTest");
    assert_eq!(cheap["verified_by"][0]["short_name"], "T.1");
    assert_eq!(cheap["definition"], "Safety::SafePressure");
    // an assertion that it is not satisfied is said, and does not count
    let safe = row("Safety::safe");
    assert_eq!(safe["satisfied_by"], json!([]));
    assert_eq!(safe["not_satisfied_by"][0]["name"], "Safety::Plant::boiler");

    assert_eq!(matrix["total"], 5);
    assert_eq!(matrix["satisfied"], 2);
    assert_eq!(matrix["verified"], 2);
    assert_eq!(
        matrix["unsatisfied"],
        json!(["Safety::cheap", "Safety::safe", "Other::tidy"])
    );
    assert_eq!(
        matrix["unverified"],
        json!(["Safety::SafePressure", "Safety::safe", "Other::tidy"])
    );

    let other = answered(&answers[1]);
    assert_eq!(other["total"], 1, "{other}");
    assert_eq!(other["requirements"][0]["short_name"], "O.1");
}

/// A focused check puts the constraints to the file it names alone, and
/// answers as a check of the whole project does of that file: the same
/// violations in the same places, among them one that is only a
/// violation because of what another file declares, and none of the
/// other file's.
#[test]
fn a_focused_check_answers_as_the_whole_project_does_of_its_file() {
    let dir = scratch("sysml-mcp-focus-rules");
    std::fs::write(
        dir.join("base.sysml"),
        "package Base {\n    part def Vehicle { in attribute fuel; }\n    join j;\n}\n",
    )
    .unwrap();
    let car = dir.join("car.sysml");
    let edited = "package Car {\n    private import Base::*;\n    \
                  part def Truck :> Vehicle { out attribute :>> fuel; }\n    \
                  part t : Truck { objective o2; }\n    join k;\n}\n";
    std::fs::write(&car, "package Car;\n").unwrap();
    let path = car.to_str().unwrap();
    let library = library();
    let ask = |arguments: Value| {
        // a server of its own each time, so nothing is answered from a cache
        let mut server = sysml_cli::mcp::Server::with_project(Some(&library), Some(&dir));
        answered(&server.handle(&call("check", arguments)).expect("answered"))
    };
    let placed = |answer: &Value, file: &str| -> Vec<String> {
        answer["rules"]["violations"]
            .as_array()
            .unwrap_or_else(|| panic!("{answer}"))
            .iter()
            .filter(|it| it["path"].as_str().unwrap().ends_with(file))
            .map(|it| {
                format!(
                    "{} {} {}:{}",
                    it["rule"], it["element"], it["line"], it["column"]
                )
            })
            .collect()
    };
    // the edit, as an agent asks about it before writing it
    let whole = ask(json!({ "name": path, "text": edited }));
    let focused = ask(json!({ "name": path, "text": edited, "focus": true }));
    assert_eq!(whole["rules"]["asked"], true, "{whole}");
    assert_eq!(focused["rules"]["asked"], true, "{focused}");
    let expected = placed(&whole, "car.sysml");
    assert_eq!(placed(&focused, "car.sysml"), expected);
    assert_eq!(
        focused["rules"]["violations"].as_array().unwrap().len(),
        expected.len(),
        "{focused}"
    );
    let rules: Vec<&str> = focused["rules"]["violations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| it["rule"].as_str().unwrap())
        .collect();
    // `fuel` comes in from the other file, and it is that file that says
    // which way it goes
    assert!(
        rules.contains(&"validateRedefinitionDirectionConformance"),
        "{rules:?}"
    );
    assert!(
        rules.contains(&"validateObjectiveMembershipOwningType"),
        "{rules:?}"
    );
    // and the other file's own are left to a check of it
    assert!(!placed(&whole, "base.sysml").is_empty(), "{whole}");

    // a name dangling in the other file still stops the constraints, as
    // it does for the whole project
    std::fs::write(
        dir.join("base.sysml"),
        "package Base {\n    part def Vehicle { in attribute fuel : Nope; }\n}\n",
    )
    .unwrap();
    let stopped = ask(json!({ "name": path, "text": edited, "focus": true }));
    assert_eq!(stopped["rules"]["asked"], false, "{stopped}");
    assert_eq!(stopped["rules"]["violations"], json!([]), "{stopped}");
}

/// What a systems engineer reaches for beyond parts and requirements --
/// use cases, analyses, views, concerns, messages, individuals,
/// quantities, dependencies, filters, aliases -- is there to ask for, by
/// its own name or by the name of what it is shown with.
#[test]
fn notation_answers_for_the_constructs_a_review_asks_about() {
    let answers = session(&[
        call("notation", json!({})),
        call("notation", json!({ "of": "use_case" })),
        call("notation", json!({ "of": "viewpoint" })),
        call("notation", json!({ "of": "snapshot" })),
        call("notation", json!({ "of": "quantity" })),
    ]);
    let listed = answered(&answers[0]);
    let named: Vec<&str> = listed["constructs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| it["of"].as_str().unwrap())
        .collect();
    for construct in [
        "use case",
        "analysis",
        "view",
        "concern",
        "message",
        "individual",
        "quantity",
        "dependency",
        "filter",
        "alias",
    ] {
        assert!(
            named.contains(&construct),
            "{construct} missing from {named:?}"
        );
    }
    let shown = |at: usize| {
        answered(&answers[at])["sysml"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert!(shown(1).contains("include use case"), "{}", shown(1));
    assert!(shown(2).contains("viewpoint"), "{}", shown(2));
    assert!(shown(3).contains("snapshot part"), "{}", shown(3));
    assert!(shown(4).contains("= 1200 [kg];"), "{}", shown(4));
}

/// Drive a server holding the copy of the library built in, which is what
/// a launcher that names none gets.
fn built_in(lines: &[Value]) -> Vec<Value> {
    let input: String = lines.iter().map(|line| format!("{line}\n")).collect();
    let mut server = sysml_cli::mcp::Server::new(None);
    let mut out: Vec<u8> = Vec::new();
    sysml_cli::mcp::serve(&mut server, Cursor::new(input.as_bytes()), &mut out).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).expect("every answer is JSON"))
        .collect()
}

/// The model the interchange tests write and read: a definition that
/// inherits, a redefinition with no name of its own, a library type, a
/// multiplicity and a value.
const CAR: &str = "package Car {\n\
    \tprivate import ISQ::*;\n\
    \tdoc /* A car. */\n\
    \tabstract part def Vehicle {\n\
    \t\tattribute mass : MassValue;\n\
    \t\tpart wheels : Wheel[4];\n\
    \t\tin port fuel : FuelPort;\n\
    \t}\n\
    \tpart def Wheel;\n\
    \tport def FuelPort;\n\
    \tpart def Truck :> Vehicle {\n\
    \t\tpart :>> wheels[6];\n\
    \t\tattribute :>> mass = 3;\n\
    \t}\n\
    \tpart truck : Truck;\n\
    }\n";

/// `export_json` answers the document `sysml export` writes, says how
/// large it is, and stops short of what it was told it may not answer.
#[test]
fn export_json_answers_the_document_sysml_export_writes() {
    let dir = scratch("sysml-mcp-export");
    let file = dir.join("car.sysml");
    std::fs::write(&file, CAR).unwrap();
    let path = file.display().to_string();
    let answers = built_in(&[
        call("export_json", json!({ "path": path })),
        call("export_json", json!({ "path": path, "summary": true })),
        call(
            "export_json",
            json!({ "path": path, "within": "Car::Truck" }),
        ),
        call("export_json", json!({ "path": path, "max_bytes": 1000 })),
        call("export_json", json!({ "text": "package P { part def A" })),
    ]);
    let whole = answered(&answers[0]);
    assert_eq!(whole["truncated"], false, "{whole}");
    assert_eq!(whole["library"], "referred to by @id, not included");
    let document = whole["document"].as_array().expect("the document itself");
    assert_eq!(whole["objects"], document.len());
    assert_eq!(whole["counts"]["PartDefinition"], 3, "{}", whole["counts"]);

    // The same objects `sysml export` writes, each the same -- but for the
    // namespace a workspace hangs its files off, which lists the files'
    // roots in the order they were loaded, and the server loads the
    // library first where the command line loads it last.
    let out = Command::new(env!("CARGO_BIN_EXE_sysml"))
        .args(["export", &path])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let written: Vec<Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(written.len(), document.len());
    // the size said is that of the file `sysml export` writes, but for
    // the line it ends with
    assert_eq!(whole["bytes"], out.stdout.len() - 1);
    let by_id = |objects: &[Value]| -> std::collections::BTreeMap<String, Value> {
        objects
            .iter()
            .map(|it| (it["@id"].as_str().unwrap().to_string(), it.clone()))
            .collect()
    };
    let (ours, theirs) = (by_id(document), by_id(&written));
    assert_eq!(
        ours.keys().collect::<Vec<_>>(),
        theirs.keys().collect::<Vec<_>>()
    );
    for (id, object) in &ours {
        if object["@type"] == "Namespace" && object["owner"].is_null() {
            let sorted = |it: &Value| {
                let mut ids: Vec<String> = it["ownedRelationship"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| r["@id"].as_str().unwrap().to_string())
                    .collect();
                ids.sort();
                ids
            };
            assert_eq!(sorted(object), sorted(&theirs[id]));
            continue;
        }
        assert_eq!(object, &theirs[id], "{id}");
    }

    // the sizes alone, for a client that asks before it takes
    let summary = answered(&answers[1]);
    assert_eq!(summary["bytes"], whole["bytes"], "{summary}");
    assert!(summary.get("document").is_none(), "{summary}");

    // one element and what it owns, the rest referred to by @id
    let truck = answered(&answers[2]);
    assert_eq!(truck["within"], "Car::Truck", "{truck}");
    let names: Vec<&str> = truck["document"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|it| it["declaredName"].as_str())
        .collect();
    assert!(names.contains(&"Truck"), "{names:?}");
    assert!(!names.contains(&"Vehicle"), "{names:?}");

    // too large is said, and nothing is built past it
    let capped = answered(&answers[3]);
    assert_eq!(capped["truncated"], true, "{capped}");
    assert!(capped["document"].is_null());
    assert!(
        capped["note"].as_str().unwrap().contains("`within`"),
        "{capped}"
    );
    assert_eq!(capped["elements"], whole["elements"]);

    // and what does not parse is not exported as a guess at it
    assert_eq!(answers[4]["result"]["isError"], true);
    assert!(answered(&answers[4])["error"]
        .as_str()
        .unwrap()
        .contains("does not parse"));
}

/// `import_json` reads a document back and answers it as the notation --
/// including one that names the library without carrying it, which is
/// what every export without the library is.
#[test]
fn import_json_reads_a_document_back_as_the_notation() {
    let answers = built_in(&[
        call("export_json", json!({ "text": CAR })),
        call("import_json", json!({ "json": "[{" })),
        call("import_json", json!({ "json": "{}" })),
        call(
            "import_json",
            json!({ "json": r#"[{"@type":"PartDefinition","@id":"a","ownedRelationship":[{"@id":"nowhere"}]}]"# }),
        ),
        call(
            "import_json",
            json!({ "json": r#"[{"@type":"Bogus","@id":"a"}]"# }),
        ),
        call("import_json", json!({})),
    ]);
    let document = answered(&answers[0])["document"].clone();
    let read = answered(&built_in(&[call("import_json", json!({ "json": document }))])[0]);
    let sysml = read["sysml"].as_str().unwrap();
    // what was declared, each name it refers to written as it is found
    // from where it stands -- the library's by the library's own names
    assert!(sysml.contains("abstract part def Vehicle {"), "{sysml}");
    assert!(
        sysml.contains("attribute mass : ISQBase::MassValue;"),
        "{sysml}"
    );
    assert!(sysml.contains("part wheels : Wheel [4];"), "{sysml}");
    assert!(sysml.contains("in port fuel : FuelPort;"), "{sysml}");
    assert!(sysml.contains("part def Truck :> Vehicle {"), "{sysml}");
    assert!(sysml.contains("part :>> Vehicle::wheels [6];"), "{sysml}");
    assert!(
        sysml.contains("attribute :>> Vehicle::mass = 3;"),
        "{sysml}"
    );
    assert!(sysml.contains("private import ISQ::*;"), "{sysml}");
    assert!(sysml.contains("doc /* A car. */"), "{sysml}");
    assert_eq!(read["checked"]["ok"], true, "{read}");
    assert_eq!(read["counts"]["PartDefinition"], 3, "{read}");
    assert_eq!(read["dialect"], "sysml");
    let library: Vec<&str> = read["library"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| it.as_str().unwrap())
        .collect();
    assert!(library.contains(&"ISQBase::MassValue"), "{library:?}");
    assert!(library.contains(&"ISQ"), "{library:?}");
    // what the notation is not written for, it says rather than guesses
    assert_eq!(read["unwritten"], json!([]), "{read}");

    // and a document that will not read is refused with what the
    // reader said about it
    let refused = |answer: &Value| -> String {
        assert_eq!(answer["result"]["isError"], true, "{answer}");
        answered(answer)["error"].as_str().unwrap().to_string()
    };
    assert!(
        refused(&answers[1]).contains("not JSON"),
        "{}",
        refused(&answers[1])
    );
    assert!(
        refused(&answers[2]).contains("array"),
        "{}",
        refused(&answers[2])
    );
    let dangling = refused(&answers[3]);
    assert!(dangling.contains("nowhere"), "{dangling}");
    assert!(dangling.contains("does not carry it"), "{dangling}");
    assert!(
        refused(&answers[4]).contains("Bogus"),
        "{}",
        refused(&answers[4])
    );
    assert!(
        refused(&answers[5]).contains("`json`"),
        "{}",
        refused(&answers[5])
    );
}

/// What could not be written is marked where it would be and listed, so
/// the text reads as the declarations rather than the whole: an expression
/// standing in a package, which no declaration of the notation is.
#[test]
fn import_json_says_what_it_did_not_write() {
    let document = r#"[
        {"@type":"Package","@id":"p","declaredName":"Reqs",
         "ownedRelationship":[{"@id":"m1"},{"@id":"m2"}]},
        {"@type":"OwningMembership","@id":"m1","ownedRelatedElement":[{"@id":"d"}]},
        {"@type":"PartDefinition","@id":"d","declaredName":"Car"},
        {"@type":"OwningMembership","@id":"m2","ownedRelatedElement":[{"@id":"n"}]},
        {"@type":"NullExpression","@id":"n"}
    ]"#;
    let read = answered(&built_in(&[call("import_json", json!({ "json": document }))])[0]);
    let unwritten = read["unwritten"].as_array().unwrap();
    assert!(
        unwritten
            .iter()
            .any(|it| it["kind"] == "NullExpression" && it["in"] == "Reqs"),
        "{read}"
    );
    let sysml = read["sysml"].as_str().unwrap();
    assert!(sysml.contains("// not written: NullExpression"), "{sysml}");
    assert!(sysml.contains("part def Car;"), "{sysml}");
    // the rest of it still reads
    assert_eq!(read["checked"]["ok"], true, "{read}");
}

/// A model with one of most of what the notation writes -- connections,
/// flows, successions and decisions, the action statements, transitions
/// with triggers, guards and effects, satisfactions, metadata, comments,
/// filtered imports and expressions.
const EVERYTHING: &str = "package Rich {
    private import ScalarValues::*;
    metadata def Safety { attribute isMandatory : Boolean; }
    attribute def Go;
    item def Fuel;
    enum def Color { enum red; enum green; }
    port def FuelPort { out item fuel : Fuel; }
    part def Engine { in port fuelIn : ~FuelPort; attribute power : Real; }
    part def Tank { port fuelOut : FuelPort; }
    interface def FuelLine { end port supply : FuelPort; end port demand : ~FuelPort; }
    comment about Engine /* engines
     *   burn fuel */
    doc Overview /* The rich model. */
    alias Motor for Engine;
    requirement def PowerReq {
        subject e : Engine;
        attribute minimum : Real;
        require constraint { e.power >= minimum }
    }
    requirement powerReq : PowerReq;
    calc def Double { in x : Real; return : Real; x * 2 }
    part car {
        part engine : Engine { @Safety { isMandatory = true; } }
        part tank : Tank;
        private attribute color : Color = Color::red;
        attribute doubled : Real = Double(engine.power);
        interface : FuelLine connect supply ::> tank.fuelOut to demand ::> engine.fuelIn;
        flow of Fuel from tank.fuelOut.fuel to engine.fuelIn.fuel;
        bind engine.power = doubled;
        satisfy powerReq by engine;
        perform drive;
        exhibit state modes : Modes;
        timeslice running;
    }
    action drive {
        attribute n : Integer := 0;
        first start;
        then action check;
        then decide;
            if n > 3 then stop;
            else go;
        action go { assign n := n + 1; }
        then fork;
            then left;
            then right;
        action left;
        action right;
        then join together;
        action stop {
            if n == 0 { action nothing; } else if n == 1 { action one; } else { action many; }
            while n > 0 { assign n := n - 1; } until n == 0;
            loop { action spin; } until true;
            for i : Integer in (1, 2, 3) { assign n := n + i; }
            send Go() to car;
            accept after 5;
        }
        then done;
    }
    state def Modes {
        entry; then off;
        state off;
        accept Go then on;
        state on { do action run; exit action halt; }
        accept when car.engine.power > 100 do send Go() to car then off;
        transition stopped first on if false then off;
    }
    package Safe { public import car::**[@Safety]; }
    view tree { expose car::*; render Views::asTreeDiagram; }
    dependency trace from car to powerReq;
}
";

/// What `import_json` writes back is the model it read: exported again, it
/// is the document it was read from, element for element and `@id` for
/// `@id` -- behaviour, connections and expressions as much as
/// declarations.
#[test]
fn import_json_writes_back_what_exports_the_same() {
    let exported = |text: &str| -> Value {
        // derived properties and all, the document is larger than what is
        // answered unasked for
        let answers = built_in(&[call(
            "export_json",
            json!({ "text": text, "max_bytes": 64_000_000 }),
        )]);
        let answer = answered(&answers[0]);
        assert!(answer["document"].is_array(), "{answer}");
        answer["document"].clone()
    };
    let document = exported(EVERYTHING);
    let read = answered(&built_in(&[call("import_json", json!({ "json": document }))])[0]);
    assert_eq!(read["unwritten"], json!([]), "{read}");
    assert_eq!(read["checked"]["ok"], true, "{read}");
    let sysml = read["sysml"].as_str().unwrap();
    for said in [
        "interface : FuelLine connect supply ::> tank.fuelOut to demand ::> engine.fuelIn;",
        "flow of Fuel from tank.fuelOut.fuel to engine.fuelIn.fuel;",
        "bind engine.power = doubled;",
        "satisfy powerReq by engine;",
        "then action check;",
        "if n > 3 then stop;",
        "else go;",
        "} else if n == 1 {",
        "} until n == 0;",
        "for i : Integer in (1, 2, 3) {",
        "accept when car.engine.power > 100 do send Go() to car then off;",
        "transition stopped first on if false then off;",
        "public import car::**[@Safety];",
        "private attribute color : Color = Color::red;",
        "comment about Engine /* engines\n     *   burn fuel */",
    ] {
        assert!(sysml.contains(said), "no `{said}` in\n{sysml}");
    }
    assert_eq!(exported(sysml), document, "{sysml}");
}

/// A stand-in for a model server: answers the next `count` connections,
/// each with what `answer` says for the request target, and keeps every
/// target it was asked for and every `Authorization` header it was sent.
fn model_server(
    count: usize,
    answer: impl Fn(&str) -> (String, String) + Send + 'static,
) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{BufRead, BufReader};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = std::sync::Arc::clone(&asked);
    std::thread::spawn(move || {
        for _ in 0..count {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let target = line.split(' ').nth(1).unwrap_or_default().to_string();
            loop {
                line.clear();
                let _ = reader.read_line(&mut line);
                if line.trim_end().is_empty() {
                    break;
                }
                if line.to_lowercase().starts_with("authorization:") {
                    seen.lock()
                        .unwrap()
                        .push(format!("auth {}", line.trim_end()));
                }
            }
            seen.lock().unwrap().push(target.clone());
            let (status, body) = answer(&target);
            let mut stream = stream;
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (base, asked)
}

/// The `api_` tools read what a model server holds, and say which server
/// without the secret its URL carries.
#[test]
fn the_api_tools_read_what_a_model_server_holds() {
    // a commit is the standard's JSON for a model: the one `export_json`
    // writes, as `sysml api push` sends it
    let document = answered(&built_in(&[call("export_json", json!({ "text": CAR }))])[0])
        ["document"]
        .to_string();
    let (base, asked) = model_server(5, move |target| {
        let ok = |body: &str| ("200 OK".to_string(), body.to_string());
        match target {
            "/projects" => ok(r#"[{"@id":"p1","@type":"Project","name":"Demo"}]"#),
            "/projects/p1/branches" => {
                ok(r#"[{"@id":"b1","@type":"Branch","name":"main","head":{"@id":"c1"}}]"#)
            }
            "/projects/p1/commits" => {
                ok(r#"[{"@id":"c1","@type":"Commit","description":"first"}]"#)
            }
            "/projects/p1/commits/c1/elements" => ok(&document),
            _ => (
                "404 Not Found".to_string(),
                r#"{"error":"no such thing"}"#.to_string(),
            ),
        }
    });
    let server = base.replace("http://", "http://user:secret@");
    let answers = built_in(&[
        call("api_projects", json!({ "server": server })),
        call("api_branches", json!({ "server": server, "project": "p1" })),
        call("api_commits", json!({ "server": server, "project": "p1" })),
        call(
            "api_elements",
            json!({ "server": server, "project": "p1", "commit": "c1", "limit": 5, "sysml": true }),
        ),
        call("api_commits", json!({ "server": server, "project": "p9" })),
        call("api_projects", json!({ "server": "ftp://somewhere" })),
        call("api_commits", json!({ "server": server })),
    ]);
    let projects = answered(&answers[0]);
    assert_eq!(projects["projects"][0]["name"], "Demo", "{projects}");
    assert_eq!(projects["server"], base, "the secret is not said back");
    let branches = answered(&answers[1]);
    assert_eq!(branches["branches"][0]["head"]["@id"], "c1", "{branches}");
    let commits = answered(&answers[2]);
    assert_eq!(commits["commits"][0]["description"], "first", "{commits}");

    // a page of the elements, and the whole commit as the notation
    let elements = answered(&answers[3]);
    assert_eq!(elements["elements"].as_array().unwrap().len(), 5);
    assert_eq!(elements["next_offset"], 5, "{}", elements["next_offset"]);
    assert!(elements["total"].as_u64().unwrap() > 5);
    let sysml = elements["model"]["sysml"].as_str().unwrap();
    assert!(sysml.contains("part def Truck :> Vehicle"), "{sysml}");
    assert_eq!(elements["model"]["checked"]["ok"], true);

    // a refusal is the server's, said without the secret
    assert_eq!(answers[4]["result"]["isError"], true);
    let said = answered(&answers[4])["error"].as_str().unwrap().to_string();
    assert!(said.contains("HTTP 404"), "{said}");
    assert!(said.contains("no such thing"), "{said}");
    assert!(!said.contains("secret"), "{said}");
    // a URL that is not a model server's, and a call short of what it
    // needs, are refused before anything is sent
    assert!(answered(&answers[5])["error"]
        .as_str()
        .unwrap()
        .contains("http://"));
    assert!(answered(&answers[6])["error"]
        .as_str()
        .unwrap()
        .contains("`project`"));
    // and what was asked was asked of that server, once each
    let asked: Vec<String> = asked
        .lock()
        .unwrap()
        .iter()
        .filter(|it| !it.starts_with("auth "))
        .cloned()
        .collect();
    assert_eq!(
        asked,
        [
            "/projects",
            "/projects/p1/branches",
            "/projects/p1/commits",
            "/projects/p1/commits/c1/elements",
            "/projects/p9/commits",
        ]
    );
}

/// The library's files and the project's are resources: listed a page at
/// a time, read by the URI they were listed under, and nothing else read.
#[test]
fn the_library_and_the_project_are_resources() {
    let dir = scratch("sysml-mcp-resources");
    std::fs::write(dir.join("car.sysml"), "package Car { part def Wheel; }\n").unwrap();
    let request = |id: u64, method: &str, params: Value| json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
    let answers = in_project(
        &dir,
        &[
            request(1, "resources/list", json!({})),
            request(2, "resources/list", json!({ "cursor": "50" })),
            request(
                3,
                "resources/read",
                json!({ "uri": "sysml://library/Kernel%20Libraries/Kernel%20Semantic%20Library/Base.kerml" }),
            ),
            // spelled with the spaces it stands for, it is the same file
            request(
                4,
                "resources/read",
                json!({ "uri": "sysml://library/Kernel Libraries/Kernel Semantic Library/Base.kerml" }),
            ),
            request(
                5,
                "resources/read",
                json!({ "uri": "file:///etc/hostname" }),
            ),
            request(6, "resources/list", json!({ "cursor": "nonsense" })),
            request(7, "resources/templates/list", json!({})),
        ],
    );
    let first = answers[0]["result"]["resources"].as_array().unwrap();
    assert_eq!(first.len(), 50);
    // the project first, by the file it is
    assert_eq!(first[0]["name"], "car.sysml", "{}", first[0]);
    assert_eq!(first[0]["mimeType"], "text/x-sysml");
    assert!(first[0]["description"].as_str().unwrap().contains("Car"));
    let uri = first[0]["uri"].as_str().unwrap().to_string();
    assert!(uri.starts_with("file:///"), "{uri}");
    assert!(first[1]["uri"]
        .as_str()
        .unwrap()
        .starts_with("sysml://library/"));
    assert_eq!(answers[0]["result"]["nextCursor"], "50");
    // every file once, the library's and the project's one
    let second = answers[1]["result"]["resources"].as_array().unwrap();
    assert_eq!(first.len() + second.len(), 94 + 1);
    assert!(answers[1]["result"]["nextCursor"].is_null());

    let base = &answers[2]["result"]["contents"][0];
    assert_eq!(base["mimeType"], "text/x-kerml");
    assert!(base["text"]
        .as_str()
        .unwrap()
        .contains("standard library package Base"));
    assert_eq!(answers[3]["result"]["contents"][0]["text"], base["text"]);

    // a file URI names a file of the project, and is no way to read others
    assert_eq!(answers[4]["error"]["code"], -32002, "{}", answers[4]);
    assert_eq!(answers[5]["error"]["code"], -32602, "{}", answers[5]);
    let read = in_project(&dir, &[request(8, "resources/read", json!({ "uri": uri }))]);
    assert_eq!(
        read[0]["result"]["contents"][0]["text"],
        "package Car { part def Wheel; }\n"
    );

    let template = &answers[6]["result"]["resourceTemplates"][0];
    assert_eq!(template["uriTemplate"], "sysml://library/{+path}");

    // and `definition` of a library name says which of them declares it
    let declared = answered(
        &in_project(
            &dir,
            &[call("definition", json!({ "element": "ISQ::MassValue" }))],
        )[0],
    );
    assert_eq!(
        declared["declared"]["resource"],
        "sysml://library/Domain%20Libraries/Quantities%20and%20Units/ISQBase.sysml",
        "{declared}"
    );
}

/// The prompts are the workflows the tools are for, each naming tools
/// that exist, with what it was given written in.
#[test]
fn the_prompts_are_the_workflows_with_their_arguments() {
    let request = |id: u64, method: &str, params: Value| json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
    let answers = session(&[
        request(1, "prompts/list", json!({})),
        request(2, "tools/list", json!({})),
        request(
            3,
            "prompts/get",
            json!({ "name": "rename_safely", "arguments": { "element": "Car::Wheel", "new_name": "Tyre" } }),
        ),
        request(
            4,
            "prompts/get",
            json!({ "name": "rename_safely", "arguments": { "element": "A" } }),
        ),
        request(5, "prompts/get", json!({ "name": "nothing" })),
        request(6, "prompts/get", json!({ "name": "review_requirements" })),
    ]);
    let prompts = answers[0]["result"]["prompts"].as_array().unwrap();
    let names: Vec<&str> = prompts
        .iter()
        .map(|it| it["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "write_model",
            "review_requirements",
            "rename_safely",
            "model_from_code"
        ]
    );
    let tools: Vec<String> = answers[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| format!("`{}`", it["name"].as_str().unwrap()))
        .collect();
    // each prompt's steps call tools that are there to call
    let steps = [
        (
            "write_model",
            &["notation", "library_search", "check", "format", "trace"][..],
        ),
        (
            "review_requirements",
            &["trace", "find", "relations", "impact"],
        ),
        ("rename_safely", &["references", "rename", "check"]),
        (
            "model_from_code",
            &["import_rust", "import_code", "check", "outline"],
        ),
    ];
    for (name, called) in steps {
        let arguments: serde_json::Map<String, Value> =
            prompts.iter().find(|it| it["name"] == name).unwrap()["arguments"]
                .as_array()
                .unwrap()
                .iter()
                .map(|it| (it["name"].as_str().unwrap().to_string(), json!("X")))
                .collect();
        let got = session(&[request(
            1,
            "prompts/get",
            json!({ "name": name, "arguments": arguments }),
        )]);
        let text = got[0]["result"]["messages"][0]["content"]["text"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(got[0]["result"]["messages"][0]["role"], "user");
        for tool in called {
            let tool = format!("`{tool}`");
            assert!(tools.contains(&tool), "{tool} is no tool");
            assert!(text.contains(&tool), "{name} does not call {tool}");
        }
        assert!(
            !text.contains('{'),
            "an argument left unfilled in {name}: {text}"
        );
    }

    let rename = answers[2]["result"]["messages"][0]["content"]["text"]
        .as_str()
        .unwrap();
    assert!(rename.contains("`element: Car::Wheel`"), "{rename}");
    assert!(rename.contains("`new_name: Tyre`"), "{rename}");
    assert_eq!(answers[3]["error"]["code"], -32602);
    assert!(answers[3]["error"]["message"]
        .as_str()
        .unwrap()
        .contains("new_name"));
    assert_eq!(answers[4]["error"]["code"], -32602);
    // an optional argument left out reads as what it stands for
    let review = answers[5]["result"]["messages"][0]["content"]["text"]
        .as_str()
        .unwrap();
    assert!(review.contains("the whole model"), "{review}");
}

/// An outline is answered a page of top-level elements at a time, and
/// names a redefinition by the name it answers to.
#[test]
fn an_outline_is_paged_and_names_what_a_redefinition_answers_to() {
    let text = "package A { part def X; }\npackage B { part def Y; }\npackage C {\n\
                \tpart def V { part w; }\n\
                \tpart def T :> V { part :>> w { part hub; } }\n}\n";
    let answers = session(&[
        call("outline", json!({ "text": text, "limit": 2 })),
        call("outline", json!({ "text": text, "offset": 2, "depth": 4 })),
        call("outline", json!({ "text": text, "limit": "two" })),
    ]);
    let first = answered(&answers[0]);
    assert_eq!(first["elements"].as_array().unwrap().len(), 2, "{first}");
    assert_eq!(first["total"], 3);
    assert_eq!(first["truncated"], true);
    assert_eq!(first["next_offset"], 2);
    assert!(
        first["note"].as_str().unwrap().contains("`offset: 2`"),
        "{first}"
    );
    let rest = answered(&answers[1]);
    assert_eq!(rest["elements"][0]["name"], "C", "{rest}");
    assert!(rest.get("next_offset").is_none(), "{rest}");
    // `part :>> w` declares no name and answers to `w`; what is inside it
    // was `C::T::'?'::hub`, a name no tool could be handed back
    let shown = rest.to_string();
    assert!(shown.contains("\"C::T::w\""), "{shown}");
    assert!(shown.contains("\"C::T::w::hub\""), "{shown}");
    assert!(!shown.contains("'?'"), "{shown}");
    assert_eq!(answers[2]["result"]["isError"], true);
}

/// The code of a large model comes a page at a time, cut at the end of a
/// line, and the pages put together are the whole of it.
#[test]
fn generate_rust_answers_a_page_at_a_time() {
    let text = "package P {\n\
                \tpart def A { attribute x; }\n\
                \tpart def B { attribute y; }\n\
                \tpart def C { attribute z; }\n}\n";
    // one server for every page, as a client asks them
    let mut server = sysml_cli::mcp::Server::without_library(None);
    let mut ask =
        |arguments: Value| answered(&server.handle(&call("generate_rust", arguments)).unwrap());
    let whole = ask(json!({ "text": text }));
    let rust = whole["rust"].as_str().unwrap().to_string();
    assert!(whole.get("truncated").is_none(), "{whole}");
    assert_eq!(whole["total_bytes"], rust.len());

    let mut pages = String::new();
    let mut offset = 0;
    let mut asked = 0;
    loop {
        let page = ask(json!({ "text": text, "offset": offset, "max_bytes": 120 }));
        let got = page["rust"].as_str().unwrap();
        assert!(
            got.len() <= 120 || !got[..got.len() - 1].contains('\n'),
            "{got}"
        );
        pages.push_str(got);
        asked += 1;
        match page["next_offset"].as_u64() {
            Some(next) => {
                assert!(
                    got.ends_with('\n'),
                    "a page ends at the end of a line: {got:?}"
                );
                assert_eq!(page["truncated"], true);
                offset = next as usize;
            }
            None => break,
        }
    }
    assert!(asked > 1);
    assert_eq!(pages, rust);
    // and a page starts where one was said to
    let wrong = server
        .handle(&call(
            "generate_rust",
            json!({ "text": text, "offset": rust.len() + 1 }),
        ))
        .unwrap();
    assert_eq!(wrong["result"]["isError"], true);
}

/// `satisfy r by switch.keypad;` names its satisfier with a feature chain.
/// The chain is an anonymous feature, so walking up to a named owner found
/// the package, and the matrix said the package satisfies `r`.
const CHAINED: &str = "\
package Platform {
    part platformSwitch { part keypad; }
}
package Chained {
    private import Platform::platformSwitch;
    part switch :> platformSwitch;
    requirement <'R-1'> steps;
    satisfy steps by switch.keypad;
}
";

#[test]
fn a_chained_satisfier_is_the_feature_the_chain_ends_at() {
    let answers = session(&[
        call("trace", json!({ "text": CHAINED })),
        call("relations", json!({ "text": CHAINED, "element": "R-1" })),
    ]);
    let matrix = answered(&answers[0]);
    let row = &matrix["requirements"][0];
    assert_eq!(
        row["satisfied_by"][0]["name"], "Platform::platformSwitch::keypad",
        "{matrix}"
    );
    let related = answered(&answers[1]);
    let incoming = links(&related, "incoming");
    assert!(
        incoming.contains(&"satisfies Platform::platformSwitch::keypad".to_string()),
        "{related}"
    );
}

/// A satisfier that does not resolve -- a platform model not loaded, so
/// `switch.keypad` reaches nothing -- satisfies nothing. Credited to the
/// nearest named owner instead, the matrix said the package satisfies `r`.
/// A `satisfy` written without `by` is still its owner's.
#[test]
fn an_unresolved_satisfier_satisfies_nothing() {
    let text = "\
package Loose {
    part switch :> Missing::platformSwitch;
    requirement <'R-1'> steps;
    requirement <'R-2'> quiet;
    satisfy steps by switch.keypad;
    part plant { satisfy quiet; }
}
";
    let answers = session(&[
        call("trace", json!({ "text": text })),
        call("relations", json!({ "text": text, "element": "R-1" })),
    ]);
    let matrix = answered(&answers[0]);
    let row = |name: &str| {
        matrix["requirements"]
            .as_array()
            .unwrap()
            .iter()
            .find(|it| it["name"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(row("Loose::steps")["satisfied_by"], json!([]), "{matrix}");
    assert_eq!(
        row("Loose::quiet")["satisfied_by"][0]["name"],
        "Loose::plant",
        "{matrix}"
    );
    let related = answered(&answers[1]);
    assert!(
        !links(&related, "incoming")
            .iter()
            .any(|it| it.starts_with("satisfies")),
        "{related}"
    );
}

/// A platform checked out beside the model is a second root: `--project`
/// given again, or `SYSML_PROJECT_PATH` as a path list, as `PATH` is. The
/// union is the project. A root inside another, or a file reached twice,
/// is read once, or everything in it would be declared twice. Each root
/// that is not a directory is refused at startup, by its path.
#[test]
fn several_roots_are_one_project() {
    let dir = scratch("sysml-mcp-roots");
    let (project, platform) = (dir.join("project"), dir.join("platform"));
    std::fs::create_dir_all(project.join("sub")).unwrap();
    std::fs::create_dir_all(&platform).unwrap();
    std::fs::write(
        platform.join("parts.sysml"),
        "package Parts { part def Wheel; }\n",
    )
    .unwrap();
    std::fs::write(
        project.join("sub/car.sysml"),
        "package Car { private import Parts::*; part w : Wheel; }\n",
    )
    .unwrap();
    let run = |args: &[&str], list: Option<std::ffi::OsString>| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sysml"));
        command
            .arg("mcp")
            .args(args)
            .env_remove("SYSML_PROJECT_PATH")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(list) = list {
            command.env("SYSML_PROJECT_PATH", list);
        }
        let mut child = command.spawn().unwrap();
        let line = format!("{}\n", call("check", json!({})));
        let _ = child.stdin.take().unwrap().write_all(line.as_bytes());
        child.wait_with_output().unwrap()
    };
    let checked = |out: std::process::Output| -> Value {
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        answered(&serde_json::from_slice(&out.stdout).unwrap())
    };
    let (p, f, sub) = (
        project.to_str().unwrap(),
        platform.to_str().unwrap(),
        project.join("sub"),
    );

    let answer = checked(run(
        &[
            "--project",
            p,
            "--project",
            f,
            "--project",
            sub.to_str().unwrap(),
        ],
        None,
    ));
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["references"], 2, "{answer}");
    assert_eq!(
        answer["project"],
        json!([p, f, sub.to_str().unwrap()]),
        "{answer}"
    );

    let list = std::env::join_paths([&project, &platform]).unwrap();
    let answer = checked(run(&[], Some(list)));
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["references"], 2, "{answer}");

    let missing = dir.join("missing");
    let out = run(
        &["--project", p, "--project", missing.to_str().unwrap()],
        None,
    );
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains(missing.to_str().unwrap()), "{said}");
}

/// A client that has nothing to say of a call may say `null`.
#[test]
fn a_call_may_be_given_no_arguments_at_all() {
    let answers = session(&[call("library_search", Value::Null)]);
    assert_eq!(answers[0]["result"]["isError"], false, "{answers:?}");
}

/// What one element is said to be to another is said once, and the name
/// it is written with again says nothing more.
#[test]
fn what_one_element_is_to_another_is_listed_once() {
    let text = "part def S { part a; part b :> a; allocate b to a; }\n";
    let answers = session(&[call(
        "relations",
        json!({ "text": text, "element": "S::b" }),
    )]);
    let said = answered(&answers[0]);
    let outgoing = said["outgoing"].as_array().unwrap();
    assert_eq!(outgoing.len(), 1, "{said}");
    assert_eq!(outgoing[0]["relation"], "allocated_to");
}
