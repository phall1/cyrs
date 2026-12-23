//! Any text at all, through every layer in both dialects.
#![no_main]

use cyrs_fmt::FormatOptions;
use cyrs_sema::DialectMode;
use cyrs_tck::pipeline;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    for dialect in [DialectMode::GqlAligned, DialectMode::OpenCypherV9] {
        let found = pipeline::run(text, dialect, None);
        assert!(found.plan.is_some() || !found.errors.is_empty(), "{text}");
    }
    if let Some(problem) = pipeline::format_problem(text, &FormatOptions::default()) {
        panic!("{problem}");
    }
});
