//! `cargo xtask`: developer tasks.

#![forbid(unsafe_code)]

use std::process::Command;

use anyhow::{Result, bail};
use clap::Parser;
use xtask::{cbindgen, check_changelogs, is_installed, missing_tool, root, run};
use xtask::{tree_sitter_parity, wasm};

/// Developer tasks for the workspace.
#[derive(Parser)]
#[command(name = "xtask")]
enum Task {
    /// The pre-commit gate: format, clippy, tests, docs, licences, invariants
    /// (spec 0001 §17).
    Gate,
    /// Repository invariants that need no compiler. All of them run, and every
    /// failure is reported.
    Check,
    /// Rewrite the golden files with the current output. Review the diff.
    Bless {
        /// Only this package.
        #[arg(short, long)]
        package: Option<String>,
    },
    /// Build the documentation, denying warnings.
    Doc,
    /// Run one fuzz target for five minutes (spec 0001 §17.4).
    Fuzz {
        /// `text` or `sentences`.
        target: String,
    },
    /// Check that the tree-sitter grammar accepts what the parser accepts.
    TreeSitterParity,
    /// Build the WebAssembly artifacts, check their size and try them.
    Wasm,
    /// Write the C header, `crates/cyrs-ffi/include/cypher.h` (spec 0004 §5.6).
    Cbindgen {
        /// Compare it with a fresh one instead.
        #[arg(long)]
        check: bool,
    },
}

fn main() -> Result<()> {
    std::env::set_current_dir(root())?;
    match Task::parse() {
        Task::Gate => gate(),
        Task::Check => check(),
        Task::Bless { package } => bless(package.as_deref()),
        Task::Doc => doc(),
        Task::Fuzz { target } => {
            run(cargo("fuzz run").args([&target, "--", "-max_total_time=300"]))
        }
        Task::TreeSitterParity => tree_sitter_parity::run(),
        Task::Wasm => wasm::wasm(),
        Task::Cbindgen { check } => cbindgen::run(check),
    }
}

/// `cargo` with space-separated arguments.
fn cargo(args: &str) -> Command {
    let mut command = Command::new("cargo");
    command.args(args.split(' '));
    command
}

/// Stops at the first failure.
fn gate() -> Result<()> {
    run(&mut cargo("fmt --all --check"))?;
    run(&mut cargo(
        "clippy --workspace --all-targets --all-features -- -D warnings",
    ))?;
    run(&mut cargo("test --workspace --all-features --no-fail-fast"))?;
    doc()?;
    deny()?;
    check()
}

fn doc() -> Result<()> {
    run(cargo("doc --workspace --no-deps --lib").env("RUSTDOCFLAGS", "-D warnings"))
}

fn deny() -> Result<()> {
    if !is_installed("cargo-deny") {
        return missing_tool("cargo-deny", "cargo install cargo-deny --locked");
    }
    let mut deny = cargo("deny check");
    // In a git hook these point cargo-deny's advisory database at this checkout.
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
    ] {
        deny.env_remove(var);
    }
    run(&mut deny)
}

/// A name and what it runs.
type Gate = (&'static str, fn() -> Result<()>);

fn check() -> Result<()> {
    let gates: [Gate; 3] = [
        ("non-coupling (spec §2)", || {
            run(Command::new("sh").arg("scripts/check-noncoupling.sh"))
        }),
        ("changelogs", check_changelogs::run),
        ("C header", || cbindgen::run(true)),
    ];
    let mut failed = Vec::new();
    for (name, gate) in gates {
        println!("==> {name}");
        if let Err(error) = gate() {
            eprintln!("FAILED {name}: {error:#}");
            failed.push(name);
        }
    }
    if !failed.is_empty() {
        bail!("failed: {}", failed.join(", "));
    }
    Ok(())
}

fn bless(package: Option<&str>) -> Result<()> {
    let mut test = cargo("test --test golden");
    match package {
        Some(package) => test.args(["--package", package]),
        None => test.arg("--workspace"),
    };
    run(test.env("BLESS", "1"))
}
