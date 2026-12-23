//! Sentences of the ISO grammar, where each byte chooses a production.
//!
//! This reaches deep, valid structure that mutated text rarely does. Whether
//! the parser accepts them is up to `cyrs-tck/tests/gql.rs`: a fuzzer would
//! only dig up the few ambiguous ones that are described there.
#![no_main]

use std::sync::LazyLock;

use cyrs_fmt::FormatOptions;
use cyrs_sema::DialectMode;
use cyrs_tck::pipeline;
use cyrs_tck::reference::{Reference, generate::Derivations};
use libfuzzer_sys::fuzz_target;

static GRAMMAR: LazyLock<Reference> = LazyLock::new(Reference::gql);
static DERIVATIONS: LazyLock<Derivations<'static>> = LazyLock::new(|| Derivations::new(&GRAMMAR));

fuzz_target!(|choices: &[u8]| {
    let text = DERIVATIONS.derive(choices);
    let found = pipeline::run(&text, DialectMode::GqlAligned, None);
    assert!(found.plan.is_some() || !found.errors.is_empty(), "{text}");
    if let Some(problem) = pipeline::format_problem(&text, &FormatOptions::default()) {
        panic!("{problem}");
    }
});
