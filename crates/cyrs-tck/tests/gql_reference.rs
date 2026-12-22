//! GQL conformance against the executable reference grammar (spec 0005 §5).
//!
//! The corpus is derived from the vendored `GQL.g4`: every alternative of
//! every parser rule, in every parent context. Nothing here is hand-picked,
//! so a gap cannot hide behind a missing scenario.

use std::collections::BTreeMap;

use cyrs_tck::reference::{Reference, generate::covering_corpus};

fn parses(src: &str) -> bool {
    cyrs_syntax::parse(src).errors().is_empty()
}

/// The generator and the recogniser must agree, or neither is evidence.
#[test]
fn reference_accepts_its_own_corpus() {
    let reference = Reference::gql();
    let corpus = covering_corpus(&reference);
    let rejected: Vec<_> = corpus
        .iter()
        .filter(|s| !reference.accepts(&s.text))
        .map(|s| format!("{}: {}", s.rule, s.text))
        .collect();
    println!("corpus: {} sentences", corpus.len());
    assert!(
        rejected.is_empty(),
        "{} rejected, first: {:#?}",
        rejected.len(),
        &rejected[..rejected.len().min(20)]
    );
}

#[test]
fn parser_accepts_every_production() {
    let reference = Reference::gql();
    let corpus = covering_corpus(&reference);
    let mut failures: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for s in corpus.iter().filter(|s| !parses(&s.text)) {
        failures.entry(&s.rule).or_default().push(&s.text);
    }
    let failed: usize = failures.values().map(Vec::len).sum();
    for (rule, texts) in &failures {
        println!("{rule} ({}): {}", texts.len(), texts[0]);
    }
    assert_eq!(failed, 0, "of {} sentences", corpus.len());
}
