# Choosing a layer

Depend on the shallowest layer that answers your question. If you want all of
it, take [`cyrs-lang`](../crates/cyrs-lang), whose modules are these crates.

| You are building | Use |
| --- | --- |
| a database | `cyrs-lang`, and run its plans |
| a check of queries in CI | `cyrs-lang`, or the `cypher check` command |
| an editor plugin | the language server `cypher-lsp` |
| an editor, or a host with many changing queries | `cyrs-db` and `cyrs-lang-services` |
| a tool that rewrites text | `cyrs-syntax` |
| something not in Rust | `cyrs-ffi`, `cyrs-wasm`, or the process `cypher-agent` |

The examples below are tested.

## Tree

`cyrs-syntax` alone. For text that must survive, comments included.

```rust
use cyrs_syntax::{SyntaxKind, parse};

let parsed = parse("MATCH (a:Person) /* all */ RETURN a");
assert!(parsed.errors().is_empty());

let tree = parsed.syntax();
let label = tree.descendants().find(|n| n.kind() == SyntaxKind::LABEL_EXPR);
assert_eq!(label.unwrap().text(), ":Person");
```

## Program

`cyrs-hir` adds meaning. Variables are identities, not names.

```rust
use cyrs_hir::{DialectMode, VarKind};

let parsed = cyrs_syntax::parse("MATCH (a)-[r]->(b) RETURN b");
let program = cyrs_hir::lower(&parsed, DialectMode::GqlAligned);
let edges = program.vars.iter().filter(|var| var.kind == VarKind::Edge);
assert_eq!(edges.map(|var| var.name.as_str()).collect::<Vec<_>>(), ["r"]);
```

## Diagnostics

With `cyrs-sema`, or all at once with `cyrs::analyze`. Give it a schema to
check labels, properties and functions too; implement `SchemaProvider` over
your catalog, or read a [`schema.toml`](./specs/0002-schema-file-format.md).
Codes `E4500` to `E4999` are yours for what only your database can know.

```rust
use cyrs::schema::InMemorySchema;
use cyrs::{AnalyzeOptions, DiagCode, analyze};

let schema = InMemorySchema::builder().add_label("Person".into(), vec![]).build()?;
let options = AnalyzeOptions { schema: Some(&schema), ..Default::default() };
let found = analyze("MATCH (p:Persn) RETURN p", &options);
assert_eq!(found.diagnostics[0].code, DiagCode::E3001);
# Ok::<(), cyrs::schema::BuilderError>(())
```

## Plan

`cyrs-plan` is a list of operators that refer to each other. Do not run the
plan of a query with errors.

```rust
use cyrs::plan::{Action, Op};

let found = cyrs::analyze("MATCH (a:Person)-->(b) RETURN b", &Default::default());
let plan = found.plan.unwrap();
let statement = &plan.statements[0];
let Action::Query { root, columns } = &statement.action else { panic!() };
assert_eq!(columns[0].name, "b");
assert!(matches!(statement.op(*root), Op::Project { .. }));
```

The documentation of each operator says what it does. Three things that are
easy to miss: a filter drops rows where the condition is null, an aggregation
without keys gives one row even for no input, and what an optional match does
not find is null. The enums are exhaustive on purpose, so that a new operator
is a compile error in your executor and not a wrong result.

[`crates/cyrs-tck/src/eval`](../crates/cyrs-tck/src/eval) runs plans on a graph
in memory. It is written to be read next to yours, not to be fast.

## Many queries that change

`cyrs-db` holds files and does no work twice; `cyrs-lang-services` answers
what an editor asks.

```rust
use std::path::Path;
use cyrs::{Database, DialectMode};

let mut db = Database::new();
let file = db.open_file(Path::new("a.gql"), "RETURN x".into(), DialectMode::default());
assert_eq!(db.all_diagnostics(file)?.len(), 1);

db.update_file(file, "RETURN 1 AS x".into())?;
assert!(db.all_diagnostics(file)?.is_empty());
# Ok::<(), cyrs::db::UnknownFileId>(())
```

## Another language

`cypher-agent` reads a JSON request per line and answers with one. The C and
WebAssembly interfaces take the same requests as strings. See
[`cyrs-agent`](../crates/cyrs-agent).

```json
{"op": "check", "text": "MATCH (n) RETURN m"}
```
