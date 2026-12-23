//! Golden tests: the first line of a case is a comment that names the service
//! to ask, `‸` in the query is the cursor.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;

use cyrs_db::{Database, DialectMode};
use cyrs_lang_services as services;
use cyrs_schema::JsonSchema;
use cyrs_syntax::{TextRange, TextSize};

const CURSOR: char = '‸';

const SCHEMA: &str = r#"{
    "labels": ["Person", "Robot"],
    "rel_types": ["KNOWS"],
    "node_properties": {
        "Person": [{"name": "name", "type": "String", "required": true},
                   {"name": "age", "type": "Int"}],
        "Robot": [{"name": "model", "type": "String"}, {"name": "name", "type": "String"}]
    },
    "rel_properties": {"KNOWS": [{"name": "since", "type": "Date"}]},
    "rel_endpoints": {"KNOWS": [{"source": "Person", "target": "Person"}]},
    "functions": [{"name": "my.fn", "params": ["x"], "variadic": "rest", "return_type": "Int"}],
    "procedures": [{"name": "db.labels", "params": ["prefix"], "yield_columns": ["label"]}]
}"#;

#[test]
fn services() {
    cyrs_testkit::golden("tests/golden", |case| {
        let (command, text) = case.split_once('\n').expect("a command, then a query");
        let offset = text.find(CURSOR).unwrap_or(0);
        let text = text.replace(CURSOR, "");
        let mut db = Database::new();
        if command.contains("schema") {
            let schema: JsonSchema = serde_json::from_str(SCHEMA).unwrap();
            db.set_schema(Some(Arc::new(schema)));
        }
        let file = db.open_file(Path::new("a.cypher"), text.clone(), DialectMode::GqlAligned);
        let offset = TextSize::try_from(offset).unwrap();
        let mut words = command.trim_start_matches("// ").split(' ');
        run(
            &db,
            file,
            &text,
            offset,
            words.next().unwrap(),
            words.next(),
        )
    });
}

fn run(
    db: &Database,
    file: cyrs_db::FileId,
    text: &str,
    offset: TextSize,
    command: &str,
    argument: Option<&str>,
) -> String {
    let everything = TextRange::up_to(cyrs_syntax::TextLen::text_len(text));
    let at = |range: TextRange| format!("{} {:?}", quoted(&text[range]), range);
    let mut out = String::new();
    match command {
        "hover" => {
            let hover = services::hover(db, file, offset);
            let _ = write!(out, "{}\n{}", at(hover.range), hover.markdown);
        }
        "definition" => {
            let found = services::definition(db, None, file, offset);
            out.extend(found.map(|location| at(location.range)));
        }
        "references" => {
            for location in services::references(db, None, file, offset, true) {
                let _ = writeln!(out, "{}", at(location.range));
            }
        }
        "rename" => match services::rename(db, file, offset, argument.unwrap()) {
            Ok(edits) => {
                out.push_str(text);
                for (range, name) in edits.iter().rev() {
                    out.replace_range(std::ops::Range::<usize>::from(*range), name);
                }
            }
            Err(error) => out = format!("error: {error}"),
        },
        "complete" => {
            // Functions and keywords are always the same; count them.
            let mut fixed = [0, 0];
            for item in services::complete(db, file, offset) {
                match item.kind {
                    services::CompletionItemKind::Function => fixed[0] += 1,
                    services::CompletionItemKind::Keyword => fixed[1] += 1,
                    kind => {
                        let detail = item.detail.unwrap_or_default();
                        let _ = writeln!(out, "{} {} {detail}", kind.as_str(), item.label);
                    }
                }
            }
            if fixed != [0, 0] {
                assert!(fixed[0] > 100 && fixed[1] > 60, "{fixed:?}");
                out.push_str("functions, keywords");
            }
        }
        "signature" => {
            if let Some(help) = services::signature_help(db, file, offset) {
                let _ = write!(out, "{}, argument {}", help.signature, help.active);
            }
        }
        "highlight" => {
            for (range, kind) in services::highlight(db, file, everything) {
                let _ = writeln!(out, "{kind:?} {}", quoted(&text[range]));
            }
        }
        "hints" => {
            for (at, hint) in services::type_hints(db, file, everything) {
                let _ = writeln!(out, "{at:?} {hint}");
            }
        }
        "folds" => {
            for (range, is_comment) in services::folding_ranges(db, file) {
                if text[range].contains('\n') {
                    let _ = writeln!(out, "{range:?} {is_comment}");
                }
            }
        }
        "symbols" => {
            for symbol in services::symbols(db, None) {
                let uses = symbol.references.len();
                let _ = writeln!(out, "{:?} {} {uses}", symbol.kind, symbol.name);
            }
        }
        "lints" => {
            for lint in services::diagnostics(db, file, None, true).unwrap() {
                let _ = writeln!(out, "{}", lint.code);
            }
        }
        "fix" => {
            let suggested = services::diagnostics(db, file, None, true).unwrap();
            let suggested = suggested.iter().flat_map(|d| &d.fixes);
            let mut ids: Vec<_> = suggested.map(|fix| fix.id.to_string()).collect();
            ids.push("no.such.fix".to_owned());
            let done = services::rewrite(db, file, &ids);
            assert_eq!(done.unknown_fix_ids, ["no.such.fix"]);
            out = done.resulting_text;
        }
        other => panic!("no service called {other}"),
    }
    out
}

fn quoted(text: &str) -> String {
    format!("`{}`", text.replace('\n', "⏎"))
}
