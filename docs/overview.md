# Overview

cyrs is what comes before a query runs: text goes in, and diagnostics,
formatted text, editor features and a logical plan come out.

```text
text ── cyrs-syntax ──► tree ── cyrs-hir ──► program ── cyrs-plan ──► plan
                         │                      │
                      cyrs-fmt              cyrs-sema ──► diagnostics
```

| Layer | Crate | In short |
| --- | --- | --- |
| Tree | [`cyrs-syntax`](../crates/cyrs-syntax) | Every byte of the text in a tree, also if it is wrong. An error costs the clause it is in, not the rest. |
| Program | [`cyrs-hir`](../crates/cyrs-hir) | What the query says, without spelling: names resolved, scopes known, one way to say each thing. |
| Checks | [`cyrs-sema`](../crates/cyrs-sema) | Names, types, grouping, dialect, and with a [schema](../crates/cyrs-schema) also labels, properties and functions. |
| Plan | [`cyrs-plan`](../crates/cyrs-plan) | Operators that a database runs or turns into its own. |
| Format | [`cyrs-fmt`](../crates/cyrs-fmt) | The same query, laid out. |

Around these:

- [`cyrs-db`](../crates/cyrs-db) keeps many files and recomputes only what a
  change affects.
- [`cyrs-lang-services`](../crates/cyrs-lang-services) has completion, hover,
  rename and the like. The language server ([`cyrs-lsp`](../crates/cyrs-lsp)),
  the agent protocol ([`cyrs-agent`](../crates/cyrs-agent)) and the command
  line ([`cyrs-cli`](../crates/cyrs-cli)) only translate to and from it, and
  the C, WebAssembly and Python interfaces wrap the agent protocol.
- [`cyrs-diag`](../crates/cyrs-diag) defines the [codes](./diagnostics.md) and
  prints diagnostics; [`cyrs-project`](../crates/cyrs-project) reads
  manifests.
- [`cyrs-lang`](../crates/cyrs-lang) is all of it as one dependency.

Which crate may depend on which is listed in [`AGENTS.md`](../AGENTS.md).

## Dialects

There is one grammar for GQL and Cypher together. `GqlAligned`, the default,
accepts all of it. `OpenCypherV9` reports whatever openCypher 9 does not have.
The dialect decides what is accepted, never what it means. In particular `--`
is an edge where one can follow, and elsewhere a comment, in both.

## Invariants

- The tree is lossless: printing it gives back the text.
- Nothing panics on any input, and time and memory grow linearly with it.
- A query without errors has a plan. A construct that has no plan is an error,
  never ignored.
- The same input gives the same output, byte for byte.

## Not here

No execution, storage or cost model. Nothing about a particular domain:
extensions implement [`SchemaProvider`](../crates/cyrs-schema) in their own
repository. No Neo4j extensions beyond openCypher 9 and GQL, such as
`LOAD CSV`, `SHOW` or APOC.
