# Development

[`AGENTS.md`](../AGENTS.md) has the rules: which crate may use which, what is
stable, and what needs permission.

```sh
bash scripts/install-hooks.sh   # run the gate before every commit
cargo xtask gate                # format, clippy, tests, docs, licences, invariants
cargo xtask --help              # the rest
```

## Tests

What a crate prints is compared with golden files, `tests/golden/*.txt`. Each
has many cases, an input and its output:

```text
MATCH (n) RETURN m
----
[E1001] `m`: unresolved variable `m`
====
```

To add a case, write the input and `----`, run `cargo xtask bless`, and read
the diff. `cargo xtask bless -p cyrs-sema` does one crate.

| Change to | Has to keep passing |
| --- | --- |
| the grammar | `cargo test -p cyrs-tck`, `cargo xtask tree-sitter-parity` |
| the meaning of a query | results in `crates/cyrs-tck/tests/golden/gql.txt` |
| plans | those, and the evaluator in `crates/cyrs-tck/src/eval` |
| diagnostic codes | `BLESS=1 cargo test -p cyrs-diag --test docs` |
| the C interface | `cargo xtask cbindgen` writes the header |

## Fuzzing

Two targets, `text` for arbitrary bytes and `sentences` for sentences of the
ISO grammar, run every layer: see [`fuzz/`](../fuzz).

```sh
cargo xtask fuzz sentences      # five minutes; needs nightly and cargo-fuzz
```

A crash becomes a golden test, and its input a seed.

## Performance

```sh
cd benches
cargo bench --bench frontend    # time per layer
cargo bench --bench scaling     # fails if any layer is not linear
cargo bench --bench soak        # fails if a long session grows
```

## CI

| When | Workflow | What |
| --- | --- | --- |
| push, pull request | `ci.yml` | lints and docs; tests on three systems and three toolchains; coverage floors; features one by one; tree-sitter parity; benchmarks against the base; the fuzz corpus; SemVer |
| every night | `nightly.yml` | 40 minutes of fuzzing per target, Miri, benchmarks against last week, WebAssembly |
| Sundays | `weekly.yml` | mutation testing, four hours of soaking |

GitHub stops scheduled workflows when a repository is quiet for 60 days.
`gh workflow list --all` shows it and `gh workflow enable` undoes it.
