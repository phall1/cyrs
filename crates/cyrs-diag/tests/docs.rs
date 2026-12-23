//! `docs/diagnostics.md` lists every code with what its documentation says.
//! `BLESS=1` writes it.

use std::fmt::Write as _;
use std::path::Path;

const GROUPS: [(char, u16, &str); 8] = [
    ('E', 0, "Syntax"),
    ('E', 1000, "Names"),
    ('E', 2000, "Meaning"),
    ('E', 3000, "Schema"),
    ('E', 4000, "Dialect"),
    ('E', 5000, "Types"),
    ('W', 6000, "Lints"),
    ('W', 7000, "Performance"),
];

const INTRODUCTION: &str = "\
# Diagnostics

Every message has a code that keeps its meaning for ever: codes of removed
checks are not used again. `E4500` to `E4999` are for embedders and never
assigned here. A code says what the finding is about, not how bad it is: some
`E` codes are reported as warnings.

Everything is checked at once and reported in source order. The schema codes
need a [schema](./specs/0002-schema-file-format.md). Lints are off unless you
ask for them, with `cypher check --lints`, the `lints` option of the language
server, or [`[project.lint]`](./specs/0003-project-manifest.md) in a manifest.

This page is generated from [`codes.rs`](../crates/cyrs-diag/src/codes.rs) by
`BLESS=1 cargo test -p cyrs-diag --test docs`.
";

#[test]
fn the_page_is_up_to_date() {
    let source = include_str!("../src/codes.rs");
    let codes = source.split_once("\ncodes! {").expect("the list").1;
    let codes = codes.split_once("\n}").expect("its end").0;
    let mut page = String::from(INTRODUCTION);
    let mut groups = GROUPS.iter().peekable();
    let mut text = Vec::new();
    for line in codes.lines().map(str::trim) {
        if let Some(doc) = line.strip_prefix("///") {
            text.push(doc.trim());
        } else if let Some((code, number)) = line.split_once(" = ") {
            let number: u16 = number.trim_end_matches(',').parse().expect("a number");
            while let Some((_, _, title)) = groups.next_if(|(_, first, _)| *first <= number) {
                if groups.peek().is_none_or(|(_, next, _)| number < *next) {
                    write!(page, "\n## {title}\n\n| Code | Meaning |\n| --- | --- |\n").unwrap();
                }
            }
            // The first paragraph, outside of which nothing fits a table.
            let paragraph = text
                .split(|line| line.is_empty())
                .next()
                .unwrap_or_default();
            let meaning = paragraph.join(" ").replace('|', "\\|");
            assert!(!meaning.is_empty(), "{code} has no documentation");
            writeln!(page, "| `{code}` | {meaning} |").unwrap();
            text.clear();
        }
    }
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/diagnostics.md");
    if std::env::var_os("BLESS").is_some() {
        std::fs::write(&file, &page).expect("writable");
    }
    let current = std::fs::read_to_string(&file).unwrap_or_default();
    let current = current.replace("\r\n", "\n");
    assert!(current == page, "run this again with BLESS=1");
}
