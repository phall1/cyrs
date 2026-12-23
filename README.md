# cyrs

[![crates.io](https://img.shields.io/crates/v/cyrs-lang.svg)](https://crates.io/crates/cyrs-lang)
[![docs.rs](https://img.shields.io/docsrs/cyrs-lang)](https://docs.rs/cyrs-lang)
[![CI](https://github.com/phall1/cyrs/actions/workflows/ci.yml/badge.svg)](https://github.com/phall1/cyrs/actions/workflows/ci.yml)
[![MSRV](https://img.shields.io/badge/MSRV-1.94-blue)](./rust-toolchain.toml)
[![License: Apache-2.0 OR MIT](https://img.shields.io/badge/license-Apache--2.0%20OR%20MIT-blue.svg)](#license)

The front end of a compiler for GQL and Cypher, in Rust: it parses, checks,
formats and plans queries. It does not run them; that is for the database that
embeds it. The page is [`site/`](./site/).

![demo](./demo/demo.gif)

## Use

```sh
cargo install cyrs-cli

cypher check   demo/samples/unknown_var.cyp
cypher fmt     demo/samples/needs_fmt.cyp
cypher explain demo/samples/good.cyp
```

In Rust, with [`cyrs-lang`](./crates/cyrs-lang):

```rust
let found = cyrs::analyze("MATCH (n:Person) RETURN n.name", &Default::default());
assert!(found.diagnostics.is_empty());
println!("{}", found.plan.unwrap());
```

There are also a language server ([demo](./demo)), a protocol for agents
([`cyrs-agent`](./crates/cyrs-agent)), a C interface
([`cyrs-ffi`](./crates/cyrs-ffi)), WebAssembly
([`cyrs-wasm`](./crates/cyrs-wasm)) and a tree-sitter grammar
([`tree-sitter-cypher`](./tree-sitter-cypher)).

## Coverage

- **GQL** (ISO/IEC 39075:2024): all 574 productions of the grammar. Each gets a
  plan or an error that says why not.
- **openCypher 9**: the whole TCK. Valid queries are accepted, invalid ones
  rejected, and plans give the expected results when they are run.

[How this is measured](./docs/coverage.md), and what it does not say.

## Documentation

Start with the [overview](./docs/overview.md), or
[choose a layer](./docs/integration-depth.md) to build on. Everything else is
listed in [`docs/`](./docs).

Before 1.0, minor versions may break the API:
[what is stable](./docs/stability.md).

## License

[Apache-2.0](./LICENSE-APACHE) or [MIT](./LICENSE-MIT), as you prefer.
Contributions are under the same terms unless you say otherwise.
