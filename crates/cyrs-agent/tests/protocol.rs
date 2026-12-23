//! The protocol, as a client in any language sees it.

use std::io::Write as _;
use std::process::{Command, Stdio};

use cyrs_agent::{PROTO_VERSION, Session};
use serde_json::{Value, json};

fn ask(session: &mut Session, request: &Value) -> Value {
    let response: Value = serde_json::from_str(&session.respond(&request.to_string())).unwrap();
    assert_eq!(response["proto_version"], PROTO_VERSION);
    response
}

fn error(session: &mut Session, request: &Value) -> String {
    let response = ask(session, request);
    assert_eq!(response["op"], "error", "{request} gives {response}");
    response["message"].as_str().unwrap().to_owned()
}

fn codes(response: &Value) -> Vec<&str> {
    let found = response["diagnostics"].as_array().unwrap();
    found.iter().map(|d| d["code"].as_str().unwrap()).collect()
}

#[test]
fn operations() {
    let mut session = Session::new();
    let text = "MATCH (n) RETURN n";
    let parsed = ask(&mut session, &json!({"op": "parse", "text": text}));
    assert_eq!(parsed["syntax_errors"], json!([]));
    let tree = parsed["cst_string"].as_str().unwrap();
    assert!(tree.starts_with("SOURCE_FILE@0..18\n"), "{tree}");

    let checked = ask(&mut session, &json!({"op": "check", "text": "RETURN x"}));
    assert_eq!(codes(&checked), ["E1001"]);
    assert_eq!(checked["diagnostics"][0]["primary"]["range"], json!([7, 8]));

    let hover = ask(
        &mut session,
        &json!({"op": "hover", "text": text, "offset": 7}),
    );
    assert_eq!(hover["range"], json!([7, 8]));
    assert_eq!(hover["markdown"], "**variable** `n` (Node)");

    let completed = ask(
        &mut session,
        &json!({"op": "complete", "text": text, "offset": 18}),
    );
    let item = json!({"label": "n", "kind": "variable", "detail": "Node"});
    assert!(completed["items"].as_array().unwrap().contains(&item));

    let formatted = ask(
        &mut session,
        &json!({"op": "format", "text": "match (n) return n"}),
    );
    assert!(
        formatted["formatted"]
            .as_str()
            .unwrap()
            .starts_with("MATCH (n)")
    );
    error(
        &mut session,
        &json!({"op": "format", "text": "match (n return"}),
    );

    let plan = ask(&mut session, &json!({"op": "plan", "text": text}));
    assert_eq!(plan["plan_json"]["version"], 2);
    let explained = ask(&mut session, &json!({"op": "explain", "text": text}));
    assert!(
        explained["markdown"]
            .as_str()
            .unwrap()
            .starts_with("NodeScan n")
    );
    error(&mut session, &json!({"op": "plan", "text": "RETURN x"}));
    error(&mut session, &json!({"op": "explain", "text": "RETURN"}));
}

#[test]
fn lints_and_their_fixes() {
    let mut session = Session::new();
    let text = "MATCH (a:A)-->(b:B)-->(c:C)-->(d:D)-->(e:E)-->(f:F) RETURN *";
    let request = json!({"op": "check", "text": text});
    assert_eq!(codes(&ask(&mut session, &request)), Vec::<&str>::new());
    let checked = ask(
        &mut session,
        &json!({"op": "check", "text": text, "lints": true}),
    );
    assert_eq!(codes(&checked), ["W6015"]);
    let fix = &checked["diagnostics"][0]["fixes"][0]["id"];
    let request = json!({"op": "rewrite", "text": text, "fix_ids": [fix, "nonsense"]});
    let rewritten = ask(&mut session, &request);
    let expected = text.replace('*', "a, b, c, d, e, f");
    assert_eq!(rewritten["resulting_text"], expected);
    let edit = json!({"fix_id": fix, "range": [59, 60], "replacement": "a, b, c, d, e, f"});
    assert_eq!(rewritten["applied_edits"], json!([edit]));
    assert_eq!(rewritten["unknown_fix_ids"], json!(["nonsense"]));
}

#[test]
fn a_schema_lasts_until_it_is_cleared() {
    let mut session = Session::new();
    let check = json!({"op": "check", "text": "MATCH (n:Robot) RETURN n"});
    let schemas = [
        json!({"op": "schema_set", "schema_json": {"labels": ["Person"]}}),
        json!({"op": "schema_set", "schema_toml": "[[label]]\nname = \"Person\"\n"}),
    ];
    for schema in schemas {
        assert_eq!(ask(&mut session, &schema)["ok"], true);
        assert_eq!(codes(&ask(&mut session, &check)), ["E3001"]);
        assert_eq!(
            ask(&mut session, &json!({"op": "schema_clear"}))["ok"],
            true
        );
        assert_eq!(codes(&ask(&mut session, &check)), Vec::<&str>::new());
    }
    let wrong = json!({"op": "schema_set", "schema_json": {"labels": 3}});
    assert!(error(&mut session, &wrong).starts_with("invalid schema_json: "));
    let wrong = json!({"op": "schema_set", "schema_toml": "="});
    assert!(error(&mut session, &wrong).starts_with("invalid schema_toml: "));
    error(&mut session, &json!({"op": "schema_set"}));
}

#[test]
fn dialects_do_not_mix() {
    let mut session = Session::new();
    let text = "MATCH (n) FILTER n.x = 1 RETURN n";
    let gql = json!({"op": "check", "text": text});
    let cypher = json!({"op": "check", "text": text, "dialect": "open_cypher_v9"});
    for _ in 0..2 {
        assert_eq!(codes(&ask(&mut session, &gql)), Vec::<&str>::new());
        assert_ne!(codes(&ask(&mut session, &cypher)), Vec::<&str>::new());
    }
    error(
        &mut session,
        &json!({"op": "check", "text": text, "dialect": "sql"}),
    );
}

#[test]
fn offsets_need_not_be_sensible() {
    let mut session = Session::new();
    for text in ["", "RETURN 'é'", "MATCH (n:"] {
        for offset in (0..12).chain([u32::MAX]) {
            for op in ["hover", "complete"] {
                let response = ask(
                    &mut session,
                    &json!({"op": op, "text": text, "offset": offset}),
                );
                assert_eq!(response["op"], op);
            }
        }
    }
}

#[test]
fn versions() {
    let mut session = Session::new();
    let mut request = json!({"op": "check", "text": "RETURN 1", "proto_version": PROTO_VERSION});
    assert_eq!(ask(&mut session, &request)["op"], "check");
    request["proto_version"] = json!(1);
    assert!(error(&mut session, &request).contains("version 1"));
}

#[test]
fn the_program_answers_line_by_line() {
    let mut agent = Command::new(env!("CARGO_BIN_EXE_cypher-agent"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let requests =
        b"{\"op\":\"check\",\"text\":\"RETURN 1\"}\n\nnonsense\n{\"op\":\"shutdown\"}\n{}\n";
    agent.stdin.take().unwrap().write_all(requests).unwrap();
    let output = agent.wait_with_output().unwrap();
    assert!(output.status.success());
    let output = String::from_utf8(output.stdout).unwrap();
    let ops: Vec<_> = output
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["op"].clone())
        .collect();
    assert_eq!(ops, ["check", "error", "shutdown"]);
}
