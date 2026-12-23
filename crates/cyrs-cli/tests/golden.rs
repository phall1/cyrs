//! Runs the binary (spec 0001 §16).
//!
//! The first line of a case is the command. `<<< name` starts a file in the
//! directory it runs in, and `<<< -` its standard input. The output is what
//! the command printed, its exit code if not 0, and the files it changed.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::{fs, str};

use assert_cmd::Command;
use protobuf::{Enum, Message};
use scip::types::{Index, SymbolRole};

#[test]
fn golden() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden");
    cyrs_testkit::golden(dir, run);
}

fn run(case: &str) -> String {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let mut parts = case.split("\n<<< ");
    let command = parts.next().unwrap_or_default();
    let files: BTreeMap<_, _> = parts
        .map(|part| part.split_once('\n').unwrap_or((part, "")))
        .map(|(name, text)| (name, format!("{text}\n")))
        .collect();
    for (name, text) in files.iter().filter(|(name, _)| **name != "-") {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().expect("in the directory")).expect("creates");
        fs::write(path, text).expect("writes");
    }
    let mut cypher = Command::cargo_bin("cypher").expect("the binary exists");
    cypher.current_dir(&dir).args(command.split(' ').skip(1));
    if let Some(text) = files.get("-") {
        cypher.write_stdin(text.as_str());
    }
    let result = cypher.output().expect("it runs");

    let mut out = if command.contains("--stdout") {
        describe(&Index::parse_from_bytes(&result.stdout).expect("an index"))
    } else {
        str::from_utf8(&result.stdout).expect("UTF-8").to_owned()
    };
    out.push_str(str::from_utf8(&result.stderr).expect("UTF-8"));
    if !result.status.success() {
        let _ = writeln!(out, "exit {}", result.status.code().expect("not killed"));
    }
    for (name, old) in files.iter().filter(|(name, _)| **name != "-") {
        let new = fs::read_to_string(dir.path().join(name)).expect("still there");
        if new != *old {
            let _ = write!(out, "<<< {name}\n{new}");
        }
    }
    without_directory(&out, dir.path())
}

/// The directory is another one each time, and may be a symbolic link.
fn without_directory(out: &str, dir: &Path) -> String {
    let real = dir.canonicalize().expect("exists");
    let out = out.replace(&*real.to_string_lossy(), "$DIR");
    let out = out.replace(&*dir.to_string_lossy(), "$DIR");
    if cfg!(windows) {
        as_on_unix(&out, dir)
    } else {
        out
    }
}

/// Paths, error messages and the name of the program differ on Windows.
fn as_on_unix(out: &str, dir: &Path) -> String {
    let dir = format!("/{}", dir.to_string_lossy().replace('\\', "/"));
    let lines = out.lines().map(|line| {
        // Text of a token is escaped, and has no paths.
        if line.contains("WHITESPACE@") {
            return format!("{line}\n");
        }
        let line = line
            .replace('\\', "/")
            .replace(&dir, "$DIR")
            .replace("cypher.exe", "cypher")
            .replace(
                "The system cannot find the file specified.",
                "No such file or directory",
            );
        format!("{line}\n")
    });
    lines.collect()
}

fn describe(index: &Index) -> String {
    let mut out = format!("{}\n", index.metadata.project_root);
    for document in &index.documents {
        let _ = writeln!(out, "{} ({})", document.relative_path, document.language);
        for info in &document.symbols {
            let kind = info.kind.enum_value().expect("a known kind");
            let _ = writeln!(out, "  {kind:?} {} = {}", info.display_name, info.symbol);
        }
        for occurrence in &document.occurrences {
            let role = SymbolRole::from_i32(occurrence.symbol_roles).expect("one role");
            let _ = writeln!(
                out,
                "  {:?} {role:?} {}",
                occurrence.range, occurrence.symbol
            );
        }
    }
    out
}
