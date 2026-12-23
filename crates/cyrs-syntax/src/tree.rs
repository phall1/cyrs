//! Reading a tree from the top.
//!
//! A [`SyntaxNode`](crate::SyntaxNode) knows its parent, for which each one is
//! an allocation. These know only what is below them, and are free to copy.

use rowan::{GreenNodeData, GreenTokenData, Language as _, NodeOrToken};
use text_size::{TextRange, TextSize};

use crate::{Lang, SyntaxKind};

/// A node of a [`Parse`](crate::Parse).
#[derive(Debug, Clone, Copy)]
pub struct Node<'t> {
    green: &'t GreenNodeData,
    start: TextSize,
}

/// A token of a [`Parse`](crate::Parse).
#[derive(Debug, Clone, Copy)]
pub struct Token<'t> {
    green: &'t GreenTokenData,
    start: TextSize,
}

/// A node or a token.
pub type Element<'t> = NodeOrToken<Node<'t>, Token<'t>>;

impl<'t> Node<'t> {
    pub(crate) fn root(green: &'t GreenNodeData) -> Self {
        let start = TextSize::new(0);
        Self { green, start }
    }

    /// What the node is.
    #[must_use]
    pub fn kind(&self) -> SyntaxKind {
        Lang::kind_from_raw(self.green.kind())
    }

    /// Where it is, with the trivia in it.
    #[must_use]
    pub fn text_range(&self) -> TextRange {
        TextRange::at(self.start, self.green.text_len())
    }

    /// Its text.
    #[must_use]
    pub fn text(&self) -> String {
        self.green.to_string()
    }

    /// The nodes and tokens directly below.
    pub fn elements(&self) -> impl Iterator<Item = Element<'t>> + use<'t> {
        let mut next = self.start;
        self.green.children().map(move |child| {
            let start = next;
            match child {
                NodeOrToken::Node(green) => {
                    next += green.text_len();
                    NodeOrToken::Node(Node { green, start })
                }
                NodeOrToken::Token(green) => {
                    next += green.text_len();
                    NodeOrToken::Token(Token { green, start })
                }
            }
        })
    }

    /// The nodes directly below.
    pub fn children(&self) -> impl Iterator<Item = Self> + use<'t> {
        self.elements().filter_map(NodeOrToken::into_node)
    }

    /// The tokens directly below, trivia too.
    pub fn tokens(&self) -> impl Iterator<Item = Token<'t>> + use<'t> {
        self.elements().filter_map(NodeOrToken::into_token)
    }

    /// The node and all below it, in source order.
    pub fn descendants(&self) -> impl Iterator<Item = Self> + use<'t> {
        let mut waiting = vec![*self];
        std::iter::from_fn(move || {
            let node = waiting.pop()?;
            let first = waiting.len();
            waiting.extend(node.children());
            waiting[first..].reverse();
            Some(node)
        })
    }
}

impl<'t> Token<'t> {
    /// What the token is.
    #[must_use]
    pub fn kind(&self) -> SyntaxKind {
        Lang::kind_from_raw(self.green.kind())
    }

    /// Where it is.
    #[must_use]
    pub fn text_range(&self) -> TextRange {
        TextRange::at(self.start, self.green.text_len())
    }

    /// Its text.
    #[must_use]
    pub fn text(&self) -> &'t str {
        self.green.text()
    }
}
