# Changelog

For all crates, which are released together. The format is that of
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[SemVer](https://semver.org/).

## [Unreleased]

All of GQL, on new foundations. Nearly every Rust API changed, so this has to
be 0.2.0. Why, and what of the specs no longer holds, is in
[spec 0006](./docs/specs/0006-one-pipeline.md).

### Upgrading from 0.1

- **To analyse a query**, call `cyrs::analyze(text, &options)`. It returns
  diagnostics, program, types and plan.
- **`cyrs-ast` is gone.** Use `cyrs-hir` for what a query says, or the tree of
  `cyrs-syntax` for how it is written.
- **HIR:** `cyrs_hir::lower(&parse, dialect)` returns a `Program`, for any number of
  statements. It holds all variables, scopes and references.
- **Plans** are one list of operators per statement in place of the read and
  write trees: `cyrs_plan::plan(&program)`. As JSON they have `version` 2.
- **Schemas:** the methods of `SchemaProvider` that nothing used are gone
  (`StandardLibrary`, `schema_digest`, `inverse_of`, function categories).
  Remove `inverse_of` from `schema.toml`.
- **Agent, C, WebAssembly:** protocol version 2. The C and WebAssembly
  interfaces are one call that takes a request and returns a response, both
  JSON.
- **Diagnostics:** 35 codes are retired. `E2010` and `E2012` are warnings now.
  See the [list](./docs/diagnostics.md).
- **Features** of `cyrs-lang` that select layers are gone. Depend on the layer.
- **Command line:** `--dialect` wins over the manifest.

### Added

- All 574 productions of the grammar of ISO/IEC 39075:2024, with a plan or an
  error for each: sessions, transactions, catalog and graph types, `SELECT`,
  `FOR`, `LET`, set operators, subqueries, quantified and simplified paths,
  path modes, label expressions, all types and literals.
- `cypher plan` and `cypher explain`, which were placeholders.
- Lint levels in `cypher-project.toml` have an effect.
- A tree-sitter grammar for the same language.
- Tests that run plans and compare the results with the openCypher TCK.
- `Parse::root`, a tree to read from the top without an allocation per node.

### Fixed

- Every statement of a file is checked, not only the first, and errors in names
  and types are reported where they are, not at the start of the file.
- Constructs that were parsed and then dropped are planned or reported.
- `a OR b XOR c` is `(a OR b) XOR c` in GQL. It stays `a OR (b XOR c)` in
  openCypher.
- `IN`, `IS NULL`, `STARTS WITH` and the like bind tighter than `=`, and `^` is
  left-associative.
- The formatter changed the meaning of some queries, and ignored its options.
- `E3011` rejected `(:Person)-[:KNOWS]->(:Person)`.
- `cypher schema diff` and `lint` take a relationship type without
  `start_labels` or `end_labels` to connect any label, as the format says.
- `1.5M` stays an exact number.
- `cypher project load` with a relative path found no files.
- A panic ends the request and not the process that hosts the library.
- Hostile input can neither overflow the stack nor take more than linear time.

## [0.1.0] — 2026-05-10

First public release. Nineteen crates published to crates.io
together. The workspace covers the full Cypher / GQL frontend stack:
lexer, recovering parser, lossless CST, typed AST, HIR with scope
graph, schema-aware semantic analysis, diagnostics, formatter, plan
IR, incremental analysis database (Salsa), language server, agent
JSON API, and CLI.

### Coverage at release

- openCypher v9: 93.2 % TCK acceptance on the openCypher v1 corpus.
- GQL ISO/IEC 39075:2024: 11.1 % on a 7-feature seed corpus
  (parser bootstrap; cy-0hj).
- Three downstream surfaces present: WASM (cyrs-wasm), C FFI
  (cyrs-ffi), Python/PyO3 (cyrs-py). All three are scaffolds at
  parity with cyrs-lang-services; non-trivial production use
  warrants further hardening.

### Added

- `cy-bh5` (§11.6, §17.10): long-horizon `bench_incremental` with
  ±10 % steady-state RSS gate in both agent-single-FileId and LSP
  FileId-churn modes.
- `cy-gc4` (§15.2): `deferred` + `deferred_reason` fields on the
  agent `complete` / `hover` / `rewrite` responses so callers can
  distinguish "no matches" from "engine deferred to v2".
- `cy-urk` (§18): per-crate `CHANGELOG.md` skeletons and this
  workspace-level changelog.
- `cy-zgz` (§18): CHANGELOG for `cyrs-lang-services` (previously
  missing), shields.io badges on every publishable crate README,
  `.github/workflows/release.yml` (release-plz, dispatch-only),
  `.github/workflows/sign-release.yml` (cosign keyless + CycloneDX
  SBOM + SLSA attestation), and `docs/release-playbook.md`.
- `cy-0hj` (§17.5, spec 0001 §C2.6): GQL ISO 39075 conformance
  bootstrap — TCK harness, 7-feature seed corpus, 11.1 % accept.
- `cy-9w5` (PR #41): VS Code extension scaffold under `editors/
  vscode/` (not yet on the marketplace; separate release track).
- `cy-bod` (PR #28): in-process LSP demo-round-trip latency budget,
  75 ms p95.
- `cy-2i9` (PR #25): `proto_version` field on every agent op so
  callers can negotiate forward.
- `cy-e3h` (PR #26): downstream canary crate (`tests/canary`) that
  guards `non_exhaustive` semver promises across publish.
- `cy-li6` (PR #23): publish precomputed `Parse` from
  `incremental_reparse` to Salsa, eliminating a re-parse per query.
- `cy-emb1` / `cy-emb2` / `cy-emb3` / `cy-emb4` / `cy-emb6` /
  `cy-emb7` / `cy-emb9`: embedder API ergonomics — single-call
  `parse_to_hir` / `lower_parse`, HIR `Visitor` + `walk_*`,
  typed `DiagCode`, `SchemaProvider` example, curated TCK subset,
  write-side coverage matrix, integration-depth doc.
- `cy-4mg` (PR #10): `CALL <proc> YIELD` parser end-to-end.
- `cy-li5` (PR #7): `incremental_reparse` smart-path sub-tree
  splice.
- `cy-b5b` (PR #8): `shortestPath` / `allShortestPaths` (4 of 5
  layers + tests).
- `cy-01q` (PR #11): map projection (parser + AST layers).
- `cy-h9n` (PR #42): unified crate naming on `cyrs-*` (directory +
  package + lib triple). Three binaries kept their `cypher-*`
  names (`cypher`, `cypher-lsp`, `cypher-agent`) for user-config
  stability.
- `cy-3ij` (PR #39): honest README framing on openCypher / GQL
  coverage.
- `cy-ewo` (PR #40): `TextRangeExt::as_byte_range` deduplication.
- `cy-y1k`: 0.1.0 release prep — workspace version bump, dep-order
  publish playbook, dry-run validation across all 19 publishable
  crates.

### Changed

- `cyrs-db` (§11.6, bead cy-bh5): `Database::remove_file` now pools
  freed Salsa input handles and recycles them in `open_file`.
  Required because Salsa 0.26 cannot delete input structs; without
  pooling, LSP file churn grew RSS unboundedly.
- `scripts/check-noncoupling.sh`: added an `external_allow` regex
  that exempts third-party PascalCase identifiers (e.g.
  `rowan::WalkEvent`) from the §2.C2 compound check.

### Fixed

- `cy-eu2` (PR #37): formatter idempotency around the
  `// cypher-fmt: off` directive.
- `cy-863` (PR #38): plan precheck recurses into `PatternPredicate`'s
  embedded pattern, fixing a fuzz_plan unresolved-variable panic.
- LSP (PR #30): produce RFC 8089 file URIs so Windows tests stop
  crashing the server.
- CI (PR #29, PR #31): unblock fuzz-smoke, cargo-semver-checks, and
  rescue miri by gating `cyrs-diag` rowan-touching test/doctest.

### Known limitations

- GQL ISO 39075 acceptance is 11.1 % on a 7-feature seed (bootstrap;
  full coverage tracked).
- No Neo4j-current dialect; workspace targets openCypher v9 + GQL
  ISO only.
- `cy-208`: a third distinct rowan UB pattern (`cursor::free`
  stacked-borrows) is filed but unresolved upstream. Workspace
  pins `rowan = "0.15"` from crates.io; cy-934 / cy-yrz track the
  upstream rewrite.
- VS Code extension is a scaffold (cy-9w5 landed); not yet
  published to the marketplace.
- Lints: `pedantic` is on; `restriction` is not.
