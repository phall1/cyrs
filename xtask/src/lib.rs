//! `xtask`: developer tasks. The binary at `src/main.rs` is a thin shell over
//! the modules here.

#![forbid(unsafe_code)]

use std::path::Path;
use std::process::{Command, ExitStatus};

use anyhow::{Context, Result, bail};

pub mod cbindgen;
pub mod check_changelogs;
pub mod tree_sitter_parity;
pub mod wasm;

/// The workspace root.
#[must_use]
pub fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.."))
}

/// Run a command in the foreground; failing to exit cleanly is an error.
///
/// # Errors
///
/// When the program cannot be started or fails.
pub fn run(command: &mut Command) -> Result<()> {
    let program = command.get_program().to_string_lossy().into_owned();
    let args = command.get_args().map(std::ffi::OsStr::to_string_lossy);
    let line = std::iter::once(program.as_str().into()).chain(args);
    let line = line.collect::<Vec<_>>().join(" ");
    println!("==> {line}");
    let status = command
        .status()
        .with_context(|| format!("running `{program}`"))?;
    succeeded(status).with_context(|| format!("`{line}`"))
}

fn succeeded(status: ExitStatus) -> Result<()> {
    if !status.success() {
        bail!("failed with {status}");
    }
    Ok(())
}

/// Whether `program` is on `PATH`.
#[must_use]
pub fn is_installed(program: &str) -> bool {
    let probe = Command::new(program).arg("--version").output();
    probe.is_ok_and(|output| output.status.success())
}

/// A developer tool is missing. Locally that skips the step, so nobody
/// needs the whole toolchain to commit; in CI it is an error, because a
/// gate that skips is a gate that passes.
///
/// # Errors
///
/// When the `CI` environment variable is set.
pub fn missing_tool(tool: &str, install: &str) -> Result<()> {
    if std::env::var_os("CI").is_some() {
        bail!("`{tool}` is required in CI but was not found");
    }
    println!("==> `{tool}` not found, skipping. Install with: {install}");
    Ok(())
}
