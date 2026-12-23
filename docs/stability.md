# Stability

Until 1.0, a minor version (`0.2` to `0.3`) may break anything not listed as
stable, and the [changelog](../CHANGELOG.md) says how to adapt. A patch
version breaks nothing.

**Stable** now, and not to change even before 1.0:

- **[Diagnostic codes](./diagnostics.md).** A code keeps its meaning, and codes
  of removed checks are not used again. `E4500` to `E4999` are never assigned.
  The wording of messages can improve.
- **The agent protocol** within a `proto_version`. New optional fields do not
  change the version; anything else does.
- **Plans as JSON** within a `version`.
- **`schema.toml`** within a `cyrs_schema_version`, and
  **`cypher-project.toml`**.
- The names `GqlAligned` and `OpenCypherV9`, and those of the commands and
  their exit codes.

**May change** in a minor version: all Rust types. In particular a new
construct may add a variant to the enums of `cyrs-hir` and `cyrs-plan`. They
are not `#[non_exhaustive]`, because code that runs plans must not skip an
operator that it does not know. `SyntaxKind` and `DialectMode` are, as unknown
values there are harmless.

**No promise:** the text of `cypher parse` and `cypher explain`, the exact
layout of formatted queries, `cyrs-testkit`, `cyrs-tck` and `xtask`.

The oldest supported Rust version is in
[`rust-toolchain.toml`](../rust-toolchain.toml). Raising it is a minor version.

CI runs `cargo-semver-checks` on pull requests: a breaking change needs a new
minor version. What 1.0 needs is in
[spec 0005](./specs/0005-one-point-zero.md).
