//! Helpers for reading the CST.
//!
//! A cursor to a child is an allocation, so these look at its kind first.

use cyrs_syntax::{SyntaxElement, SyntaxKind, SyntaxNode, SyntaxToken};
use smol_str::SmolStr;

use SyntaxKind as K;

/// First child node of a kind.
pub(crate) fn child(node: &SyntaxNode, kind: SyntaxKind) -> Option<SyntaxNode> {
    node.first_child_by_kind(&|k| k == kind)
}

/// Child nodes of a kind.
pub(crate) fn children(
    node: &SyntaxNode,
    kind: SyntaxKind,
) -> impl Iterator<Item = SyntaxNode> + use<> {
    node.children().by_kind(move |k| k == kind)
}

/// Direct tokens, without trivia.
pub(crate) fn tokens(node: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> + use<> {
    tokens_where(node, |k| !k.is_trivia())
}

fn tokens_where<F: Fn(SyntaxKind) -> bool>(
    node: &SyntaxNode,
    matches: F,
) -> impl Iterator<Item = SyntaxToken> + use<F> {
    node.children_with_tokens()
        .by_kind(matches)
        .filter_map(SyntaxElement::into_token)
}

/// Whether a token of this kind is a direct child.
pub(crate) fn has(node: &SyntaxNode, kind: SyntaxKind) -> bool {
    let children = node.green();
    children.children().any(|c| c.kind().0 == kind as u16)
}

/// Direct tokens that are names, or could be.
pub(crate) fn names(node: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> + use<> {
    tokens_where(node, is_name)
}

/// Whether a token can be a name: an identifier, which includes a keyword used
/// as a name, or a quoted name.
#[must_use]
pub fn is_name(kind: SyntaxKind) -> bool {
    matches!(kind, K::IDENT | K::QUOTED_IDENT | K::STRING_LITERAL)
}

/// Child nodes that are expressions.
pub(crate) fn exprs(node: &SyntaxNode) -> impl Iterator<Item = SyntaxNode> + use<> {
    node.children().by_kind(is_expr)
}

fn is_expr(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        K::LITERAL_EXPR
            | K::TYPED_TEMPORAL_LITERAL
            | K::PARAM_EXPR
            | K::VAR_EXPR
            | K::PROP_ACCESS_EXPR
            | K::SUBSCRIPT_EXPR
            | K::INDEX_EXPR
            | K::SLICE_EXPR
            | K::FUNCTION_CALL
            | K::PAREN_EXPR
            | K::LIST_LITERAL
            | K::MAP_LITERAL
            | K::MAP_PROJECTION
            | K::LIST_COMPREHENSION
            | K::PATTERN_COMPREHENSION
            | K::LIST_PREDICATE_EXPR
            | K::CASE_EXPR
            | K::BINARY_EXPR
            | K::UNARY_EXPR
            | K::STRING_OP_EXPR
            | K::REGEX_MATCH_EXPR
            | K::IN_EXPR
            | K::IS_NULL_EXPR
            | K::IS_TYPED_EXPR
            | K::TYPE_CAST_EXPR
            | K::CAST_EXPR
            | K::TRUTH_VALUE_PREDICATE
            | K::LABEL_PREDICATE
            | K::DIRECTED_PREDICATE
            | K::ENDPOINT_PREDICATE
            | K::NORMALIZED_PREDICATE
            | K::WHEN_OPERAND
            | K::PATTERN_PREDICATE
            | K::EXISTS_SUBQUERY_EXPR
            | K::VALUE_QUERY_EXPR
            | K::PATH_CONSTRUCTOR
            | K::GRAPH_EXPR
            | K::TABLE_EXPR
            | K::LET_EXPR
    )
}

/// Text of a name: without quotes or escapes.
#[must_use]
pub fn name_text(token: &SyntaxToken) -> SmolStr {
    let text = token.text();
    match token.kind() {
        K::QUOTED_IDENT => {
            let inner = text.trim_start_matches('@');
            let inner = inner.strip_prefix('`').unwrap_or(inner);
            let inner = inner.strip_suffix('`').unwrap_or(inner);
            SmolStr::new(inner.replace("``", "`"))
        }
        K::STRING_LITERAL => unquote(text),
        _ => SmolStr::new(text),
    }
}

/// `$name` or `$$name` without the sigil and quotes.
#[must_use]
pub fn param_text(token: &SyntaxToken) -> SmolStr {
    let name = token.text().trim_start_matches('$');
    match name.as_bytes().first() {
        Some(b'"' | b'\'') => unquote(name),
        Some(b'`') => SmolStr::new(name.trim_matches('`').replace("``", "`")),
        _ => SmolStr::new(name),
    }
}

/// Value of a string literal. The lexer has already reported bad escapes;
/// they are kept verbatim here.
pub(crate) fn unquote(text: &str) -> SmolStr {
    let (raw, text) = match text.strip_prefix('@') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let Some(quote) = text.chars().next() else {
        return SmolStr::default();
    };
    let inner = &text[quote.len_utf8()..];
    let inner = inner.strip_suffix(quote).unwrap_or(inner);
    if !inner.contains(['\\', quote]) {
        return SmolStr::new(inner);
    }
    let mut out = String::with_capacity(inner.len());
    let mut rest = inner;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        if c == quote {
            rest = rest.strip_prefix(quote).unwrap_or(rest);
        } else if c == '\\' && !raw {
            let (value, len) = escape(rest);
            out.push(value);
            rest = &rest[len..];
            continue;
        }
        out.push(c);
    }
    SmolStr::new(out)
}

/// The character an escape stands for and its length after the `\`.
fn escape(rest: &str) -> (char, usize) {
    let Some(c) = rest.chars().next() else {
        return ('\\', 0);
    };
    let simple = match c {
        'n' => '\n',
        't' => '\t',
        'r' => '\r',
        'b' => '\u{8}',
        'f' => '\u{c}',
        'u' | 'U' => {
            let widths: &[usize] = if c == 'u' { &[4] } else { &[8, 6] };
            for &width in widths {
                let code = rest
                    .get(1..=width)
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                    .and_then(char::from_u32);
                if let Some(value) = code {
                    return (value, 1 + width);
                }
            }
            return ('\\', 0);
        }
        other => other,
    };
    (simple, c.len_utf8())
}

/// Value of an integer literal, or `None` if it does not fit.
pub(crate) fn integer(text: &str) -> Option<u64> {
    let digits = text.replace('_', "");
    let radix = |prefix: [&str; 2], base| {
        prefix
            .iter()
            .find_map(|p| digits.strip_prefix(p))
            .map(|d| u64::from_str_radix(d, base).ok())
    };
    radix(["0x", "0X"], 16)
        .or_else(|| radix(["0o", "0O"], 8))
        .or_else(|| radix(["0b", "0B"], 2))
        .unwrap_or_else(|| digits.parse().ok())
}

/// Value of an approximate literal, or `None` if it does not fit.
pub(crate) fn float(text: &str) -> Option<f64> {
    let digits = text.replace('_', "");
    let digits = digits.trim_end_matches(['f', 'F', 'd', 'D']);
    digits.parse().ok().filter(|v: &f64| v.is_finite())
}

/// Bytes of `X'…'`.
pub(crate) fn bytes(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text
        .bytes()
        .skip(1)
        .filter_map(|b| (b as char).to_digit(16))
        .map(|d| u8::try_from(d).unwrap_or_default())
        .collect();
    digits
        .chunks(2)
        .map(|pair| pair.iter().fold(0, |byte, digit| byte << 4 | digit))
        .collect()
}

/// `key: value` pairs of a map or property map.
pub(crate) fn entries(node: &SyntaxNode) -> Vec<(SyntaxToken, Option<SyntaxNode>)> {
    let mut out: Vec<(SyntaxToken, Option<SyntaxNode>)> = Vec::new();
    for element in node.children_with_tokens() {
        match element {
            SyntaxElement::Token(t) if is_name(t.kind()) => out.push((t, None)),
            SyntaxElement::Node(n) => {
                if let Some(last) = out.last_mut() {
                    last.1 = Some(n);
                }
            }
            SyntaxElement::Token(_) => {}
        }
    }
    out
}
