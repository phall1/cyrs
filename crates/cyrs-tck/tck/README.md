# Conformance corpora

| Path | From |
| --- | --- |
| `full/` | openCypher TCK, [pinned](./full/VENDORED.md) |
| `opengql-grammar/` | the grammar of ISO/IEC 39075:2024 by OpenGQL, [pinned](./opengql-grammar/VENDORED.md) |
| `opengql-samples/` | the samples of the same project, [pinned](./opengql-samples/VENDORED.md) |
| `gql-iso-39075/` | scenarios for GQL written here, each with the section it is about |
| `v1.toml` | small openCypher queries written here |
| `embedder-m23.toml` | queries that embedders rely on; only add to it |

Do not edit the vendored files. In the `.toml` files each `[[scenario]]` has a
`name`, `tags`, a `query` and an `outcome`, which is `"ok"` or `"error"`.
`cargo xtask tree-sitter-parity` checks the tree-sitter grammar against all of
them too.
