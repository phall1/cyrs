//! Golden tests for the workspace. Dev-only; never published.
//!
//! A golden file holds many cases (spec 0001 §17.6):
//!
//! ```text
//! MATCH (n) RETURN m
//! ----
//! error[E1001]: unresolved variable `m`
//! ====
//! RETURN 1
//! ----
//! ```
//!
//! [`golden`] feeds each input to a function and compares what it returns
//! with the text after `----`. With `BLESS=1`, which `cargo xtask bless`
//! sets, it rewrites the files instead; review the diff before committing.
//!
//! The crate depends on nothing, so using it does not make a crate's tests
//! wait for the rest of the workspace to compile.

#![forbid(unsafe_code)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const CASE: &str = "\n====\n";
const OUTPUT: &str = "\n----";

/// Checks every case in the `.txt` files of `dir`.
///
/// Trailing blank space of an output is not significant.
///
/// # Panics
/// If an output differs, or `dir` holds no cases.
pub fn golden(dir: impl AsRef<Path>, run: impl Fn(&str) -> String) {
    let dir = dir.as_ref();
    let bless = std::env::var_os("BLESS").is_some_and(|value| value == "1");
    let mut count = 0;
    let mut failures = String::new();
    for path in files(dir) {
        let text = read(&path);
        let mut actual = Vec::new();
        for case in text.split(CASE) {
            count += 1;
            let (input, expected) = case.split_once(OUTPUT).unwrap_or((case, ""));
            let output = run(input);
            let (output, expected) = (output.trim_end(), expected.trim_matches('\n').trim_end());
            if output != expected && !bless {
                let name = path.file_name().unwrap_or_default().display();
                let _ = write!(
                    failures,
                    "\n{name}:\n{input}\n---- expected\n{expected}\n---- actual\n{output}\n"
                );
            }
            let gap = if output.is_empty() { "" } else { "\n" };
            actual.push(format!("{}{OUTPUT}{gap}{output}", input.trim_end()));
        }
        if bless {
            std::fs::write(&path, actual.join(CASE) + "\n").expect("golden files are writable");
        }
    }
    assert!(count > 0, "no golden files in {}", dir.display());
    assert!(
        failures.is_empty(),
        "{failures}\nTo accept: cargo xtask bless"
    );
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(dir).expect("the golden directory exists");
    let paths = entries.map(|entry| entry.expect("readable").path());
    let mut files: Vec<_> = paths
        .filter(|path| path.extension().is_some_and(|e| e == "txt"))
        .collect();
    files.sort();
    files
}

/// Checkouts may have converted line endings.
fn read(path: &Path) -> String {
    let text = std::fs::read_to_string(path).expect("golden files are UTF-8");
    text.replace("\r\n", "\n").trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::golden;

    const CASES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden");

    #[test]
    fn matching_cases_pass() {
        golden(CASES, str::to_uppercase);
    }

    #[test]
    #[should_panic(expected = "---- expected\nA\nB\n---- actual\na\nb")]
    fn a_difference_is_shown() {
        golden(CASES, str::to_owned);
    }

    #[test]
    #[should_panic(expected = "no golden files")]
    fn an_empty_directory_is_an_error() {
        golden(env!("CARGO_MANIFEST_DIR"), str::to_owned);
    }
}
