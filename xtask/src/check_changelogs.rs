//! Every crate has a changelog with a section for the next release
//! (spec 0001 §18).

use anyhow::{Result, bail};

use crate::root;

/// Check the workspace's changelog and that of each crate.
///
/// # Errors
///
/// When one is missing or has no `## [Unreleased]` section.
pub fn run() -> Result<()> {
    let mut dirs = vec![root().to_path_buf()];
    for entry in std::fs::read_dir(root().join("crates"))? {
        dirs.push(entry?.path());
    }
    dirs.sort();
    let files = dirs.iter().map(|dir| dir.join("CHANGELOG.md"));
    let bad: Vec<String> = files
        .filter(|file| {
            let text = std::fs::read_to_string(file).unwrap_or_default();
            !text.contains("## [Unreleased]")
        })
        .map(|file| file.display().to_string())
        .collect();
    if !bad.is_empty() {
        bail!("no `## [Unreleased]` section in {}", bad.join(", "));
    }
    Ok(())
}
