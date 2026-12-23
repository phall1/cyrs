//! `cargo xtask tree-sitter-parity`: the editor grammar in
//! `tree-sitter-cypher/` accepts the language that `cyrs-syntax` accepts
//! (spec 0004 §8).
//!
//! Every query that is known to be valid goes into a file of its own and one
//! `tree-sitter parse` reads them all; an `ERROR` or `MISSING` node in any of
//! them is a failure. The queries are those that hold the parser itself to
//! the language: its golden trees, the openCypher TCK, the GQL scenarios and
//! samples, and sentences for every production of the ISO grammar.
//!
//! The other direction is only a floor. An editor grammar is tolerant by
//! design: it leaves clause order and much of the meaning to the parser. So
//! most golden syntax errors must be errors here too, but no particular one.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

use anyhow::{Context, Result, bail, ensure};
use cyrs_tck::gherkin::{self, Expected};
use cyrs_tck::reference::{Reference, generate::covering_corpus};

use crate::{is_installed, root};

/// Generate the grammar, run its own tests, then compare the languages.
///
/// # Errors
///
/// When a step fails or the grammar rejects a valid query.
pub fn run() -> Result<()> {
    let grammar = root().join("tree-sitter-cypher");
    let cli = cli(&grammar)?;
    let tree_sitter = |args: &[&str]| {
        let mut command = Command::new(&cli);
        command.args(args).current_dir(&grammar);
        command
    };
    crate::run(&mut tree_sitter(&["generate"]))?;
    crate::run(&mut tree_sitter(&["test"]))?;

    let valid = valid_queries()?;
    ensure!(valid.len() > 6_000, "only {} queries found", valid.len());
    let rejected = rejected(&tree_sitter, "valid", &valid)?;
    for (query, error) in rejected.iter().take(20) {
        println!("\n{error}\n{query}");
    }
    println!(
        "==> {} valid queries, {} rejected",
        valid.len(),
        rejected.len()
    );
    ensure!(rejected.is_empty(), "the grammar rejects valid queries");

    let invalid = golden("errors/recovery.txt")?;
    let caught = self::rejected(&tree_sitter, "invalid", &invalid)?.len();
    println!("==> {} invalid queries, {caught} rejected", invalid.len());
    ensure!(
        caught * 4 > invalid.len() * 3,
        "the grammar accepts too much"
    );
    Ok(())
}

/// The CLI that `npm install` puts beside the grammar, else the one on `PATH`.
fn cli(grammar: &Path) -> Result<PathBuf> {
    let local = grammar.join("node_modules/.bin/tree-sitter");
    if local.is_file() {
        return Ok(local);
    }
    if !is_installed("tree-sitter") {
        bail!("no `tree-sitter`: run `npm install` in tree-sitter-cypher/");
    }
    Ok("tree-sitter".into())
}

fn valid_queries() -> Result<Vec<String>> {
    let tck = root().join("crates/cyrs-tck/tck");
    // Not `lookahead.txt`: those need more lookahead than an LR grammar has.
    let mut queries = golden("trees/trees.txt")?;
    for features in ["full/features", "gql-iso-39075/features"] {
        let cases = gherkin::load(&tck.join(features))?.into_iter();
        let valid = cases.filter(|case| !matches!(case.expected, Expected::Invalid(_)));
        queries.extend(valid.map(|case| case.query));
    }
    for entry in fs::read_dir(tck.join("opengql-samples"))? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "gql") {
            queries.push(fs::read_to_string(path)?);
        }
    }
    for fixtures in ["v1.toml", "embedder-m23.toml"] {
        queries.extend(fixture_queries(&fs::read_to_string(tck.join(fixtures))?));
    }
    let sentences = covering_corpus(&Reference::gql());
    queries.extend(sentences.into_iter().map(|sentence| sentence.text));
    queries.sort();
    queries.dedup();
    Ok(queries)
}

/// The inputs of a golden file of `cyrs-syntax`.
fn golden(file: &str) -> Result<Vec<String>> {
    let path = root().join("crates/cyrs-syntax/tests/golden").join(file);
    let text = fs::read_to_string(&path).with_context(|| path.display().to_string())?;
    let inputs = text
        .split("\n====\n")
        .map(|case| case.split("\n----").next());
    Ok(inputs.flatten().map(str::to_owned).collect())
}

/// Queries with `outcome = "ok"`. The fixtures keep to one line per value and
/// no escapes, so this needs no TOML parser.
fn fixture_queries(text: &str) -> Vec<String> {
    let scenarios = text.split("[[scenario]]").skip(1);
    let valid = scenarios.filter(|s| s.contains("outcome = \"ok\""));
    let value = |line: &str| {
        Some(
            line.strip_prefix("query")?
                .trim_start_matches([' ', '='])
                .to_owned(),
        )
    };
    let quoted = valid.filter_map(|s| s.lines().find_map(value));
    quoted.map(|q| q[1..q.len() - 1].to_owned()).collect()
}

/// The queries in which tree-sitter finds an error, with its report.
fn rejected<'q>(
    tree_sitter: &impl Fn(&[&str]) -> Command,
    name: &str,
    queries: &'q [String],
) -> Result<Vec<(&'q str, String)>> {
    let target =
        env::var_os("CARGO_TARGET_DIR").map_or_else(|| root().join("target"), PathBuf::from);
    let dir = target.join("tree-sitter-parity").join(name);
    fs::create_dir_all(&dir)?;
    let dir = dir.canonicalize()?;
    let mut paths = String::new();
    for (i, query) in queries.iter().enumerate() {
        let path = dir.join(format!("{i}.cypher"));
        fs::write(&path, query)?;
        writeln!(paths, "{}", path.display())?;
    }
    let list = dir.join("paths.txt");
    fs::write(&list, paths)?;
    let list = list.to_str().context("the target directory is not UTF-8")?;
    let output = tree_sitter(&["parse", "--quiet", "--paths", list]).output()?;
    // Exit status 1 with one line per file that has an error.
    let report = String::from_utf8_lossy(&output.stdout);
    let prefix = format!("{}/", dir.display());
    let failures = report.lines().filter_map(|line| {
        let (number, error) = line.strip_prefix(&prefix)?.split_once(".cypher")?;
        let query = queries.get(number.parse::<usize>().ok()?)?;
        Some((query.as_str(), error.trim().to_owned()))
    });
    let failures: Vec<_> = failures.collect();
    if output.status.success() != failures.is_empty() {
        bail!("tree-sitter: {}", String::from_utf8_lossy(&output.stderr));
    }
    Ok(failures)
}
