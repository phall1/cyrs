# Tree-sitter grammar

A parallel [tree-sitter](https://tree-sitter.github.io/) grammar for
openCypher 9 and GQL lives at
[`tree-sitter-cypher/`](../tree-sitter-cypher), shipped for editor
integrations (Neovim, Helix, GitHub highlighter).

The Rust parser in `cyrs-syntax` is **authoritative**. The tree-sitter
grammar is a hand-maintained artefact kept in lock-step via the
`cargo xtask tree-sitter-parity` gate.

## Parity contract

Every query that is known to be valid parses without `(ERROR)` or
`(MISSING)` nodes: the golden files of `cyrs-syntax`, the openCypher TCK,
the GQL scenarios and samples, and generated sentences for every
production of the ISO grammar. Regressions fail CI.

The other direction is deliberately loose. An editor grammar has to cope
with half-written queries, so only most of the golden syntax errors must
be errors here too. Use the Rust parser to find out if a query is valid.

## Neovim (nvim-treesitter)

```lua
local parser_config = require("nvim-treesitter.parsers").get_parser_configs()
parser_config.cypher = {
  install_info = {
    url = "https://github.com/phall1/cyrs",
    location = "tree-sitter-cypher",
    files = { "src/parser.c" },
    branch = "main",
    generate_requires_npm = true,
    requires_generate_from_grammar = true,
  },
  filetype = "cypher",
}
```

Then `:TSInstall cypher`.

## Helix

`~/.config/helix/languages.toml`:

```toml
[[language]]
name = "cypher"
scope = "source.cypher"
file-types = ["cyp", "cypher", "gql"]
roots = []
comment-token = "//"

[[grammar]]
name = "cypher"
source = { git = "https://github.com/phall1/cyrs", subpath = "tree-sitter-cypher" }
```

Then `hx --grammar fetch && hx --grammar build`.

## VS Code / VSCodium

The full language client lives at [`editors/vscode/`](../editors/vscode).
VS Code has no tree-sitter support, so a bundled TextMate grammar backs
the highlighter; the LSP backs everything else. Dev-install
instructions are in the editor's
[README](../editors/vscode/README.md). Marketplace publishing is a
manual maintainer step.

## Developer workflow

[`tree-sitter-cypher/README.md`](../tree-sitter-cypher/README.md)
describes the tree, what the grammar leaves to the parser, and how to
work on it. `cargo xtask tree-sitter-parity` verifies parity.
