//! Lexer and parser for GQL and Cypher (spec 0001 §4).
//!
//! [`parse`] gives a lossless [`rowan`] tree for any input: printing it gives
//! back the text, and what is wrong is in [`Parse::errors`]. [`SyntaxKind`]
//! names what a tree can contain.
//!
//! ```
//! let parsed = cyrs_syntax::parse("MATCH (n RETURN n");
//! assert_eq!(parsed.syntax().text(), "MATCH (n RETURN n");
//! assert_eq!(parsed.errors()[0].code, 11);
//! ```
//!
//! [`SyntaxError::code`] is the number of a `cyrs_diag::DiagCode`, which
//! implements `From<&SyntaxError>`. This crate is below `cyrs-diag` and cannot
//! name it.

#![forbid(unsafe_code)]

mod builder;
mod edit;
mod grammar;
mod kind;
mod lexer;
mod line_index;
mod parser;
mod range_ext;
mod tree;

pub use edit::TextEdit;
pub use kind::{KEYWORDS, KeywordClass, SyntaxKind, is_gql_reserved, keyword};
pub use lexer::{LexToken, Lexed, lex};
pub use line_index::{LineCol, LineIndex, WideLineCol};
pub use parser::{Parse, Step, SyntaxError, parse};
pub use range_ext::TextRangeExt;
pub use rowan::{NodeOrToken, WalkEvent};
pub use tree::{Element, Node, Token};

use rowan::Language;

/// Language marker for the Cypher rowan tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Lang {}

impl Language for Lang {
    type Kind = SyntaxKind;

    #[inline]
    fn kind_from_raw(raw: rowan::SyntaxKind) -> SyntaxKind {
        SyntaxKind::from_u16(raw.0).expect("SyntaxKind round-trip: invalid raw kind")
    }

    #[inline]
    fn kind_to_raw(kind: SyntaxKind) -> rowan::SyntaxKind {
        rowan::SyntaxKind(kind as u16)
    }
}

/// Cypher-flavoured alias for `rowan::SyntaxNode` — a typed handle on
/// a node in the CST.
pub type SyntaxNode = rowan::SyntaxNode<Lang>;
/// Cypher-flavoured alias for `rowan::SyntaxToken` — a leaf token in
/// the CST.
pub type SyntaxToken = rowan::SyntaxToken<Lang>;
/// Cypher-flavoured alias for `rowan::SyntaxElement` — a sum of
/// `SyntaxNode | SyntaxToken` used when walking a tree.
pub type SyntaxElement = rowan::SyntaxElement<Lang>;
/// Cypher-flavoured alias for `rowan::SyntaxNodeChildren` — a node's
/// immediate child iterator.
pub type SyntaxNodeChildren = rowan::SyntaxNodeChildren<Lang>;
/// Cypher-flavoured alias for `rowan::api::PreorderWithTokens` — a
/// pre-order walk that visits both nodes and tokens.
pub type PreorderWithTokens = rowan::api::PreorderWithTokens<Lang>;

/// Byte offset range in the source text. Re-exported from `text-size` for
/// convenience so downstream crates can depend only on `cyrs-syntax`.
pub use text_size::{TextLen, TextRange, TextSize};
