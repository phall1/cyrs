//! The server as a client sees it. What it says about queries is tested in
//! `cyrs-lang-services`; here it is files, positions and the protocol.

use std::fmt::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};

use cyrs_lang_services::file_uri;
use cyrs_lsp::{Server, serve, server_capabilities};
use lsp_server::{Connection, Message, Notification, Request, Response};
use serde_json::{Value, json};

struct Client {
    server: Server,
    /// Diagnostics received and not yet looked at: URI and codes.
    published: Vec<(String, Vec<String>)>,
}

impl Client {
    fn new(options: &Value) -> Self {
        let params = json!({"capabilities": {}, "initializationOptions": options});
        Client {
            server: Server::new(serde_json::from_value(params).unwrap()),
            published: Vec::new(),
        }
    }

    fn receive(&mut self, messages: Vec<Message>) -> Option<Response> {
        let mut response = None;
        for message in messages {
            match message {
                Message::Response(r) => response = Some(r),
                Message::Notification(n) => {
                    assert_eq!(n.method, "textDocument/publishDiagnostics");
                    let found = n.params["diagnostics"].as_array().unwrap();
                    let codes = found.iter().map(|d| d["code"].as_str().unwrap().to_owned());
                    let uri = n.params["uri"].as_str().unwrap().to_owned();
                    self.published.push((uri, codes.collect()));
                }
                Message::Request(_) => panic!("the server asks nothing"),
            }
        }
        response
    }

    fn notify(&mut self, method: &str, params: Value) {
        let messages = self
            .server
            .handle(Notification::new(method.into(), params).into());
        assert!(self.receive(messages).is_none());
    }

    fn try_ask(&mut self, method: &str, params: Value) -> Result<Value, i32> {
        let request = Request::new(7.into(), method.into(), params);
        let messages = self.server.handle(request.into());
        let response = self
            .receive(messages)
            .expect("every request gets a response");
        assert_eq!(response.id, 7.into());
        match response.error {
            Some(error) => Err(error.code),
            None => Ok(response.result.unwrap_or_default()),
        }
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.try_ask(method, params).unwrap()
    }

    /// A request about the first `needle` in `text`.
    fn ask_at(&mut self, method: &str, uri: &str, text: &str, needle: &str) -> Value {
        let mut params = at(uri, text, needle);
        params["context"] = json!({"includeDeclaration": true});
        self.ask(method, params)
    }

    fn open(&mut self, uri: &str, text: &str) {
        let document = json!({"uri": uri, "languageId": "cypher", "version": 1, "text": text});
        self.notify("textDocument/didOpen", json!({"textDocument": document}));
    }

    fn change(&mut self, uri: &str, text: &str) {
        let document = json!({"uri": uri, "version": 2});
        let params = json!({"textDocument": document, "contentChanges": [{"text": text}]});
        self.notify("textDocument/didChange", params);
    }

    /// Reports file system events and lets the server act on them.
    fn watched(&mut self, events: &[(&str, u8)]) {
        let events: Vec<_> = events
            .iter()
            .map(|(uri, ty)| json!({"uri": uri, "type": ty}))
            .collect();
        self.notify(
            "workspace/didChangeWatchedFiles",
            json!({"changes": events}),
        );
        assert!(self.server.wait().is_some(), "waits for more events first");
        let messages = self.server.timed_out();
        self.receive(messages);
        assert_eq!(self.server.wait(), None);
    }

    fn published(&mut self) -> Vec<(String, Vec<String>)> {
        std::mem::take(&mut self.published)
    }
}

fn at(uri: &str, text: &str, needle: &str) -> Value {
    let before = &text[..text.find(needle).unwrap()];
    let line = before.matches('\n').count();
    let character = before.rsplit('\n').next().unwrap().encode_utf16().count();
    json!({
        "textDocument": {"uri": uri},
        "position": {"line": line, "character": character},
    })
}

fn labels(items: &Value) -> Vec<&str> {
    items
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["label"].as_str().unwrap())
        .collect()
}

const A: &str = "file:///a.cypher";

#[test]
fn checks_a_file_as_it_changes() {
    let mut client = Client::new(&json!(null));
    let uri = |codes: &[&str]| {
        vec![(
            A.to_owned(),
            codes.iter().map(ToString::to_string).collect(),
        )]
    };
    client.open(A, "MATCH (n) RETURN m");
    assert_eq!(client.published(), uri(&["E1001"]));
    client.change(A, "MATCH (n), (m) RETURN n");
    assert_eq!(client.published(), uri(&[]), "lints are off");
    client.notify("textDocument/didSave", json!({"textDocument": {"uri": A}}));
    assert_eq!(client.published(), []);
    let saved = json!({"textDocument": {"uri": A}, "text": "MATCH (n RETURN n"});
    client.notify("textDocument/didSave", saved);
    assert_eq!(client.published()[0].1.len(), 1);
    client.notify("textDocument/didClose", json!({"textDocument": {"uri": A}}));
    assert_eq!(client.published(), uri(&[]));
    client.notify("textDocument/didClose", json!({"textDocument": {"uri": A}}));
    assert_eq!(client.published(), [], "it is not open");
    let hover = client.ask_at("textDocument/hover", A, "MATCH", "MATCH");
    assert_eq!(hover, json!(null));
}

#[test]
fn every_request_gets_a_response() {
    let mut client = Client::new(&json!({"dialect": 3}));
    assert_eq!(
        client.try_ask("textDocument/nonsense", json!({})),
        Err(-32601)
    );
    assert_eq!(
        client.try_ask("textDocument/hover", json!({"x": 1})),
        Err(-32602)
    );
    client.notify("textDocument/didOpen", json!({"x": 1}));
    client.notify("$/setTrace", json!({"value": "off"}));
    assert_eq!(client.try_ask("shutdown", json!(null)), Ok(json!(null)));
    assert!(client.server.is_shut_down());
    assert_eq!(client.try_ask("textDocument/hover", json!({})), Err(-32600));
}

#[test]
fn positions_are_utf16() {
    let mut client = Client::new(&json!(null));
    let text = "// é\nMATCH (n {x: '\u{1F600}é→'}) RETURN n, 'é' AS `ö`";
    client.open(A, text);
    let hover = client.ask_at("textDocument/hover", A, text, "n, ");
    assert_eq!(hover["contents"]["value"], "**variable** `n` (Node)");
    let start = json!({"line": 1, "character": 29});
    assert_eq!(
        hover["range"],
        json!({"start": start, "end": {"line": 1, "character": 30}})
    );
    let definition = client.ask_at("textDocument/definition", A, text, "n, ");
    assert_eq!(definition["uri"], A);
    assert_eq!(
        definition["range"]["start"],
        json!({"line": 1, "character": 7})
    );
    let mut past = at(A, text, "MATCH");
    past["position"]["line"] = json!(99);
    let hover = client.ask("textDocument/hover", past);
    assert_eq!(
        hover["range"]["end"],
        json!({"line": 1, "character": 42}),
        "the last word"
    );
}

#[test]
fn completion_and_signatures() {
    let mut client = Client::new(&json!(null));
    let text = "MATCH (n) RETURN substring('a', ";
    client.open(A, text);
    let end = json!({"line": 0, "character": text.len()});
    let here = json!({"textDocument": {"uri": A}, "position": end});
    let items = client.ask("textDocument/completion", here.clone());
    for expected in ["n", "abs", "MATCH"] {
        assert!(labels(&items).contains(&expected), "{expected}");
    }
    let help = client.ask("textDocument/signatureHelp", here);
    assert_eq!(help["activeParameter"], 1);
    let signature = "substring(original: String, start: Int, length?: Int)";
    assert_eq!(help["signatures"][0]["label"], signature);
}

#[test]
fn rename_edits_the_file() {
    let mut client = Client::new(&json!(null));
    let text = "MATCH (n) RETURN n";
    client.open(A, text);
    let prepared = client.ask_at("textDocument/prepareRename", A, text, "n)");
    assert_eq!(prepared["placeholder"], "n");
    let prepared = client.ask_at("textDocument/prepareRename", A, text, "RETURN");
    assert_eq!(prepared, json!(null));
    let mut params = at(A, text, "n)");
    params["newName"] = json!("person");
    let edit = client.ask("textDocument/rename", params.clone());
    let edits = edit["changes"][A].as_array().unwrap();
    let starts: Vec<_> = edits
        .iter()
        .map(|e| e["range"]["start"]["character"].as_u64())
        .collect();
    assert_eq!(starts, [Some(7), Some(17)]);
    assert_eq!(edits[0]["newText"], "person");
    params["newName"] = json!("not a name");
    assert_eq!(client.try_ask("textDocument/rename", params), Err(-32602));
}

#[test]
fn formatting_replaces_the_whole_text() {
    let mut client = Client::new(&json!(null));
    client.open(A, "match (n)\nreturn n // é\n\n\n");
    let options = json!({"tabSize": 2, "insertSpaces": true});
    let whole = json!({"textDocument": {"uri": A}, "options": options});
    let edits = client.ask("textDocument/formatting", whole.clone());
    let everything =
        json!({"start": {"line": 0, "character": 0}, "end": {"line": 4, "character": 0}});
    assert_eq!(edits[0]["range"], everything);
    let formatted = edits[0]["newText"].as_str().unwrap().to_owned();
    assert!(formatted.starts_with("MATCH (n)"), "{formatted}");
    let mut range = whole.clone();
    range["range"] =
        json!({"start": {"line": 1, "character": 0}, "end": {"line": 2, "character": 0}});
    assert_eq!(
        client.ask("textDocument/rangeFormatting", range.clone()),
        json!([])
    );
    range["range"] = everything;
    assert_eq!(client.ask("textDocument/rangeFormatting", range), edits);
    client.change(A, &formatted);
    assert_eq!(client.ask("textDocument/formatting", whole), json!([]));
}

#[test]
fn views_of_a_file() {
    let mut client = Client::new(&json!({"lints": true}));
    let text = "MATCH (a:A)-->(b), (c:C)-->(d), (e)\nWITH *, 1 + 1 AS two\nRETURN *\n/* x\ny */";
    client.open(A, text);
    let codes = client.published()[0].1.clone();
    assert!(codes.contains(&"W6015".to_owned()), "{codes:?}");
    let everything =
        json!({"start": {"line": 0, "character": 0}, "end": {"line": 9, "character": 0}});
    let document =
        json!({"textDocument": {"uri": A}, "range": everything, "context": {"diagnostics": []}});
    let actions = client.ask("textDocument/codeAction", document.clone());
    let edit = &actions[0]["edit"]["changes"][A][0];
    assert_eq!(edit["newText"], "a, b, c, d, e, two");
    let folds = client.ask("textDocument/foldingRange", document.clone());
    let comment = json!({"startLine": 3, "endLine": 4, "kind": "comment"});
    assert!(folds.as_array().unwrap().contains(&comment), "{folds}");
    let hints = client.ask("textDocument/inlayHint", document.clone());
    assert_eq!(hints[0]["label"], ": Int");
    assert_eq!(hints[0]["position"], json!({"line": 1, "character": 20}));
    let all = client.ask("textDocument/semanticTokens/full", document.clone());
    let some = client.ask("textDocument/semanticTokens/range", document);
    assert_eq!(all, some);
    assert_eq!(
        all["data"].as_array().unwrap()[..5],
        [json!(0), json!(0), json!(5), json!(0), json!(0)]
    );
}

#[test]
fn commands() {
    let mut client = Client::new(&json!(null));
    client.open(A, "MATCH (n) RETURN n");
    let mut run = |command: &str, uri: &str| {
        let params = json!({"command": command, "arguments": [{"uri": uri}]});
        client.try_ask("workspace/executeCommand", params)
    };
    assert!(
        run("cypher.explainPlan", A)
            .unwrap()
            .as_str()
            .unwrap()
            .contains("NodeScan n")
    );
    assert!(run("cypher.lowerToHir", A).unwrap().is_string());
    assert_eq!(run("cypher.explainPlan", "file:///b"), Err(-32602));
    assert_eq!(run("cypher.nonsense", A), Err(-32601));
}

#[test]
fn schemas_from_the_client() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("schema.json");
    let label = json!({"labels": ["Person"], "node_properties": {"Person": [{"name": "age"}]}});
    std::fs::write(&path, label.to_string()).unwrap();
    let mut options = vec![json!({"schemaSource": "file", "schemaPath": path})];
    if cfg!(unix) {
        let command = format!("cat {}", path.display());
        options.push(json!({"schemaSource": "command", "schemaCommand": command}));
    }
    for options in options {
        let mut client = Client::new(&options);
        let text = "MATCH (n:Person) RETURN n.";
        client.open(A, text);
        let end =
            json!({"textDocument": {"uri": A}, "position": {"line": 0, "character": text.len()}});
        assert_eq!(labels(&client.ask("textDocument/completion", end)), ["age"]);
    }
    std::fs::write(&path, "not json").unwrap();
    for source in ["file", "command", "none"] {
        let mut client = Client::new(&json!({"schemaSource": source, "schemaPath": path}));
        client.open(A, "MATCH (n:Robot) RETURN n");
        assert_eq!(
            client.published()[0].1.len(),
            0,
            "{source}: no schema, no complaints"
        );
    }
}

/// A project of three files with a schema. One of them is openCypher.
struct Project {
    dir: tempfile::TempDir,
}

const MANIFEST: &str = "[project]\nname = \"p\"\n[project.schema]\npath = \"schema.toml\"\n\
     [project.members]\ninclude = [\"*.cyp\"]\n\
     [project.dialect]\ndefault = \"GqlAligned\"\n\
     [project.dialect.per_file]\n\"old*.cyp\" = \"OpenCypherV9\"\n";
const SCHEMA: &str = "[meta]\ncyrs_schema_version = \"0.1.0\"\n\n[[label]]\nname = \"Person\"\n";
const PERSON: &str = "MATCH (p:Person) RETURN p";

impl Project {
    fn new() -> Self {
        let project = Project {
            dir: tempfile::Builder::new()
                .prefix("a project")
                .tempdir()
                .unwrap(),
        };
        project.write("cypher-project.toml", MANIFEST);
        project.write("schema.toml", SCHEMA);
        project.write("a.cyp", PERSON);
        project.write("b.cyp", "MATCH (a:Person)-->(b:Person) RETURN a, b");
        project.write("old.cyp", "MATCH (n:Person) RETURN n");
        project
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.path(name), text).unwrap();
    }

    fn path(&self, name: &str) -> std::path::PathBuf {
        self.dir.path().join(name)
    }

    fn uri(&self, name: &str) -> String {
        file_uri(&self.path(name))
    }
}

fn files(locations: &Value) -> Vec<String> {
    let name = |location: &Value| {
        let uri = location["uri"].as_str().unwrap();
        Path::new(uri)
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned()
    };
    locations.as_array().unwrap().iter().map(name).collect()
}

#[test]
fn projects() {
    let project = Project::new();
    let (a, old) = (project.uri("a.cyp"), project.uri("old.cyp"));
    let mut client = Client::new(&json!(null));
    client.open(&a, PERSON);
    let uses = client.ask_at("textDocument/references", &a, PERSON, "Person");
    assert_eq!(
        files(&uses),
        ["schema.toml", "a.cyp", "b.cyp", "b.cyp", "old.cyp"]
    );
    let definition = client.ask_at("textDocument/definition", &a, PERSON, "Person");
    assert_eq!(definition["uri"], project.uri("schema.toml"));
    let range = json!({"start": {"line": 4, "character": 8}, "end": {"line": 4, "character": 14}});
    assert_eq!(definition["range"], range);
    let symbols = client.ask("workspace/symbol", json!({"query": "PERS"}));
    assert_eq!(symbols[0]["location"], definition);

    client.published();
    client.open(&old, "MATCH (n:Persn) INSERT (:Person)");
    let codes = &client.published()[0].1;
    assert!(
        codes.iter().any(|c| c.starts_with("E4")),
        "the dialect of the file: {codes:?}"
    );
    assert!(
        codes.iter().any(|c| c.starts_with("E3")),
        "the schema of the project: {codes:?}"
    );

    client.notify("textDocument/didClose", json!({"textDocument": {"uri": a}}));
    client.change(&old, PERSON);
    let uses = client.ask_at("textDocument/references", &old, PERSON, "Person");
    assert_eq!(
        files(&uses).len(),
        5,
        "a closed file is still in the project"
    );
}

#[test]
fn files_that_change_on_disk() {
    let project = Project::new();
    let (a, b) = (project.uri("a.cyp"), project.uri("b.cyp"));
    let mut client = Client::new(&json!(null));
    client.open(&a, PERSON);
    client.published();

    project.write("a.cyp", "RETURN x");
    project.write("b.cyp", "RETURN x");
    project.write("new.cyp", "RETURN 1");
    client.watched(&[(&a, 2), (&b, 2), (&b, 2), (&project.uri("new.cyp"), 1)]);
    let expected = [
        (b.clone(), vec!["E1001".to_owned()]),
        (project.uri("new.cyp"), vec![]),
    ];
    assert_eq!(
        client.published(),
        expected,
        "what the editor has open is the editor's"
    );
    let hover = client.ask_at("textDocument/hover", &a, PERSON, "Person");
    assert!(hover.is_object());

    client.watched(&[(&b, 3)]);
    assert_eq!(client.published(), [(b, vec![])]);
    let uses = client.ask_at("textDocument/references", &a, PERSON, "Person");
    assert_eq!(files(&uses), ["schema.toml", "a.cyp", "old.cyp"]);

    project.write("schema.toml", &SCHEMA.replace("Person", "Robot"));
    client.watched(&[(&project.uri("schema.toml"), 2)]);
    assert_eq!(client.published(), [(a.clone(), vec!["E3001".to_owned()])]);

    let folder = json!({"uri": file_uri(project.dir.path()), "name": "p"});
    let event = json!({"event": {"added": [], "removed": [folder]}});
    client.notify("workspace/didChangeWorkspaceFolders", event);
    let uses = client.ask_at("textDocument/references", &a, PERSON, "Person");
    assert_eq!(files(&uses), ["a.cyp"]);
}

#[test]
fn over_a_connection() {
    let (server, client) = Connection::memory();
    let serving = std::thread::spawn(move || serve(&server));
    let send = |message: Message| client.sender.send(message).unwrap();
    let receive = || {
        client
            .receiver
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
    };
    let options = json!({"watchedFilesDebounceMs": 1});
    let params = json!({"capabilities": {}, "initializationOptions": options});
    send(Request::new(1.into(), "initialize".into(), params).into());
    let Message::Response(initialized) = receive() else {
        panic!("expected a response");
    };
    let expected = json!({"capabilities": serde_json::to_value(server_capabilities()).unwrap()});
    assert_eq!(initialized.result, Some(expected));
    send(Notification::new("initialized".into(), json!({})).into());
    let gone = json!({"changes": [{"uri": A, "type": 3}]});
    send(Notification::new("workspace/didChangeWatchedFiles".into(), gone).into());
    assert!(
        matches!(receive(), Message::Notification(_)),
        "after the wait"
    );
    send(Request::new(2.into(), "shutdown".into(), json!(null)).into());
    assert!(matches!(receive(), Message::Response(_)));
    send(Notification::new("exit".into(), json!(null)).into());
    serving.join().unwrap().unwrap();
}

/// An edit to a 200-line file is checked in time to type the next letter, and
/// a file twice as long takes about twice as long. Load on the machine only
/// adds time, so the fast tail is what the code costs.
#[test]
fn an_edit_is_checked_quickly() {
    let fast = |lines: usize| {
        let mut text = String::new();
        for i in 0..lines {
            let _ = writeln!(
                text,
                "MATCH (p{i}:Person {{name: 'p{i}'}})-[:KNOWS]->(f{i}) RETURN p{i}.name AS n{i}, f{i}.name AS m{i};"
            );
        }
        let mut client = Client::new(&json!(null));
        client.open(A, &text);
        let mut times: Vec<_> = (0..60)
            .map(|_| {
                text.push(' ');
                let start = Instant::now();
                client.change(A, &text);
                start.elapsed()
            })
            .collect();
        times.sort_unstable();
        times[times.len() / 10]
    };
    let (short, long) = (fast(200), fast(400));
    assert!(short < Duration::from_millis(40), "{short:?}");
    assert!(
        long < short * 3,
        "{short:?}, then {long:?} for twice the lines"
    );
}
