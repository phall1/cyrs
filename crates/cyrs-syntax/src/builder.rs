//! Replays parser events into a rowan green tree.

use rowan::{GreenNode, GreenNodeBuilder};

use crate::SyntaxKind;
use crate::lexer::LexToken;
use crate::parser::Event;

/// Build the tree. Trivia is attached in front of the token it precedes;
/// trailing trivia goes to the root.
pub(crate) fn build(src: &str, tokens: &[LexToken], mut events: Vec<Event>) -> GreenNode {
    let mut out = GreenNodeBuilder::new();
    let mut rest = tokens.iter().peekable();
    let mut parents: Vec<SyntaxKind> = Vec::new();
    let last = events.len().saturating_sub(1);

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
                for kind in parents.drain(..).rev() {
                    out.start_node(raw(kind));
                }
            }
            Event::Token { kind } => {
                while let Some(trivia) = rest.next_if(|t| t.kind.is_trivia()) {
                    out.token(raw(trivia.kind), &src[trivia.range]);
                }
                let token = rest.next().expect("one token per Token event");
                out.token(raw(kind), &src[token.range]);
            }
            Event::Finish => {
                if i == last {
                    for token in rest.by_ref() {
                        out.token(raw(token.kind), &src[token.range]);
                    }
                }
                out.finish_node();
            }
            Event::Abandoned => {}
        }
    }
    out.finish()
}

fn raw(kind: SyntaxKind) -> rowan::SyntaxKind {
    rowan::SyntaxKind(kind as u16)
}
