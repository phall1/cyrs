# cyrs-plan

The logical plan of a query: a graph of operators on rows, for an executor to
run. Every operator says exactly what it means, and a query is either planned
in full or refused.

```rust
let program = cyrs_hir::lower(&cyrs_syntax::parse("MATCH (n:Person) RETURN n.name AS name"));
let plan = cyrs_plan::plan(&program).unwrap();
assert_eq!(plan.to_string(), "NodeScan n :Person\nProject n.name AS name\nReturn name\n");
```

Part of [cyrs](https://github.com/phall1/cyrs), a front end for Cypher and GQL.

Licensed under Apache-2.0 or MIT, as you prefer.
