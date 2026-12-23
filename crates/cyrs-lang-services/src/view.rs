//! What an editor draws over the text: colours, folds and inline types.

use cyrs_db::{DatabaseSnapshot, FileId};
use cyrs_hir::{VarKind, is_name};
use cyrs_sema::Type;
use cyrs_syntax::{NodeOrToken, SyntaxKind as K, SyntaxNode, SyntaxToken, TextRange, TextSize};

use crate::symbol::{SymbolKind, symbol};
use crate::tokens_in;

/// What a token is, for colouring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
#[non_exhaustive]
pub enum TokenKind {
    Keyword,
    Operator,
    String,
    Number,
    Comment,
    Variable,
    Parameter,
    Label,
    RelationshipType,
    Function,
    Property,
}

/// The tokens that touch `range`, in order.
#[must_use]
pub fn highlight(
    db: &DatabaseSnapshot,
    file: FileId,
    range: TextRange,
) -> Vec<(TextRange, TokenKind)> {
    let (Ok(parse), Ok(program)) = (db.parse_cst(file), db.program(file)) else {
        return Vec::new();
    };
    let kind = |token: &SyntaxToken| match token.kind() {
        K::LINE_COMMENT | K::BLOCK_COMMENT => Some(TokenKind::Comment),
        K::WHITESPACE => None,
        K::INT_LITERAL | K::FLOAT_LITERAL => Some(TokenKind::Number),
        k if k.is_punct() => Some(TokenKind::Operator),
        k => match symbol(&program, token).map(|s| s.kind) {
            Some(SymbolKind::Label) => Some(TokenKind::Label),
            Some(SymbolKind::RelationshipType) => Some(TokenKind::RelationshipType),
            Some(SymbolKind::Parameter) => Some(TokenKind::Parameter),
            Some(SymbolKind::Variable) => Some(TokenKind::Variable),
            None if is_function_name(token) => Some(TokenKind::Function),
            None if is_property_name(token) => Some(TokenKind::Property),
            None if k.is_keyword() => Some(TokenKind::Keyword),
            None if k.is_literal() => Some(TokenKind::String),
            None if is_name(k) => Some(TokenKind::Variable),
            None => None,
        },
    };
    tokens_in(range, &parse.syntax())
        .filter_map(|token| Some((token.text_range(), kind(&token)?)))
        .collect()
}

/// Whether a name is (part of) that of the function or procedure called.
pub(crate) fn is_function_name(token: &SyntaxToken) -> bool {
    let inside = |node: &SyntaxNode| matches!(node.kind(), K::VAR_EXPR | K::PROP_ACCESS_EXPR);
    let node = token.parent_ancestors().find(|node| !inside(node));
    let Some(node) = node.filter(|_| is_name(token.kind())) else {
        return false;
    };
    let mut tokens = node
        .children_with_tokens()
        .filter_map(NodeOrToken::into_token);
    let paren = tokens.find(|t| t.kind() == K::L_PAREN);
    match node.kind() {
        K::PROCEDURE_NAME => true,
        K::FUNCTION_CALL => {
            paren.is_some_and(|p| token.text_range().end() <= p.text_range().start())
        }
        _ => false,
    }
}

/// Whether a name follows a `.` or is a key of a map.
fn is_property_name(token: &SyntaxToken) -> bool {
    let Some(parent) = token.parent().filter(|_| is_name(token.kind())) else {
        return false;
    };
    let first = || {
        parent
            .children_with_tokens()
            .find_map(NodeOrToken::into_token)
    };
    match parent.kind() {
        K::PROP_ACCESS_EXPR | K::SET_ITEM | K::REMOVE_ITEM => {
            crate::previous(token).is_some_and(|t| t.kind() == K::DOT)
        }
        K::PROPERTY_MAP | K::MAP_LITERAL | K::PROPERTY_TYPE_DECL => true,
        K::MAP_PROJECTION_ITEM => first().is_some_and(|t| t.kind() == K::DOT || t == *token),
        _ => false,
    }
}

/// The ranges worth folding: comments (`true`) and syntax. Those on a single
/// line are included; the caller knows how it counts lines.
#[must_use]
pub fn folding_ranges(db: &DatabaseSnapshot, file: FileId) -> Vec<(TextRange, bool)> {
    let Ok(parse) = db.parse_cst(file) else {
        return Vec::new();
    };
    let range = |element: cyrs_syntax::SyntaxElement| match element {
        NodeOrToken::Node(node) => Some((node.text_range(), false)),
        NodeOrToken::Token(token) => {
            (token.kind() == K::BLOCK_COMMENT).then(|| (token.text_range(), true))
        }
    };
    let elements = parse.syntax().descendants_with_tokens();
    elements.skip(1).filter_map(range).collect()
}

/// The type of each variable introduced in `range` that is not obvious from
/// its syntax, and the offset to show it at.
#[must_use]
pub fn type_hints(
    db: &DatabaseSnapshot,
    file: FileId,
    range: TextRange,
) -> Vec<(TextSize, String)> {
    let (Ok(program), Ok(analysis)) = (db.program(file), db.analysis(file)) else {
        return Vec::new();
    };
    let typed = program.vars.iter().zip(&analysis.types);
    let mut hints: Vec<_> = typed
        .filter(|(var, _)| var.kind == VarKind::Value && !var.name.is_empty())
        .filter(|(_, ty)| !matches!(ty, Type::Any | Type::Null))
        // A column without an alias is named after its text.
        .filter(|(var, _)| program.refs.iter().any(|r| r.is_def && r.span == var.def))
        .filter(|(var, _)| range.intersect(var.def).is_some())
        .map(|(var, ty)| (var.def.end(), ty.to_string()))
        .collect();
    hints.sort_by_key(|(at, _)| *at);
    hints
}
