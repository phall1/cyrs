# tree-sitter-cypher

A [tree-sitter](https://tree-sitter.github.io/) grammar for openCypher 9 and
GQL (ISO/IEC 39075:2024), for highlighting and navigation in editors.

The Rust parser in [`cyrs-syntax`](../crates/cyrs-syntax) is authoritative.
This grammar is written by hand beside it, and `cargo xtask
tree-sitter-parity` checks that it accepts the same queries: the parser's
golden files, the openCypher TCK, the GQL scenarios and samples, and generated
sentences for every production of the ISO grammar.

## More tolerant than the parser

An editor grammar has to cope with half-written queries, so a tree without
`ERROR` nodes does not mean that a query is valid. The grammar leaves these to
the parser:

- the order of clauses, and which of them may follow a projection;
- the words of a type (`BIG SIGNED INT`) and the pieces of a catalog path;
- which functions take `DISTINCT`, `CAST`'s `AS` or `TRIM`'s `FROM`;
- `SET n`, `n {x}`, `(n $p)`, `RETURN x ASC` and the escapes in a string.

`--` is an edge in Cypher and a comment in GQL. Where an edge can follow, it is
a comment if text other than a node follows on the same line; elsewhere it is
always a comment.

## Names in the tree

Keywords are anonymous nodes named by their upper-case word, so a query can
say `"MATCH" @keyword`. A soft keyword that is used as a name is an
`identifier`, a key after `.` or in a map is a `property_name`, and a label is
a `label_name`. Everything that introduces a variable has a `name` or an
`alias` field. The queries in [`queries/`](./queries) (highlights, locals and
an empty injections file) show most of them.

## Working on it

```sh
npm install
npx tree-sitter generate
npx tree-sitter test         # also checks queries/
cargo xtask tree-sitter-parity
```

`npx tree-sitter test --update` rewrites the trees in `test/corpus/`; read the
diff. The generated sources in `src/` are not checked in.

Setup for Neovim and Helix is in
[`docs/tree-sitter.md`](../docs/tree-sitter.md).

## License

Apache-2.0 OR MIT, like the workspace.
