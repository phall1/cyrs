//! `cargo xtask wasm`: the WebAssembly artifacts and their size caps.
//!
//! Both go through the same steps: `cargo build --release` for
//! `wasm32-unknown-unknown`, `wasm-bindgen`, `wasm-opt -Os`, `brotli -q 11`,
//! then a cap on the compressed size. What differs is in `Artifact`.
//!
//! A missing tool skips the rest of the pipeline locally and is an error
//! in CI (see [`crate::missing_tool`]), so the nightly size gate cannot
//! pass by not running.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::{is_installed, missing_tool, root, run};

const WASM_TARGET: &str = "wasm32-unknown-unknown";
const MIB: u64 = 1024 * 1024;

/// What rustc enables for `wasm32-unknown-unknown` by default. `wasm-opt`
/// assumes the 2017 MVP unless told, and rejects the module; it cannot read
/// the module's own feature list because the release profile strips it.
const WASM_FEATURES: [&str; 6] = [
    "--enable-bulk-memory",
    "--enable-multivalue",
    "--enable-mutable-globals",
    "--enable-nontrapping-float-to-int",
    "--enable-reference-types",
    "--enable-sign-ext",
];

/// One wasm deliverable and how it is packaged.
struct Artifact {
    /// Extra `cargo build` arguments, starting with the package.
    cargo_args: &'static [&'static str],
    /// File stem of the cdylib, which `wasm-bindgen` keeps.
    stem: &'static str,
    /// `wasm-bindgen --target`.
    bindgen_target: &'static str,
    /// Output directory, relative to the workspace root.
    out_dir: &'static str,
    /// Cap on the brotli-compressed size.
    size_limit: u64,
}

/// The agent API. Size cap: spec 0004 §4.2.
const AGENT: Artifact = Artifact {
    cargo_args: &["-p", "cyrs-wasm"],
    stem: "cyrs_wasm",
    bindgen_target: "web",
    out_dir: "crates/cyrs-wasm/pkg",
    size_limit: 2 * MIB,
};

/// The language server for the demo page. Size cap: spec 0004 §7, looser
/// because it carries `lsp-types`.
///
/// `no-modules` because the worker is a classic `DedicatedWorkerGlobalScope`:
/// `type: "module"` workers do not honour wasm-bindgen's module output on
/// every browser we care about (spec 0004 §11).
const LSP_WEB: Artifact = Artifact {
    cargo_args: &["-p", "cyrs-lsp", "--features", "web-lsp"],
    stem: "cyrs_lsp",
    bindgen_target: "no-modules",
    out_dir: "demo/web/pkg-lsp",
    size_limit: 3 * MIB,
};

/// Builds both artifacts, checks their size, and tries them in Node.
///
/// # Errors
///
/// When a step fails, a cap is exceeded, or a tool is missing in CI.
pub fn wasm() -> Result<()> {
    for artifact in [AGENT, LSP_WEB] {
        if !artifact.build_and_check_size()? {
            return Ok(());
        }
    }
    run(Command::new("node").arg(root().join("demo/web/smoke.mjs")))
}

impl Artifact {
    /// Compile and bindgen. Returns the bound `.wasm`, or `None` when a
    /// missing tool ended the pipeline early.
    fn build(&self) -> Result<Option<PathBuf>> {
        let root = root();
        if !wasm_target_installed()? {
            missing_tool(WASM_TARGET, &format!("rustup target add {WASM_TARGET}"))?;
            return Ok(None);
        }
        run(Command::new("cargo")
            .current_dir(root)
            .args(["build", "--release", "--target", WASM_TARGET])
            .args(self.cargo_args))?;

        if !is_installed("wasm-bindgen") {
            missing_tool("wasm-bindgen", "cargo install wasm-bindgen-cli --locked")?;
            return Ok(None);
        }
        let out_dir = root.join(self.out_dir);
        std::fs::create_dir_all(&out_dir)?;
        let target_dir =
            std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| root.join("target"), PathBuf::from);
        run(Command::new("wasm-bindgen")
            .args(["--target", self.bindgen_target, "--out-dir"])
            .arg(&out_dir)
            .arg(
                target_dir
                    .join(WASM_TARGET)
                    .join("release")
                    .join(self.stem)
                    .with_extension("wasm"),
            ))?;
        Ok(Some(out_dir.join(format!("{}_bg.wasm", self.stem))))
    }

    /// Whether every tool was there.
    fn build_and_check_size(&self) -> Result<bool> {
        let Some(wasm) = self.build()? else {
            return Ok(false);
        };
        for (tool, install) in [
            ("wasm-opt", "your package manager (binaryen)"),
            ("brotli", "your package manager"),
        ] {
            if !is_installed(tool) {
                missing_tool(tool, install)?;
                return Ok(false);
            }
        }
        run(Command::new("wasm-opt")
            .arg("-Os")
            .args(WASM_FEATURES)
            .arg(&wasm)
            .arg("-o")
            .arg(&wasm))?;
        let compressed = wasm.with_extension("wasm.br");
        run(Command::new("brotli")
            .args(["--force", "-q", "11", "-o"])
            .arg(&compressed)
            .arg(&wasm))?;

        let size = std::fs::metadata(&compressed)?.len();
        let limit = self.size_limit;
        println!("==> {}: {size} bytes (limit {limit})", compressed.display());
        if size > limit {
            bail!("{} is {size} bytes, over the {limit} cap", self.stem);
        }
        Ok(true)
    }
}

/// Is the wasm32 standard library installed for the active toolchain?
fn wasm_target_installed() -> Result<bool> {
    let output = Command::new("rustc")
        .args(["--print", "target-libdir", "--target", WASM_TARGET])
        .output()
        .context("spawning rustc")?;
    let dir = String::from_utf8_lossy(&output.stdout);
    Ok(output.status.success() && Path::new(dir.trim()).is_dir())
}
