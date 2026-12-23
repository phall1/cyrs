# cyrs-lang

All of [cyrs](https://github.com/phall1/cyrs), the front end for Cypher and
GQL, in one crate named `cyrs`: parser, semantic analysis, formatter, editor
services and logical plans.

```toml
[dependencies]
cyrs-lang = "0.2"
```

```rust
use cyrs::{AnalyzeOptions, analyze};

let query = "MATCH (p:Person) WHERE p.age > 30 RETURN p.name AS name";
let found = analyze(query, &AnalyzeOptions::default());

assert!(found.diagnostics.is_empty());
assert_eq!(
    found.plan.expect("a query without errors has a plan").to_string(),
    "NodeScan p :Person\nFilter p.age > 30\nProject p.name AS name\nReturn name\n",
);

let found = analyze("MATCH (p:Person) RETURN q", &AnalyzeOptions::default());
assert_eq!(found.diagnostics[0].message, "unresolved variable `q`");
```

A `Database` holds many queries and does no work twice; use it for text that
changes. `services` completes, explains and renames on top of it.

Its modules are the member crates. If you need only one of them, such as the
parser (`cyrs-syntax`) or the formatter (`cyrs-fmt`), depend on that instead:
[which layer to use](https://github.com/phall1/cyrs/blob/main/docs/integration-depth.md).

Licensed under Apache-2.0 or MIT, as you prefer.
