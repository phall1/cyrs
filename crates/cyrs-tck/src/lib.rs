//! Conformance suites for the front-end (spec 0001 §17.5, spec 0005 §5).
//!
//! | Test | Corpus | Must |
//! | ---- | ------ | ---- |
//! | `opencypher` | the whole openCypher TCK, `tck/full/` | accept and plan every valid query in both dialects, reject every invalid one |
//! | `gql` | sentences derived from the ISO grammar, [`mod@reference`] | accept every alternative of every production; plan it or say why not |
//! | `corpora` | `OpenGQL` samples, hand-written GQL scenarios, `v1.toml`, `embedder-m23.toml` | give the recorded verdict |
//!
//! None of them has a list of failures to tolerate, apart from the queries
//! whose failure depends on something outside the query.

#![forbid(unsafe_code)]

pub mod eval;
pub mod gherkin;
pub mod pipeline;
pub mod reference;
