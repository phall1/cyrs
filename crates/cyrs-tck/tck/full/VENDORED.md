# Vendored openCypher TCK — Pin Record

The openCypher Technology Compatibility Kit, which `tests/opencypher.rs` runs
(spec 0001 §17.5).

## Upstream source

- Repository: <https://github.com/opencypher/openCypher>
- Path within repo: `tck/`
- Pinned revision: **`677cbafabb8c3c5eed458fd3b1ec0daec8d67d23`**
  (tag `2024.3`, 2026-03-20)

## What was copied

| Vendored path              | Upstream path             |
| -------------------------- | ------------------------- |
| `full/features/clauses/`   | `tck/features/clauses/`   |
| `full/features/expressions/` | `tck/features/expressions/` |
| `full/features/useCases/`  | `tck/features/useCases/`  |
| `full/graphs/`             | `tck/graphs/`             |
| `full/README.adoc`         | `tck/README.adoc`         |
| `full/index.adoc`          | `tck/index.adoc`          |
| `full/LICENSE`             | `LICENSE` (repo root)     |
| `full/NOTICE`              | `NOTICE` (repo root)      |

- 220 Gherkin `.feature` files, 1339 scenarios, ~1.9 MB uncompressed.

## License

The openCypher TCK is distributed under the Apache License 2.0, which is
compatible with cyrs' dual MIT / Apache-2.0 licensing.  The original
`LICENSE` and `NOTICE` files from the upstream repo are preserved
alongside the corpus.

Each vendored `.feature` file still carries the upstream per-file
Apache-2.0 header and the "Attribution Notice under the terms of the
Apache License 2.0" paragraph that names the openCypher Implementers
Group — do not strip these headers.

## Updating the pin

To refresh against a newer upstream release:

1. Clone `opencypher/openCypher` at the target tag / commit.
2. Replace `full/features/`, `full/graphs/`, `full/README.adoc`,
   `full/index.adoc` with the upstream `tck/*` equivalents.
3. Re-copy `LICENSE` and `NOTICE` from the upstream repo root.
4. Update the "Pinned revision" line above.
5. Run `cargo test -p cyrs-tck` and commit everything together.

Do **not** edit vendored feature files in place; file upstream PRs
instead.
