//! `cargo xtask cbindgen`: the C header of `cyrs-ffi` (spec 0004 §5.6).

use std::path::PathBuf;
use std::process::Command;

use anyhow::{Result, bail};

use crate::{is_installed, missing_tool, root, run as run_command};

/// Write `crates/cyrs-ffi/include/cypher.h`, or with `check` compare it with
/// a fresh one, so that a change of the C interface shows up in review.
///
/// # Errors
///
/// When cbindgen fails, or the header differs.
pub fn run(check: bool) -> Result<()> {
    if !is_installed("cbindgen") {
        return missing_tool("cbindgen", "cargo install cbindgen --locked");
    }
    let dir = root().join("crates/cyrs-ffi");
    let header = dir.join("include/cypher.h");
    let output: PathBuf = if check {
        std::env::temp_dir().join(format!("cypher-{}.h", std::process::id()))
    } else {
        header.clone()
    };
    run_command(
        Command::new("cbindgen")
            .current_dir(root())
            .args(["--crate", "cyrs-ffi", "--config"])
            .arg(dir.join("cbindgen.toml"))
            .arg("--output")
            .arg(&output),
    )?;
    if check {
        let fresh = std::fs::read(&output)?;
        std::fs::remove_file(&output)?;
        if fresh != std::fs::read(&header)? {
            bail!(
                "{} is out of date: run `cargo xtask cbindgen`",
                header.display()
            );
        }
    }
    Ok(())
}
