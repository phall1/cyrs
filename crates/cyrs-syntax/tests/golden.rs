//! Trees and syntax errors, checked against `tests/golden/`.

use std::fmt::Write as _;

use cyrs_syntax::{LineIndex, NodeOrToken, SyntaxKind, SyntaxNode, SyntaxToken, parse};

#[test]
fn errors() {
    cyrs_testkit::golden("tests/golden/errors", |source| {
        let lines = LineIndex::new(source);
        let mut out = String::new();
        for error in parse(source).errors() {
            let at = lines.line_col(error.offset);
            let place = format!("{}:{}", at.line + 1, at.col + 1);
            writeln!(out, "[E{:04}] {place} {}", error.code, error.message).unwrap();
        }
        out
    });
}

#[test]
fn trees() {
    cyrs_testkit::golden("tests/golden/trees", |source| {
        let parse = parse(source);
        assert!(parse.errors().is_empty(), "{source}: {:?}", parse.errors());
        let mut out = String::new();
        tree(&parse.syntax(), 0, &mut out);
        out
    });
}

/// One line per node; tokens of a node without children go on its line.
fn tree(node: &SyntaxNode, depth: usize, out: &mut String) {
    let indent = "  ".repeat(depth);
    write!(out, "{indent}{:?}", node.kind()).unwrap();
    let is_leaf = node.first_child().is_none();
    if !is_leaf {
        out.push('\n');
    }
    for child in node.children_with_tokens() {
        match child {
            NodeOrToken::Token(token) if token.kind().is_trivia() => {}
            NodeOrToken::Token(token) if is_leaf => write!(out, " {}", text(&token)).unwrap(),
            NodeOrToken::Token(token) => writeln!(out, "{indent}  {}", text(&token)).unwrap(),
            NodeOrToken::Node(child) => tree(&child, depth + 1, out),
        }
    }
    if is_leaf {
        out.push('\n');
    }
}

/// Keywords by kind, since the same word can also be a name.
fn text(token: &SyntaxToken) -> String {
    match token.kind() {
        SyntaxKind::STRING_LITERAL => token.text().replace('\n', "\\n"),
        kind if kind.is_keyword() => format!("{kind:?}"),
        _ => token.text().to_owned(),
    }
}
