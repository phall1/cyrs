//! What `diff` and `lint` report about schema files.

#![cfg(feature = "file")]

use std::fmt::Write as _;

use cyrs_schema::{InMemorySchema, diff::diff, file::load_from_toml_str, lint::lint};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden");

fn load(toml: &str) -> InMemorySchema {
    let toml = format!("meta.cyrs_schema_version = \"0.1.0\"\n{toml}");
    load_from_toml_str(&toml).expect("a schema")
}

/// Each case has the old schema, `-- new`, and the new one.
#[test]
fn differences() {
    cyrs_testkit::golden(format!("{DIR}/diff"), |input| {
        let (old, new) = input.split_once("-- new\n").expect("two schemas");
        let (old, new) = (load(old), load(new));
        assert!(diff(&old, &old).is_empty());
        let found = diff(&old, &new);
        assert_eq!(found.has_breaking(), !found.breaking.is_empty());
        let mut out = String::new();
        for e in [found.adds, found.removes, found.breaking].iter().flatten() {
            writeln!(out, "{} {} {}: {}", e.kind, e.category, e.path, e.detail).unwrap();
        }
        out
    });
}

#[test]
fn lints() {
    cyrs_testkit::golden(format!("{DIR}/lint"), |input| {
        let found: Vec<_> = lint(&load(input)).iter().map(ToString::to_string).collect();
        found.join("\n")
    });
}
