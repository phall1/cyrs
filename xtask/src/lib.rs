//! `xtask` — developer-task library.
//!
//! The binary at `src/main.rs` is a thin shell over the modules here.
//! Exposing the logic as a library lets integration tests (e.g. the
//! codegen drift gate in `codegen::tests`) call into it directly
//! without shelling out to `cargo run`.

#![forbid(unsafe_code)]
#![allow(clippy::unnecessary_wraps)]

pub mod cbindgen;
pub mod check_changelogs;
pub mod check_diag_codes;
pub mod check_recovery;
pub mod check_recovery_budget;
pub mod codegen;
pub mod gql_rules;
pub mod tree_sitter_parity;
pub mod wasm;

/// A developer tool is missing. Locally that skips the step, so nobody
/// needs the whole toolchain to commit; in CI it is an error, because a
/// gate that skips is a gate that passes.
///
/// # Errors
///
/// When the `CI` environment variable is set.
pub fn missing_tool(tool: &str, install: &str) -> anyhow::Result<()> {
    if std::env::var_os("CI").is_some() {
        anyhow::bail!("`{tool}` is required in CI but was not found");
    }
    println!("==> `{tool}` not found, skipping. Install with: {install}");
    Ok(())
}
