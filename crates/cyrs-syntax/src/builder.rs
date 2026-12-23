//! Replays parser events into a rowan green tree.
//!
//! `rowan::GreenNodeBuilder` interns small nodes and hashes whole subtrees
//! whenever its table grows, which is quadratic for deep trees. This builder
//! interns tokens only.

use rowan::{GreenNode, GreenToken, NodeOrToken};

use crate::SyntaxKind;
use crate::lexer::LexToken;
use crate::parser::Event;

/// Build the tree. Whitespace and comments go in front of the outermost node
/// that starts there, so a node begins and ends with a token of its own.
pub(crate) fn build(src: &str, tokens: &[LexToken], mut events: Vec<Event>) -> GreenNode {
    let mut out = Builder {
        src,
        rest: tokens,
        children: Vec::with_capacity(64),
        open: Vec::with_capacity(32),
        interned: vec![None; SyntaxKind::EOF as usize],
    };
    let mut parents: Vec<SyntaxKind> = Vec::new();
    for i in 0..events.len() {
        match std::mem::replace(&mut events[i], Event::Abandoned) {
            Event::Start {
                kind,
                forward_parent,
            } => {
                parents.push(kind);
                let (mut at, mut next) = (i, forward_parent);
                while next != 0 {
                    at += next as usize;
                    let Event::Start {
                        kind,
                        forward_parent,
                    } = std::mem::replace(&mut events[at], Event::Abandoned)
                    else {
                        unreachable!("a forward parent is always an open node");
                    };
                    parents.push(kind);
                    next = forward_parent;
                }
                if !out.open.is_empty() {
                    out.trivia();
                }
                let first = out.children.len();
                out.open
                    .extend(parents.drain(..).rev().map(|kind| (kind, first)));
            }
            Event::Token { kind } => {
                out.trivia();
                out.token(kind);
            }
            Event::Finish => {
                if out.open.len() == 1 {
                    out.trivia();
                }
                out.finish_node();
            }
            Event::Abandoned => {}
        }
    }
    match out.children.pop() {
        Some(NodeOrToken::Node(root)) => root,
        _ => unreachable!("the grammar produces one root"),
    }
}

struct Builder<'a> {
    src: &'a str,
    /// Tokens not placed yet.
    rest: &'a [LexToken],
    /// Finished children of all open nodes.
    children: Vec<NodeOrToken<GreenNode, GreenToken>>,
    /// Kind and first child of each open node.
    open: Vec<(SyntaxKind, usize)>,
    /// The last token of each kind; punctuation, keywords and single spaces
    /// repeat constantly.
    interned: Vec<Option<GreenToken>>,
}

impl Builder<'_> {
    fn trivia(&mut self) {
        while let Some(token) = self.rest.first().filter(|t| t.kind.is_trivia()) {
            self.token(token.kind);
        }
    }

    /// Place the next token as `kind`.
    fn token(&mut self, kind: SyntaxKind) {
        let (token, rest) = self.rest.split_first().expect("one token per event");
        self.rest = rest;
        let text = &self.src[token.range];
        let slot = &mut self.interned[kind as usize];
        let token = match slot {
            Some(token) if token.text() == text => token.clone(),
            _ => slot.insert(GreenToken::new(raw(kind), text)).clone(),
        };
        self.children.push(NodeOrToken::Token(token));
    }

    fn finish_node(&mut self) {
        let (kind, first) = self.open.pop().expect("events are balanced");
        let node = GreenNode::new(raw(kind), self.children.drain(first..));
        self.children.push(NodeOrToken::Node(node));
    }
}

fn raw(kind: SyntaxKind) -> rowan::SyntaxKind {
    rowan::SyntaxKind(kind as u16)
}
