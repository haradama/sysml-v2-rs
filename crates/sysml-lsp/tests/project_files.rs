//! A model is written across files that import each other, and only one
//! of them is in front of you at a time. The server has to see the rest
//! of the project on disk, or every import into a sibling file reads as
//! an unresolved reference in a file that is perfectly correct.

mod common;

use common::{serving, Client};
use lsp_types::notification::Notification as _;
use lsp_types::request::Request as _;
use serde_json::{json, Value};

#[test]
fn a_sibling_file_resolves_without_being_open() {
    let root = std::env::temp_dir().join("sysml-lsp-project-test");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("model")).unwrap();
    std::fs::create_dir_all(root.join("lib")).unwrap();
    // the server answers with canonical paths, so the test has to ask
    // with them too -- a temp directory is a symlink on some systems
    let root = std::fs::canonicalize(&root).unwrap();
    // a library, so the exclusion of the library directory is exercised
    // even though it sits inside the workspace folder
    std::fs::write(
        root.join("lib/Base.sysml"),
        "package Base {\n    part def Anything;\n}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("model/hardware.sysml"),
        "package Hardware {\n    private import Base::*;\n    part def Board :> Anything;\n}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("model/app.sysml"),
        "package App {\n    private import Hardware::*;\n    part uno : Board;\n}\n",
    )
    .unwrap();

    let (mut client, handle) = serving();
    let root_uri = lsp_types::Url::from_file_path(&root).unwrap();
    client.request(
        lsp_types::request::Initialize::METHOD,
        json!({
            "capabilities": {},
            "workspaceFolders": [{ "uri": root_uri, "name": "project" }],
            "initializationOptions": { "libraryPath": root.join("lib").to_str().unwrap() }
        }),
    );
    client.notify(lsp_types::notification::Initialized::METHOD, json!({}));

    // only `app.sysml` is open; `Board` lives in a file nobody opened
    let app = lsp_types::Url::from_file_path(root.join("model/app.sysml")).unwrap();
    let text = std::fs::read_to_string(root.join("model/app.sysml")).unwrap();
    client.notify(
        lsp_types::notification::DidOpenTextDocument::METHOD,
        json!({ "textDocument": { "uri": app, "languageId": "sysml", "version": 1, "text": text } }),
    );
    let found = client.diagnostics(1);
    assert!(found[app.as_str()].is_empty(), "{found:?}");

    // and it can be jumped to, in the file on disk
    let definition = client.request(
        lsp_types::request::GotoDefinition::METHOD,
        json!({
            "textDocument": { "uri": app },
            "position": { "line": 2, "character": 16 }
        }),
    );
    assert!(
        definition["uri"]
            .as_str()
            .unwrap()
            .ends_with("hardware.sysml"),
        "{definition}"
    );

    // a rename reaches the declaration in a file nobody opened: refusing
    // every rename that crosses a closed file would refuse nearly all of
    // them, and doing it in the open files alone would break the model
    let hardware = lsp_types::Url::from_file_path(root.join("model/hardware.sysml")).unwrap();
    let rename = client.request(
        lsp_types::request::Rename::METHOD,
        json!({
            "textDocument": { "uri": app },
            "position": { "line": 2, "character": 16 },
            "newName": "Panel"
        }),
    );
    let changes = rename["changes"].as_object().unwrap();
    assert_eq!(changes.len(), 2, "{rename}");
    assert_eq!(changes[app.as_str()].as_array().unwrap().len(), 1);
    assert_eq!(changes[hardware.as_str()].as_array().unwrap().len(), 1);

    // opening the sibling must not declare it twice: the file is read
    // from its buffer instead of from disk
    let hardware_text = std::fs::read_to_string(root.join("model/hardware.sysml")).unwrap();
    client.notify(
        lsp_types::notification::DidOpenTextDocument::METHOD,
        json!({ "textDocument": { "uri": hardware, "languageId": "sysml", "version": 1, "text": hardware_text } }),
    );
    // only the newly opened one is published: what this server has to
    // say about `app` has not changed, and saying it again is work an
    // editor does over
    let found = client.diagnostics(1);
    assert!(found[hardware.as_str()].is_empty(), "{found:?}");

    // an edit in the open sibling reaches the file that imports it
    client.notify(
        lsp_types::notification::DidChangeTextDocument::METHOD,
        json!({
            "textDocument": { "uri": hardware, "version": 2 },
            "contentChanges": [{ "text":
                "package Hardware {\n    private import Base::*;\n    part def Panel :> Anything;\n}\n" }]
        }),
    );
    let found = client.diagnostics(2);
    assert_eq!(
        Client::messages(&found[app.as_str()]),
        ["unresolved reference `Board`"]
    );

    // closing it puts the file back the way it is on disk
    client.notify(
        lsp_types::notification::DidCloseTextDocument::METHOD,
        json!({ "textDocument": { "uri": hardware } }),
    );
    client.notify(
        lsp_types::notification::DidChangeTextDocument::METHOD,
        json!({
            "textDocument": { "uri": app, "version": 2 },
            "contentChanges": [{ "text": "package App {\n    private import Hardware::*;\n    part uno : Board;\n}\n" }]
        }),
    );
    // closing publishes an empty set for the file that was closed, so
    // the editor stops showing what this server last said about it
    let found = client.diagnostics(2);
    assert!(found[hardware.as_str()].is_empty(), "{found:?}");
    assert!(found[app.as_str()].is_empty(), "{found:?}");

    client.request(lsp_types::request::Shutdown::METHOD, Value::Null);
    client.notify(lsp_types::notification::Exit::METHOD, json!({}));
    handle.join().unwrap();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn excluded_directories_are_not_the_project() {
    let root = std::env::temp_dir().join("sysml-lsp-exclude-test");
    let _ = std::fs::remove_dir_all(&root);
    for dir in ["model", "vendor", "elsewhere"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    let root = std::fs::canonicalize(&root).unwrap();
    std::fs::write(
        root.join("vendor/Vendored.sysml"),
        "package Vendored {\n    part def Borrowed;\n}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("elsewhere/Other.sysml"),
        "package Other {\n    part def Foreign;\n}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("model/mine.sysml"),
        "package Mine {\n    part def Own;\n}\n",
    )
    .unwrap();
    // the right extension, and not text: a file can be listed and still
    // be unreadable, whether because it is binary or because it is gone
    std::fs::write(root.join("model/binary.sysml"), [0xff, 0xfe, 0x00]).unwrap();

    let (mut client, handle) = serving();
    let root_uri = lsp_types::Url::from_file_path(&root).unwrap();
    client.request(
        lsp_types::request::Initialize::METHOD,
        json!({
            "capabilities": {},
            "workspaceFolders": [{ "uri": root_uri, "name": "project" }],
            // one relative to the workspace folder, one absolute
            "initializationOptions": { "noLibrary": true, "excludePaths": [
                "vendor",
                root.join("elsewhere").to_str().unwrap(),
            ] }
        }),
    );
    client.notify(lsp_types::notification::Initialized::METHOD, json!({}));

    let app = lsp_types::Url::from_file_path(root.join("model/app.sysml")).unwrap();
    let text = "package App {\n    part a : Mine::Own;\n    part b : Vendored::Borrowed;\n    \
                part c : Other::Foreign;\n}\n";
    client.notify(
        lsp_types::notification::DidOpenTextDocument::METHOD,
        json!({ "textDocument": { "uri": app, "languageId": "sysml", "version": 1, "text": text } }),
    );
    let found = client.diagnostics(1);
    assert_eq!(
        Client::messages(&found[app.as_str()]),
        [
            "unresolved reference `Vendored::Borrowed`",
            "unresolved reference `Other::Foreign`",
        ]
    );

    client.request(lsp_types::request::Shutdown::METHOD, Value::Null);
    client.notify(lsp_types::notification::Exit::METHOD, json!({}));
    handle.join().unwrap();
    let _ = std::fs::remove_dir_all(&root);
}

/// A document opened from an excluded directory is read in the company
/// it was written in.
///
/// The exclusion is there so that opening one file does not pay for
/// reading a whole vendored corpus -- not so that a file read out of one
/// reports every name its other half declares as unresolved.
#[test]
fn a_document_from_an_excluded_directory_is_read_with_the_files_beside_it() {
    let root = std::env::temp_dir().join("sysml-lsp-beside-test");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("vendor/example/parts")).unwrap();
    std::fs::create_dir_all(root.join("model")).unwrap();
    let root = std::fs::canonicalize(&root).unwrap();
    // a directory below the one the document is in, which the reading
    // and the drawing both reach
    std::fs::write(
        root.join("vendor/example/parts/Definitions.sysml"),
        "package Definitions {\n    part def Wheel;\n}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("model/mine.sysml"),
        "package Mine {\n    part def Own;\n}\n",
    )
    .unwrap();

    let (mut client, handle) = serving();
    let root_uri = lsp_types::Url::from_file_path(&root).unwrap();
    client.request(
        lsp_types::request::Initialize::METHOD,
        json!({
            "capabilities": {},
            "workspaceFolders": [{ "uri": root_uri, "name": "project" }],
            "initializationOptions": { "noLibrary": true, "excludePaths": [
                "vendor",
                lsp_types::Url::from_file_path(root.join("elsewhere")).unwrap(),
            ] }
        }),
    );
    client.notify(lsp_types::notification::Initialized::METHOD, json!({}));

    // the usages half of the vendored model, opened on its own
    let usages = lsp_types::Url::from_file_path(root.join("vendor/example/Usages.sysml")).unwrap();
    let text = "package Usages {\n    private import Definitions::*;\n    part w : Wheel;\n}\n";
    std::fs::write(root.join("vendor/example/Usages.sysml"), text).unwrap();
    client.notify(
        lsp_types::notification::DidOpenTextDocument::METHOD,
        json!({ "textDocument": { "uri": usages, "languageId": "sysml", "version": 1,
                                  "text": text } }),
    );
    let found = client.diagnostics(1);
    assert_eq!(Client::messages(&found[usages.as_str()]), [] as [String; 0]);

    // the file alone declares no definition, so its own drawing is the
    // one usage, named for the type no box says; the folder it was
    // written in declares that type
    let alone = client.request("sysml/diagram", json!({ "uri": usages }));
    let svg = alone["svg"].as_str().unwrap();
    assert_eq!(svg.matches("<rect class=\"box\"").count(), 1, "{svg}");
    assert!(svg.contains(">w : Wheel<"), "{svg}");
    let folder = client.request(
        "sysml/diagram",
        json!({ "uri": usages, "scope": "directory" }),
    );
    let svg = folder["svg"].as_str().unwrap();
    assert_eq!(svg.matches("<rect class=\"box\"").count(), 2, "{svg}");
    assert!(svg.contains(">Wheel<"), "{svg}");

    // What the document brought in, it takes away when it closes: the
    // files beside it must not go on being answered for until the server
    // restarts.
    let wheels = |client: &mut Client| {
        let found = client.request(
            lsp_types::request::WorkspaceSymbolRequest::METHOD,
            json!({ "query": "Wheel" }),
        );
        found.as_array().unwrap().len()
    };
    assert_eq!(wheels(&mut client), 1);
    client.notify(
        lsp_types::notification::DidCloseTextDocument::METHOD,
        json!({ "textDocument": { "uri": usages } }),
    );
    assert_eq!(wheels(&mut client), 0);

    client.request(lsp_types::request::Shutdown::METHOD, Value::Null);
    client.notify(lsp_types::notification::Exit::METHOD, json!({}));
    handle.join().unwrap();
    let _ = std::fs::remove_dir_all(&root);
}

/// A root package of one's own named after one of the standard
/// library's still resolves -- each side reads its own -- but the name
/// then means one thing here and another in the library, and nothing in
/// the file says so.
#[test]
fn a_package_named_after_a_library_one_is_pointed_out() {
    let root = std::env::temp_dir().join("sysml-lsp-collision-test");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("model")).unwrap();
    std::fs::create_dir_all(root.join("lib")).unwrap();
    let root = std::fs::canonicalize(&root).unwrap();
    std::fs::write(
        root.join("lib/Requirements.sysml"),
        "standard library package Requirements {\n    part def RequirementCheck;\n}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("model/mine.sysml"),
        "package Requirements {\n    part def Safe;\n}\n",
    )
    .unwrap();

    let (mut client, handle) = serving();
    let root_uri = lsp_types::Url::from_file_path(&root).unwrap();
    client.request(
        lsp_types::request::Initialize::METHOD,
        json!({
            "capabilities": {},
            "workspaceFolders": [{ "uri": root_uri, "name": "project" }],
            "initializationOptions": { "libraryPath": root.join("lib").to_str().unwrap() }
        }),
    );
    client.notify(lsp_types::notification::Initialized::METHOD, json!({}));

    let mine = lsp_types::Url::from_file_path(root.join("model/mine.sysml")).unwrap();
    let text = std::fs::read_to_string(root.join("model/mine.sysml")).unwrap();
    client.notify(
        lsp_types::notification::DidOpenTextDocument::METHOD,
        json!({ "textDocument": { "uri": mine, "languageId": "sysml", "version": 1, "text": text } }),
    );
    let found = client.diagnostics(1);
    assert_eq!(
        Client::messages(&found[mine.as_str()]),
        ["`Requirements` is also a root package of the standard library"]
    );

    client.request(lsp_types::request::Shutdown::METHOD, Value::Null);
    client.notify(lsp_types::notification::Exit::METHOD, json!({}));
    handle.join().unwrap();
    let _ = std::fs::remove_dir_all(&root);
}

/// A fresh directory to be a workspace folder, with every link resolved
/// -- a temporary directory is one on some systems.
fn workspace(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::canonicalize(&root).unwrap()
}

/// A server serving `root` as its one workspace folder.
fn over(root: &std::path::Path) -> (Client, std::thread::JoinHandle<()>) {
    let (mut client, handle) = serving();
    let root_uri = lsp_types::Url::from_file_path(root).unwrap();
    client.request(
        lsp_types::request::Initialize::METHOD,
        json!({
            "capabilities": {},
            "initializationOptions": { "noLibrary": true },
            "workspaceFolders": [{ "uri": root_uri, "name": "project" }],
        }),
    );
    client.notify(lsp_types::notification::Initialized::METHOD, json!({}));
    (client, handle)
}

/// How many places in the whole workspace answer to a name.
fn declarations(client: &mut Client, name: &str) -> usize {
    client
        .request(
            lsp_types::request::WorkspaceSymbolRequest::METHOD,
            json!({ "query": name }),
        )
        .as_array()
        .unwrap()
        .len()
}

#[test]
fn a_uri_encoded_the_way_vscode_encodes_it_names_the_file_the_scan_found() {
    let root = workspace("sysml-lsp-encoded-uri-test");
    let path = root.join("plant (v2)+a@b,'c'.sysml");
    let text = "package Weird {\n    part def Thing;\n}\n";
    std::fs::write(&path, text).unwrap();

    let (mut client, handle) = over(&root);
    // VSCode percent-encodes characters this server's URL type leaves
    // alone; compared as strings the buffer and the scanned file are
    // then two files, and everything in them is declared twice
    let spelled = lsp_types::Url::from_file_path(&path).unwrap().to_string();
    let encoded = spelled
        .replace('(', "%28")
        .replace(')', "%29")
        .replace('+', "%2B")
        .replace('@', "%40")
        .replace('\'', "%27")
        .replace(',', "%2C");
    assert_ne!(encoded, spelled, "nothing in the name needed encoding");
    client.notify(
        lsp_types::notification::DidOpenTextDocument::METHOD,
        json!({ "textDocument": {
            "uri": encoded, "languageId": "sysml", "version": 1, "text": text
        }}),
    );
    client.diagnostics(1);
    assert_eq!(declarations(&mut client, "Thing"), 1);
    client.stop(handle);
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn a_file_reached_through_a_link_is_still_one_file() {
    let root = workspace("sysml-lsp-linked-workspace-test");
    std::fs::create_dir_all(root.join("real")).unwrap();
    std::os::unix::fs::symlink(root.join("real"), root.join("link")).unwrap();
    let text = "package M {\n    part def Thing;\n    part t : Thing;\n}\n";
    std::fs::write(root.join("real/m.sysml"), text).unwrap();

    // the folder is opened through the link, the document through the
    // path the link points at -- which is how an editor that resolves
    // one and not the other made this server analyse the file twice
    let (mut client, handle) = over(&root.join("link"));
    let uri = lsp_types::Url::from_file_path(root.join("real/m.sysml")).unwrap();
    client.notify(
        lsp_types::notification::DidOpenTextDocument::METHOD,
        json!({ "textDocument": {
            "uri": uri, "languageId": "sysml", "version": 1, "text": text
        }}),
    );
    client.diagnostics(1);
    assert_eq!(declarations(&mut client, "Thing"), 1);

    // and the answer names the file the way the client asked about it,
    // not the way the scan happened to reach it
    let definition = client.request(
        lsp_types::request::GotoDefinition::METHOD,
        json!({
            "textDocument": { "uri": uri },
            "position": { "line": 2, "character": 14 }
        }),
    );
    assert_eq!(definition["uri"], Value::String(uri.to_string()));
    client.stop(handle);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_file_written_after_startup_belongs_to_the_project() {
    let root = workspace("sysml-lsp-fresh-file-test");
    let app = root.join("app.sysml");
    std::fs::write(&app, "package App {\n    part x : New::Thing;\n}\n").unwrap();
    let (mut client, handle) = over(&root);
    let app_uri = lsp_types::Url::from_file_path(&app).unwrap();
    let open = |client: &mut Client, uri: &lsp_types::Url, text: &str| {
        client.notify(
            lsp_types::notification::DidOpenTextDocument::METHOD,
            json!({ "textDocument": {
                "uri": uri, "languageId": "sysml", "version": 1, "text": text
            }}),
        );
    };
    open(
        &mut client,
        &app_uri,
        "package App {\n    part x : New::Thing;\n}\n",
    );
    let found = client.diagnostics(1);
    assert_eq!(
        Client::messages(&found[app_uri.as_str()]),
        ["unresolved reference `New::Thing`"]
    );

    // the project was scanned once, at startup; this file was not there
    let fresh = root.join("new.sysml");
    std::fs::write(&fresh, "package New {\n    part def Thing;\n}\n").unwrap();
    client.notify(
        lsp_types::notification::DidChangeWatchedFiles::METHOD,
        json!({ "changes": [{ "uri": lsp_types::Url::from_file_path(&fresh).unwrap(), "type": 1 }] }),
    );
    let found = client.diagnostics(1);
    assert!(found[app_uri.as_str()].is_empty(), "{found:?}");

    // a buffer opened with unsaved changes already in it -- an editor
    // restored from an earlier session -- says what the file does not
    let fresh_uri = lsp_types::Url::from_file_path(&fresh).unwrap();
    open(
        &mut client,
        &fresh_uri,
        "package New {\n    part def Other;\n}\n",
    );
    let found = client.diagnostics(2);
    assert_eq!(
        Client::messages(&found[app_uri.as_str()]),
        ["unresolved reference `New::Thing`"]
    );
    assert!(found[fresh_uri.as_str()].is_empty(), "{found:?}");

    // and closing it hands the file on disk back its say
    client.notify(
        lsp_types::notification::DidCloseTextDocument::METHOD,
        json!({ "textDocument": { "uri": fresh_uri } }),
    );
    let found = client.diagnostics(2);
    assert!(found[app_uri.as_str()].is_empty(), "{found:?}");
    client.stop(handle);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_internal_view_draws_the_element_in_front_of_you() {
    // `Part` names a definition in every other file of a project as
    // readily as the one being looked at, so the drawing must not be of
    // whichever the model happens to hold first -- which, with the
    // standard library loaded, is never the reader's.
    let root = workspace("sysml-lsp-internal-view-test");
    std::fs::write(
        root.join("elsewhere.sysml"),
        "package Elsewhere {\n    part def Part;\n}\n",
    )
    .unwrap();
    let (mut client, handle) = over(&root);
    let uri = lsp_types::Url::from_file_path(root.join("mine.sysml")).unwrap();
    client.notify(
        lsp_types::notification::DidOpenTextDocument::METHOD,
        json!({ "textDocument": { "uri": uri, "languageId": "sysml", "version": 1, "text":
            "package Mine {\n    part def Part {\n        part w : Wheel;\n    }\n    part def Wheel;\n}\n" }}),
    );
    client.diagnostics(1);

    let drawn = |client: &mut Client, element: &str| {
        client.request(
            "sysml/diagram",
            json!({ "uri": uri, "view": "internal", "element": element }),
        )["svg"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert!(drawn(&mut client, "Part").contains("w : Wheel"));
    // and a qualified name says which one, wherever it is
    assert!(!drawn(&mut client, "Elsewhere::Part").contains("w : Wheel"));
    client.stop(handle);
    let _ = std::fs::remove_dir_all(&root);
}

/// A `sysml/files` this server cannot read.
///
/// The client is the only side that can read a workspace where there is
/// no filesystem, so this notification is how the project changes there
/// -- and a client with a bug of its own sending the wrong shape is not
/// a reason to take the editor's language support away. It is said in
/// the one channel a client is listening on, and the session goes on.
#[test]
fn a_handover_this_server_cannot_read_is_said_rather_than_obeyed() {
    let (mut client, handle) = serving();
    client.request(
        lsp_types::request::Initialize::METHOD,
        json!({ "capabilities": {}, "initializationOptions": { "noLibrary": true } }),
    );
    client.notify(lsp_types::notification::Initialized::METHOD, json!({}));

    // `files` is an array of `{ uri, text }`, and this is not
    client.notify("sysml/files", json!({ "files": "everything, please" }));

    // Nothing answers a notification, so what there is to read is the
    // log it leaves: the server takes its messages in order, so this is
    // the next thing it says.
    let said = loop {
        if let lsp_server::Message::Notification(note) = client.recv() {
            if note.method == "window/logMessage" {
                break note.params["message"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
            }
        }
    };
    assert!(said.contains("sysml/files"), "{said}");
    assert!(said.contains("cannot read"), "{said}");

    // and the session is still a session
    let symbols = client.request(
        lsp_types::request::WorkspaceSymbolRequest::METHOD,
        json!({ "query": "" }),
    );
    assert!(symbols.is_array(), "{symbols}");
    client.stop(handle);
}

/// A buffer with no file under it -- a new file not saved yet, an
/// `untitled:` one, a file deleted while it was open -- declares what it
/// says as much as one on disk does. An open project file whose buffer
/// still matched the disk must be resolved again when one arrives, or
/// `part a : B;` would go on underlining `B` after `part def B;` was
/// opened beside it, and hover on `B` would answer nothing, until `a` was
/// edited. A buffer that differs from its file is not the only trigger;
/// the answer cannot depend on that.
#[test]
fn a_buffer_with_no_file_under_it_is_what_the_project_resolves_against() {
    let root = workspace("sysml-lsp-buffer-only-test");
    let a = root.join("a.sysml");
    std::fs::write(&a, "part a : B;\n").unwrap();
    let (mut client, handle) = over(&root);
    let a_uri = lsp_types::Url::from_file_path(&a).unwrap();
    let open = |client: &mut Client, uri: &str, text: &str| {
        client.notify(
            lsp_types::notification::DidOpenTextDocument::METHOD,
            json!({ "textDocument": {
                "uri": uri, "languageId": "sysml", "version": 1, "text": text
            }}),
        );
    };
    open(&mut client, a_uri.as_str(), "part a : B;\n");
    let found = client.diagnostics(1);
    assert_eq!(
        Client::messages(&found[a_uri.as_str()]),
        ["unresolved reference `B`"]
    );
    let hover = |client: &mut Client| {
        client.request(
            lsp_types::request::HoverRequest::METHOD,
            json!({
                "textDocument": { "uri": a_uri },
                "position": { "line": 0, "character": 9 }
            }),
        )
    };

    // not on disk: a file the editor has made and not yet written
    let b_uri = lsp_types::Url::from_file_path(root.join("b.sysml")).unwrap();
    open(&mut client, b_uri.as_str(), "part def B;\n");
    let found = client.diagnostics(2);
    assert!(found[a_uri.as_str()].is_empty(), "{found:?}");
    assert!(!hover(&mut client).is_null(), "hover on `B` finds it");
    client.notify(
        lsp_types::notification::DidCloseTextDocument::METHOD,
        json!({ "textDocument": { "uri": b_uri } }),
    );
    // the closed one cleared, and `a` without it
    let found = client.diagnostics(2);
    assert_eq!(
        Client::messages(&found[a_uri.as_str()]),
        ["unresolved reference `B`"]
    );

    // and one that is no file at all
    open(&mut client, "untitled:Untitled-1", "part def B;\n");
    let found = client.diagnostics(2);
    assert!(found[a_uri.as_str()].is_empty(), "{found:?}");
    assert!(!hover(&mut client).is_null(), "hover on `B` finds it");
    client.notify(
        lsp_types::notification::DidCloseTextDocument::METHOD,
        json!({ "textDocument": { "uri": "untitled:Untitled-1" } }),
    );
    client.diagnostics(2);

    // A new file saved and then closed is the file on disk from then on,
    // though the project was read before it was written. With no watcher
    // to say so, closing it is what says so.
    open(&mut client, b_uri.as_str(), "part def B;\n");
    client.diagnostics(2);
    std::fs::write(root.join("b.sysml"), "part def B;\n").unwrap();
    client.notify(
        lsp_types::notification::DidSaveTextDocument::METHOD,
        json!({ "textDocument": { "uri": b_uri } }),
    );
    client.notify(
        lsp_types::notification::DidCloseTextDocument::METHOD,
        json!({ "textDocument": { "uri": b_uri } }),
    );
    // `a` says what it said, so only the closed one is published: what
    // `a` resolves against is asked by hovering on the name
    let found = client.diagnostics(1);
    assert!(found[b_uri.as_str()].is_empty(), "{found:?}");
    assert!(!hover(&mut client).is_null(), "hover on `B` finds it");
    client.stop(handle);
    let _ = std::fs::remove_dir_all(&root);
}

/// What an unedited file says does not depend on whether the file it
/// names is saved. `Wheel` in `a` and in `c` is the one `Base` has, before
/// `b` is edited and after: `c` misses no name without `b`, and reads a
/// file that does.
#[test]
fn an_unsaved_file_changes_nothing_of_what_names_it() {
    let root = workspace("sysml-lsp-unsaved-neighbour-test");
    let texts = [
        (
            "a.sysml",
            "package A { private import B::*; part def Wheel; part def Car :> Base {\n\
             part w : Wheel;\n} }\n",
        ),
        (
            "b.sysml",
            "package B { part def Base { part def Wheel; } }\n",
        ),
        (
            "c.sysml",
            "package C { private import A::*; part def Truck :> Car {\n\
             part w : Wheel;\n} }\n",
        ),
        (
            "d.sysml",
            "package D { part def Wheel;\npart w : Wheel;\n }\n",
        ),
    ];
    for (name, text) in texts {
        std::fs::write(root.join(name), text).unwrap();
    }
    let (mut client, handle) = over(&root);
    let uri = |name: &str| lsp_types::Url::from_file_path(root.join(name)).unwrap();
    for (name, text) in texts {
        client.notify(
            lsp_types::notification::DidOpenTextDocument::METHOD,
            json!({ "textDocument": {
                "uri": uri(name), "languageId": "sysml", "version": 1, "text": text
            }}),
        );
        client.diagnostics_for(uri(name).as_str());
    }
    let wheels = |client: &mut Client| -> Vec<String> {
        ["a.sysml", "c.sysml", "d.sysml"]
            .iter()
            .map(|name| {
                let found = client.request(
                    lsp_types::request::GotoDefinition::METHOD,
                    json!({
                        "textDocument": { "uri": uri(name) },
                        "position": { "line": 1, "character": 10 }
                    }),
                );
                let at = found["uri"].as_str().unwrap_or("nothing");
                at.rsplit('/').next().unwrap_or(at).to_string()
            })
            .collect()
    };
    let saved = wheels(&mut client);
    assert_eq!(saved, ["b.sysml", "b.sysml", "d.sysml"]);
    for version in 2..4 {
        client.notify(
            lsp_types::notification::DidChangeTextDocument::METHOD,
            json!({
                "textDocument": { "uri": uri("b.sysml"), "version": version },
                "contentChanges": [{ "text": format!("{}{}", " ".repeat(version), texts[1].1) }]
            }),
        );
        assert_eq!(wheels(&mut client), saved);
    }
    client.stop(handle);
}
