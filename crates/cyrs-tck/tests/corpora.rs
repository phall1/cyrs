//! Curated queries beside the two generated or vendored suites.

use std::path::{Path, PathBuf};

use cyrs_sema::DialectMode;
use cyrs_tck::gherkin::load;
use cyrs_tck::pipeline;
use serde::Deserialize;

fn corpus(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tck").join(name)
}

fn errors(query: &str) -> Vec<String> {
    let found = pipeline::run(query, DialectMode::GqlAligned, None).errors;
    found
        .iter()
        .map(|d| format!("{} {}", d.code, d.message))
        .collect()
}

fn assert_all_accepted(queries: impl Iterator<Item = (String, String)>, at_least: usize) {
    let mut count = 0;
    let mut failures = Vec::new();
    for (name, query) in queries {
        count += 1;
        let errors = errors(&query);
        if !errors.is_empty() {
            failures.push(format!("{name}: {query}\n{errors:?}"));
        }
    }
    assert!(count >= at_least, "only {count} queries found");
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// The samples of the `OpenGQL` project.
#[test]
fn opengql_samples() {
    let files = std::fs::read_dir(corpus("opengql-samples")).expect("the samples are vendored");
    let samples = files.map(|entry| entry.expect("readable").path());
    let samples = samples.filter(|path| path.extension().is_some_and(|e| e == "gql"));
    let read = |path: PathBuf| {
        let query = std::fs::read_to_string(&path).expect("readable");
        (path.display().to_string(), query)
    };
    assert_all_accepted(samples.map(read), 14);
}

/// Hand-written scenarios for what GQL adds to openCypher.
#[test]
fn gql_scenarios() {
    let cases = load(&corpus("gql-iso-39075/features")).expect("readable");
    assert_all_accepted(cases.into_iter().map(|c| (c.id, c.query)), 140);
}

#[derive(Deserialize)]
struct Fixtures {
    scenario: Vec<Scenario>,
}

#[derive(Deserialize)]
struct Scenario {
    name: String,
    query: String,
    outcome: Outcome,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Outcome {
    Ok,
    Error,
}

/// `v1.toml` is shared with the tree-sitter grammar; `embedder-m23.toml`
/// belongs to embedders, who add what their previous parser accepted.
#[test]
fn fixtures() {
    for file in ["v1.toml", "embedder-m23.toml"] {
        let text = std::fs::read_to_string(corpus(file)).expect("readable");
        let fixtures: Fixtures = toml::from_str(&text).expect("valid TOML");
        assert!(!fixtures.scenario.is_empty());
        for Scenario {
            name,
            query,
            outcome,
        } in fixtures.scenario
        {
            // These are fragments of syntax, so only syntax counts.
            let accepted = cyrs_syntax::parse(&query).errors().is_empty();
            assert_eq!(accepted, outcome == Outcome::Ok, "{file}: {name}: {query}");
        }
    }
}
