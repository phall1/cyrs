# Demo: Neovim

The language server in Neovim, without plugins: diagnostics, formatting, hover,
definitions, references, rename, completion, signature help, fixes, folding
and semantic highlighting.

![Diagnostics, and formatting on save](demo.gif)

```sh
cargo build --release -p cyrs-lsp
nvim -u demo/nvim/init.lua demo/samples/unclosed_paren.cyp
```

`init.lua` finds the binary in `target/`; set `CYPHER_LSP` if it is elsewhere.
It formats on every `:w`.

| Sample | Shows |
| --- | --- |
| `good.cyp` | nothing to report |
| `unclosed_paren.cyp` | a syntax error, and that the rest is still understood |
| `unknown_var.cyp` | a name that does not exist |
| `needs_fmt.cyp` | what formatting does |

The samples are a [project](./cypher-project.toml) with a
[schema](./schema.toml), so labels, relationship types and properties are
checked and completed too. Misspell `Person` to see it.

| Do | Keys in Neovim 0.11 |
| --- | --- |
| Hover | `K` |
| Definition | `<C-]>` |
| References, rename, fixes | `grr`, `grn`, `gra` |
| Complete | `<C-x><C-o>` |
| Signature help | `<C-s>` while inserting |

Two commands show what is behind the scenes, `cypher.explainPlan` and
`cypher.lowerToHir`:

```vim
:lua vim.lsp.buf_request(0, 'workspace/executeCommand', { command = 'cypher.explainPlan', arguments = {{ uri = vim.uri_from_bufnr(0) }} }, function(_, plan) print(plan) end)
```

If nothing happens, `:checkhealth vim.lsp` says whether the server runs, and
`CYPHER_LSP_LOG=debug` makes it say more.

Also here: the language server [in a browser](./web), and the library called
from [Go and Node](./ffi). `vhs demo/demo.tape` records the animation again.
