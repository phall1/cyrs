//! The formatter against every query of the suites (spec 0001 §13.2).

use std::path::Path;

use cyrs_fmt::{FormatOptions, Indent, KeywordCasing};
use cyrs_syntax::parse;
use cyrs_tck::gherkin::load;
use cyrs_tck::pipeline::format_problem;
use cyrs_tck::reference::{Reference, generate::covering_corpus};

/// Every distinct query that parses.
fn queries() -> Vec<String> {
    let suites = Path::new(env!("CARGO_MANIFEST_DIR")).join("tck");
    let suite = |name: &str| load(&suites.join(name)).expect("readable").into_iter();
    let written = suite("full").chain(suite("gql-iso-39075/features"));
    let generated = covering_corpus(&Reference::gql()).into_iter();
    let mut all: Vec<_> = written
        .map(|case| case.query)
        .chain(generated.map(|s| s.text))
        .collect();
    all.sort();
    all.dedup();
    all.retain(|query| parse(query).errors().is_empty());
    all
}

fn assert_formats(queries: &[String], options: &FormatOptions) {
    let problems: Vec<_> = queries
        .iter()
        .filter_map(|query| format_problem(query, options))
        .collect();
    let first = problems[..problems.len().min(12)].join("\n\n");
    assert!(
        problems.is_empty(),
        "{} of {}\n{first}",
        problems.len(),
        queries.len()
    );
}

/// At any width, a query keeps its meaning and is formatted once and for all.
#[test]
fn queries_keep_their_meaning() {
    let queries = queries();
    assert!(queries.len() > 4_000, "{} queries", queries.len());
    for width in [100, 20, 0] {
        let options = FormatOptions {
            width,
            ..FormatOptions::default()
        };
        assert_formats(&queries, &options);
    }
    let options = FormatOptions {
        width: 30,
        keyword_casing: KeywordCasing::Lower,
        indent: Indent::Tabs,
    };
    assert_formats(&queries, &options);
}

/// The same with a comment in every place there can be one.
#[test]
fn comments_can_be_anywhere() {
    let comments = [
        "/* c */",
        "// c\n",
        "\n// c\n",
        "\n\n/* c\n d */\n\n",
        " /* a */ // b\n\n",
    ];
    let mut commented = Vec::new();
    for (n, query) in queries().iter().enumerate().step_by(5) {
        let mut text = String::new();
        let lexed = cyrs_syntax::lex(query);
        for (at, token) in lexed.tokens.iter().enumerate() {
            text.push_str(&query[token.range]);
            if token.kind.is_trivia() && (at + n) % 3 == 0 {
                text.push_str(comments[(at + n) / 3 % comments.len()]);
            }
        }
        if parse(&text).errors().is_empty() {
            commented.push(text);
        }
    }
    assert!(commented.len() > 800, "{} queries", commented.len());
    for width in [100, 20] {
        let options = FormatOptions {
            width,
            ..FormatOptions::default()
        };
        assert_formats(&commented, &options);
    }
}
