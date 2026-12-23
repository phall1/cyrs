//! Runs one query through every layer, and checks what must hold for any
//! text whatsoever. Tests and fuzz targets share it.

use cyrs_diag::{Diagnostic, Severity};
use cyrs_fmt::{FormatOptions, format_with};
use cyrs_plan::Plan;
use cyrs_schema::SchemaProvider;
use cyrs_sema::{DialectMode, SemaOptions};
use cyrs_syntax::{LexToken, NodeOrToken, SyntaxKind, WalkEvent, lex, parse};

/// What became of a query.
#[derive(Debug)]
pub struct Outcome {
    /// Errors, warnings left out.
    pub errors: Vec<Diagnostic>,
    /// The plan, if there is one.
    pub plan: Option<Plan>,
}

/// Analyses and plans `query`.
///
/// # Panics
/// If the tree is not lossless or a diagnostic points outside the text.
#[must_use]
pub fn run(query: &str, dialect: DialectMode, schema: Option<&dyn SchemaProvider>) -> Outcome {
    let parse = parse(query);
    assert_eq!(parse.syntax().to_string(), query, "the tree is lossless");
    let program = cyrs_hir::lower(&parse, dialect);
    let options = SemaOptions {
        dialect,
        ..SemaOptions::default()
    };
    let mut errors = cyrs_sema::analyse(&parse, &program, schema, &options).diagnostics;
    for diagnostic in &errors {
        let others = diagnostic.related.iter().map(|r| r.range);
        for range in others.chain([diagnostic.primary.range]) {
            let text = query.get(std::ops::Range::<usize>::from(range));
            assert!(text.is_some(), "{range:?} is not in {query:?}");
        }
    }
    errors.retain(|d| d.severity == Severity::Error);
    Outcome {
        errors,
        plan: cyrs_plan::plan(&program).ok(),
    }
}

/// The tree without whitespace, and with keywords in one case.
fn tree(text: &str) -> (Vec<String>, Vec<String>) {
    let parse = parse(text);
    assert_eq!(parse.errors(), [], "{text}");
    let (mut tree, mut comments) = (Vec::new(), Vec::new());
    for event in parse.syntax().preorder_with_tokens() {
        match event {
            WalkEvent::Enter(NodeOrToken::Node(node)) => tree.push(format!("{:?}", node.kind())),
            WalkEvent::Leave(NodeOrToken::Node(_)) => tree.push(")".into()),
            WalkEvent::Enter(NodeOrToken::Token(token)) if token.kind().is_trivia() => {
                if token.kind() != SyntaxKind::WHITESPACE {
                    comments.push(token.text().trim_end().to_owned());
                }
            }
            WalkEvent::Enter(NodeOrToken::Token(token)) if token.kind().is_keyword() => {
                tree.push(token.text().to_uppercase());
            }
            WalkEvent::Enter(NodeOrToken::Token(token)) => tree.push(token.text().to_owned()),
            WalkEvent::Leave(NodeOrToken::Token(_)) => {}
        }
    }
    (tree, comments)
}

/// What is wrong with how a query is formatted: it must keep its meaning and
/// comments, and not change when formatted again.
#[must_use]
pub fn format_problem(query: &str, options: &FormatOptions) -> Option<String> {
    let once = format_with(query, options).ok()?;
    if !parse(&once).errors().is_empty() {
        return Some(format!(
            "no longer parses:\n{query}\n---\n{once}{:?}",
            parse(&once).errors()
        ));
    }
    if tree(query) != tree(&once) {
        return Some(format!("means something else:\n{query}\n---\n{once}"));
    }
    let twice = format_with(&once, options).ok()?;
    if once != twice {
        return Some(format!("changes again:\n{query}\n---\n{once}---\n{twice}"));
    }
    // Strings, quoted names and comments of several lines stay as they are, and
    // so does what `cypher-fmt: off` is about.
    let is_kept = |t: &LexToken| t.kind != SyntaxKind::WHITESPACE && once[t.range].contains('\n');
    let trailing = once.lines().any(|line| line.ends_with([' ', '\t']));
    (trailing && !once.contains("cypher-fmt:") && !lex(&once).tokens.iter().any(is_kept))
        .then(|| format!("trailing blanks:\n{query}\n---\n{once}"))
}
