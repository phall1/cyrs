//! Event-based recursive-descent parser core (spec 0001 §4.2).
//!
//! The grammar in [`crate::grammar`] drives a [`Parser`], which records
//! events; [`crate::builder`] turns events plus tokens into a green tree.
//! Parsing is total: any input yields a tree that prints back unchanged.
//!
//! # Contextual keywords
//!
//! A word that only one of the two languages reserves is lexed as a name
//! that remembers its keyword. [`Parser::current`] and [`Parser::at`] see
//! the keyword; [`Parser::at_name`] sees the name. Whichever way the
//! grammar consumes the token decides the kind recorded in the tree.

use rowan::GreenNode;
use text_size::TextSize;
use thiserror::Error;

use crate::lexer::{LexToken, Lexed, lex};
use crate::{SyntaxKind, SyntaxNode, builder};

/// Result of parsing one source text.
#[derive(Debug, Clone)]
pub struct Parse {
    green: GreenNode,
    errors: Vec<SyntaxError>,
}

impl Parse {
    /// Root of the syntax tree.
    #[must_use]
    pub fn syntax(&self) -> SyntaxNode {
        SyntaxNode::new_root(self.green.clone())
    }

    /// The green tree, for callers that share it across threads.
    #[must_use]
    pub fn green(&self) -> &GreenNode {
        &self.green
    }

    /// Syntax errors in source order.
    #[must_use]
    pub fn errors(&self) -> &[SyntaxError] {
        &self.errors
    }
}

/// Parse `src` into a lossless tree.
///
/// # Panics
///
/// Panics if `src` is 4 GiB or larger.
#[must_use]
pub fn parse(src: &str) -> Parse {
    let Lexed { tokens, mut errors } = lex(src);
    let mut parser = Parser::new(src, &tokens);
    crate::grammar::source_file(&mut parser);
    let Parser {
        events,
        errors: parse_errors,
        ..
    } = parser;
    errors.extend(parse_errors);
    errors.sort_by_key(|e| e.offset);
    Parse {
        green: builder::build(src, &tokens, events),
        errors,
    }
}

/// A syntax error with a stable numeric code (spec §10.2).
#[derive(Debug, Clone, Error)]
#[error("[E{code:04}] {message}")]
pub struct SyntaxError {
    /// Code in the `E0001`-`E0999` range.
    pub code: u16,
    /// Human-readable summary.
    pub message: String,
    /// Byte offset the error points at.
    pub offset: TextSize,
}

/// Parser output, replayed by the tree builder.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Event {
    /// Open a node. `forward_parent` is the distance to a later `Start`
    /// that must wrap this one; 0 means none.
    Start {
        kind: SyntaxKind,
        forward_parent: u32,
    },
    Finish,
    /// Consume one non-trivia token, recording it as `kind`.
    Token {
        kind: SyntaxKind,
    },
    Abandoned,
}

/// Set of token kinds.
#[derive(Copy, Clone, Debug)]
pub(crate) struct TokenSet([u64; Self::WORDS]);

impl TokenSet {
    const WORDS: usize = SyntaxKind::SOURCE_FILE as usize / 64;

    pub(crate) const fn new(kinds: &[SyntaxKind]) -> Self {
        let mut words = [0; Self::WORDS];
        let mut i = 0;
        while i < kinds.len() {
            let raw = kinds[i] as usize;
            words[raw / 64] |= 1 << (raw % 64);
            i += 1;
        }
        Self(words)
    }

    pub(crate) const fn contains(&self, kind: SyntaxKind) -> bool {
        let raw = kind as usize;
        raw / 64 < Self::WORDS && self.0[raw / 64] & (1 << (raw % 64)) != 0
    }
}

/// Nesting allowed before the parser stops descending, so hostile input
/// cannot overflow the stack.
const MAX_DEPTH: u32 = 256;

pub(crate) struct Parser<'a> {
    src: &'a str,
    /// Non-trivia tokens.
    tokens: Vec<LexToken>,
    pos: usize,
    events: Vec<Event>,
    errors: Vec<SyntaxError>,
    /// Token index of the last reported error.
    error_pos: Option<usize>,
    depth: u32,
    /// `|` ends the current construct instead of continuing it.
    pub(crate) no_pipe: bool,
    /// `{` starts a block instead of a map projection.
    pub(crate) no_brace: bool,
    /// `IN` ends the current construct instead of testing membership.
    pub(crate) no_in: bool,
    /// Inside `FROM`, where a comma may start another graph source.
    pub(crate) in_from: bool,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str, tokens: &[LexToken]) -> Self {
        let tokens: Vec<_> = tokens
            .iter()
            .filter(|t| !t.kind.is_trivia())
            .copied()
            .collect();
        Self {
            src,
            pos: 0,
            events: Vec::with_capacity(tokens.len() * 4),
            tokens,
            errors: Vec::new(),
            error_pos: None,
            depth: 0,
            no_pipe: false,
            no_brace: false,
            no_in: false,
            in_from: false,
        }
    }

    // --- Looking ------------------------------------------------------

    /// Current token, keywords resolved.
    pub(crate) fn current(&self) -> SyntaxKind {
        self.nth(0)
    }

    /// `n`-th token ahead, keywords resolved.
    pub(crate) fn nth(&self, n: usize) -> SyntaxKind {
        self.tokens
            .get(self.pos + n)
            .map_or(SyntaxKind::EOF, |t| t.keyword)
    }

    pub(crate) fn at(&self, kind: SyntaxKind) -> bool {
        self.current() == kind
    }

    pub(crate) fn at_ts(&self, set: &TokenSet) -> bool {
        set.contains(self.current())
    }

    pub(crate) fn at_end(&self) -> bool {
        self.pos >= self.tokens.len()
    }

    /// `n`-th token ahead can be a Cypher variable name.
    pub(crate) fn nth_name(&self, n: usize) -> bool {
        self.tokens
            .get(self.pos + n)
            .is_some_and(|t| matches!(t.kind, SyntaxKind::IDENT | SyntaxKind::QUOTED_IDENT))
    }

    pub(crate) fn at_name(&self) -> bool {
        self.nth_name(0)
    }

    /// A name that GQL does not reserve. Used where a name may follow
    /// another operand directly, so that `USE $$g FINISH` works.
    pub(crate) fn nth_free_name(&self, n: usize) -> bool {
        self.nth_name(n)
            && !self.tokens[self.pos + n].gql_reserved
            && !matches!(
                self.nth(n),
                SyntaxKind::MERGE_KW
                    | SyntaxKind::UNWIND_KW
                    | SyntaxKind::ON_KW
                    | SyntaxKind::STARTS_KW
                    | SyntaxKind::ENDS_KW
                    | SyntaxKind::CONTAINS_KW
                    | SyntaxKind::DIV_KW
            )
    }

    /// `n`-th token ahead is `"..."`, which GQL also reads as a name.
    pub(crate) fn nth_double_quoted(&self, n: usize) -> bool {
        self.tokens.get(self.pos + n).is_some_and(|t| {
            t.kind == SyntaxKind::STRING_LITERAL
                && self.src[t.range].trim_start_matches('@').starts_with('"')
        })
    }

    /// At a name, or at a double-quoted GQL identifier.
    pub(crate) fn at_identifier(&self) -> bool {
        self.at_name() || self.nth_double_quoted(0)
    }

    /// At something usable as a label, type or property key: reserved words
    /// are fine there.
    pub(crate) fn at_key(&self) -> bool {
        self.at_identifier() || self.current().is_keyword()
    }

    /// No trivia between the current token and the next.
    pub(crate) fn joined(&self) -> bool {
        match self.tokens.get(self.pos..self.pos + 2) {
            Some([a, b]) => a.range.end() == b.range.start(),
            _ => false,
        }
    }

    /// Text of the current token.
    pub(crate) fn text(&self) -> &'a str {
        self.tokens.get(self.pos).map_or("", |t| &self.src[t.range])
    }

    /// Index just past the bracket that closes the one `n` tokens ahead.
    pub(crate) fn after_group(&self, n: usize) -> Option<usize> {
        let mut depth = 0usize;
        for i in n.. {
            match self.nth(i) {
                SyntaxKind::L_PAREN | SyntaxKind::L_BRACK | SyntaxKind::L_BRACE => depth += 1,
                SyntaxKind::R_PAREN | SyntaxKind::R_BRACK | SyntaxKind::R_BRACE => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i + 1);
                    }
                }
                SyntaxKind::EOF => return None,
                _ => {}
            }
        }
        None
    }

    // --- Consuming ----------------------------------------------------

    /// Consume the current token as `kind`, which it must be.
    pub(crate) fn bump(&mut self, kind: SyntaxKind) {
        debug_assert!(self.at(kind), "at {:?}, not {kind:?}", self.current());
        self.push_token(kind);
    }

    /// Consume the current token as it was lexed: a contextual keyword
    /// becomes a name.
    pub(crate) fn bump_any(&mut self) {
        if let Some(token) = self.tokens.get(self.pos) {
            self.push_token(token.kind);
        }
    }

    /// Consume the current token as the keyword it spells.
    pub(crate) fn bump_keyword(&mut self) {
        self.push_token(self.current());
    }

    fn push_token(&mut self, kind: SyntaxKind) {
        self.events.push(Event::Token { kind });
        self.pos += 1;
    }

    pub(crate) fn eat(&mut self, kind: SyntaxKind) -> bool {
        let hit = self.at(kind);
        if hit {
            self.push_token(kind);
        }
        hit
    }

    /// Consume `kind` or report `code`.
    pub(crate) fn expect(&mut self, kind: SyntaxKind, code: u16, message: &str) -> bool {
        let hit = self.eat(kind);
        if !hit {
            self.error(code, message);
        }
        hit
    }

    /// Consume an identifier into a `NAME` node or report `code`.
    pub(crate) fn name(&mut self, code: u16, message: &str) {
        let m = self.start();
        if self.at_identifier() {
            self.bump_any();
        } else {
            self.error(code, message);
        }
        m.complete(self, SyntaxKind::NAME);
    }

    /// Consume a key token (see [`Self::at_key`]) or report `code`.
    pub(crate) fn key(&mut self, code: u16, message: &str) -> bool {
        let hit = self.at_key();
        if hit {
            self.bump_any();
        } else {
            self.error(code, message);
        }
        hit
    }

    /// `item (',' item)*`.
    pub(crate) fn comma_list(&mut self, mut item: impl FnMut(&mut Self)) {
        item(self);
        while self.eat(SyntaxKind::COMMA) {
            item(self);
        }
    }

    // --- Errors -------------------------------------------------------

    /// Report an error at the current token. Only the first error at a
    /// position is kept; the rest are consequences of it.
    pub(crate) fn error(&mut self, code: u16, message: impl Into<String>) {
        if self.error_pos == Some(self.pos) {
            return;
        }
        self.error_pos = Some(self.pos);
        let offset = match (self.tokens.get(self.pos), self.tokens.last()) {
            (Some(token), _) => token.range.start(),
            (None, Some(last)) => last.range.end(),
            (None, None) => TextSize::new(0),
        };
        self.errors.push(SyntaxError {
            code,
            message: message.into(),
            offset,
        });
    }

    /// Wrap tokens in an `ERROR` node up to a clause boundary.
    pub(crate) fn recover(&mut self) {
        if self.at_end() || self.at_ts(&RECOVERY_STOP) {
            return;
        }
        let m = self.start();
        while !self.at_end() && !self.at_ts(&RECOVERY_STOP) {
            self.bump_any();
        }
        m.complete(self, SyntaxKind::ERROR);
    }

    // --- Structure ----------------------------------------------------

    /// Run `f` one level deeper, or report and return `None` at the limit.
    pub(crate) fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> Option<T> {
        if self.depth >= MAX_DEPTH {
            self.error(
                syntax_codes::EXPR_NESTING_LIMIT,
                "nesting exceeds the parser limit",
            );
            return None;
        }
        self.depth += 1;
        let out = f(self);
        self.depth -= 1;
        Some(out)
    }

    /// Run `f` inside brackets, where `|` and `{` have their usual meaning.
    pub(crate) fn bracketed<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let saved = (self.no_pipe, self.no_brace, self.no_in, self.in_from);
        (self.no_pipe, self.no_brace, self.no_in, self.in_from) = (false, false, false, false);
        let out = f(self);
        (self.no_pipe, self.no_brace, self.no_in, self.in_from) = saved;
        out
    }

    pub(crate) fn start(&mut self) -> Marker {
        let pos = u32::try_from(self.events.len()).expect("event count fits u32");
        self.events.push(Event::Start {
            kind: SyntaxKind::ERROR,
            forward_parent: 0,
        });
        Marker { pos }
    }

    pub(crate) fn position(&self) -> usize {
        self.pos
    }
}

/// Where error recovery stops skipping.
const RECOVERY_STOP: TokenSet = TokenSet::new(&[
    SyntaxKind::MATCH_KW,
    SyntaxKind::OPTIONAL_KW,
    SyntaxKind::WHERE_KW,
    SyntaxKind::WITH_KW,
    SyntaxKind::RETURN_KW,
    SyntaxKind::CREATE_KW,
    SyntaxKind::INSERT_KW,
    SyntaxKind::FILTER_KW,
    SyntaxKind::MERGE_KW,
    SyntaxKind::SET_KW,
    SyntaxKind::REMOVE_KW,
    SyntaxKind::DELETE_KW,
    SyntaxKind::DETACH_KW,
    SyntaxKind::UNWIND_KW,
    SyntaxKind::CALL_KW,
    SyntaxKind::UNION_KW,
    SyntaxKind::SEMI,
    SyntaxKind::NEXT_KW,
    SyntaxKind::SESSION_KW,
]);

/// An open node; must be completed or abandoned.
#[must_use = "a marker must be completed or abandoned"]
pub(crate) struct Marker {
    pos: u32,
}

impl Marker {
    pub(crate) fn complete(self, p: &mut Parser<'_>, kind: SyntaxKind) -> CompletedMarker {
        if let Event::Start { kind: slot, .. } = &mut p.events[self.pos as usize] {
            *slot = kind;
        }
        p.events.push(Event::Finish);
        CompletedMarker { pos: self.pos }
    }

    /// Drop the node; its children join the parent.
    pub(crate) fn abandon(self, p: &mut Parser<'_>) {
        p.events[self.pos as usize] = Event::Abandoned;
    }
}

/// A finished node that can still be wrapped.
#[derive(Debug, Copy, Clone)]
pub(crate) struct CompletedMarker {
    pos: u32,
}

impl CompletedMarker {
    /// Open a node that contains this one.
    pub(crate) fn precede(self, p: &mut Parser<'_>) -> Marker {
        let outer = p.start();
        if let Event::Start { forward_parent, .. } = &mut p.events[self.pos as usize] {
            *forward_parent = outer.pos - self.pos;
        }
        outer
    }
}

/// Codes emitted by the lexer and parser. Registered in `cyrs-diag`.
pub(crate) mod syntax_codes {
    pub(crate) const UNEXPECTED_TOKEN: u16 = 2;
    pub(crate) const UNCLOSED_STRING: u16 = 4;
    pub(crate) const UNCLOSED_BLOCK_COMMENT: u16 = 5;
    pub(crate) const INVALID_NUMERIC_LITERAL: u16 = 6;
    pub(crate) const EXPECTED_STATEMENT: u16 = 7;
    pub(crate) const EXPECTED_SEMICOLON_OR_EOF: u16 = 8;
    pub(crate) const EXPECTED_LPAREN_NODE: u16 = 9;
    pub(crate) const EXPECTED_NODE_AFTER_REL: u16 = 10;
    pub(crate) const EXPECTED_RPAREN_NODE: u16 = 11;
    pub(crate) const EXPECTED_DASH_OR_ARROW: u16 = 14;
    pub(crate) const EXPECTED_RBRACK_REL: u16 = 15;
    pub(crate) const EXPECTED_LABEL: u16 = 16;
    pub(crate) const EXPECTED_REL_TYPE: u16 = 17;
    pub(crate) const EXPECTED_RBRACE_PROP: u16 = 18;
    pub(crate) const EXPECTED_PROP_KEY: u16 = 19;
    pub(crate) const EXPECTED_COLON_PROP: u16 = 20;
    pub(crate) const EXPECTED_PROP_VALUE: u16 = 21;
    pub(crate) const EXPECTED_IDENT: u16 = 22;
    pub(crate) const EXPR_NESTING_LIMIT: u16 = 23;
    pub(crate) const EXPECTED_UNARY_OPERAND: u16 = 24;
    pub(crate) const EXPECTED_NULL_AFTER_IS: u16 = 25;
    pub(crate) const EXPECTED_BINOP_RHS: u16 = 26;
    pub(crate) const EXPECTED_EXPR_IN_PARENS: u16 = 27;
    pub(crate) const EXPECTED_RPAREN_EXPR: u16 = 28;
    pub(crate) const EXPECTED_WITH_AFTER_STARTS: u16 = 29;
    pub(crate) const EXPECTED_WITH_AFTER_ENDS: u16 = 30;
    pub(crate) const EXPECTED_PROP_KEY_AFTER_DOT: u16 = 31;
    pub(crate) const EXPECTED_INDEX_EXPR: u16 = 32;
    pub(crate) const EXPECTED_RBRACK_INDEX: u16 = 33;
    pub(crate) const EXPECTED_RPAREN_CALL: u16 = 34;
    pub(crate) const EXPECTED_CALL_ARG: u16 = 35;
    pub(crate) const EXPECTED_RETURN_EXPR: u16 = 36;
    pub(crate) const EXPECTED_IDENT_AFTER_AS: u16 = 37;
    pub(crate) const EXPECTED_BY_AFTER_ORDER: u16 = 38;
    pub(crate) const EXPECTED_ORDERBY_EXPR: u16 = 39;
    pub(crate) const EXPECTED_SKIP_EXPR: u16 = 40;
    pub(crate) const EXPECTED_LIMIT_EXPR: u16 = 41;
    pub(crate) const EXPECTED_MATCH_OR_CALL_AFTER_OPTIONAL: u16 = 42;
    pub(crate) const EXPECTED_WHERE_EXPR: u16 = 43;
    pub(crate) const EXPECTED_CLAUSE: u16 = 45;
    pub(crate) const INVALID_ESCAPE: u16 = 46;
    pub(crate) const EXPECTED_LIST_ELEM: u16 = 47;
    pub(crate) const EXPECTED_RBRACK_LIST: u16 = 48;
    pub(crate) const EXPECTED_MAP_KEY: u16 = 49;
    pub(crate) const EXPECTED_COLON_MAP: u16 = 50;
    pub(crate) const EXPECTED_MAP_VALUE: u16 = 51;
    pub(crate) const EXPECTED_RBRACE_MAP: u16 = 52;
    pub(crate) const EXPECTED_UNWIND_EXPR: u16 = 53;
    pub(crate) const EXPECTED_AS_UNWIND: u16 = 54;
    pub(crate) const EXPECTED_CREATE_PATTERN: u16 = 55;
    pub(crate) const EXPECTED_MERGE_PATTERN: u16 = 56;
    pub(crate) const EXPECTED_SET_ITEM: u16 = 57;
    pub(crate) const EXPECTED_REMOVE_ITEM: u16 = 58;
    pub(crate) const EXPECTED_DELETE_EXPR: u16 = 59;
    pub(crate) const EXPECTED_DELETE_AFTER_DETACH: u16 = 60;
    pub(crate) const EXPECTED_ON_ACTION: u16 = 61;
    pub(crate) const UNCLOSED_INDEX_BRACKET: u16 = 64;
    pub(crate) const EXPECTED_IN_LIST_PREDICATE: u16 = 66;
    pub(crate) const EXPECTED_RPAREN_LIST_PREDICATE: u16 = 67;
    pub(crate) const EXPECTED_PIPE_OR_RBRACK_LIST_COMP: u16 = 69;
    pub(crate) const EXPECTED_THEN_CASE: u16 = 70;
    pub(crate) const EXPECTED_END_CASE: u16 = 71;
    pub(crate) const EXPECTED_RPAREN_EXISTS: u16 = 72;
    pub(crate) const EXPECTED_PROCEDURE_NAME: u16 = 73;
    pub(crate) const EXPECTED_RPAREN_CALL_ARGS: u16 = 74;
    pub(crate) const EXPECTED_YIELD_ITEM: u16 = 75;
    pub(crate) const EXPECTED_RPAREN_SHORTEST_PATH: u16 = 77;
    pub(crate) const EXPECTED_RBRACE_MAP_PROJECTION: u16 = 78;
    pub(crate) const EXPECTED_PROP_OR_STAR_AFTER_DOT_IN_PROJECTION: u16 = 79;
    pub(crate) const EXPECTED_COLON_MAP_PROJECTION: u16 = 80;
    pub(crate) const EXPECTED_VALUE_MAP_PROJECTION: u16 = 81;
    pub(crate) const EXPECTED_MAP_PROJECTION_ITEM: u16 = 82;
    pub(crate) const EXPECTED_INSERT_PATTERN: u16 = 83;
    pub(crate) const EXPECTED_FILTER_EXPR: u16 = 84;
    pub(crate) const EXPECTED_EXCLUDE_ITEM: u16 = 86;
    pub(crate) const EXPECTED_TYPE_AFTER_TYPED: u16 = 88;
    pub(crate) const EXPECTED_TYPE_AFTER_DOUBLE_COLON: u16 = 89;
    pub(crate) const EXPECTED_ELEMENTS_OR_EDGES: u16 = 90;
    pub(crate) const EXPECTED_SET_AFTER_SESSION: u16 = 91;
    pub(crate) const EXPECTED_SESSION_SET_TARGET: u16 = 92;
    pub(crate) const EXPECTED_ZONE_AFTER_TIME: u16 = 94;
    pub(crate) const EXPECTED_TIME_ZONE_LITERAL: u16 = 95;
    pub(crate) const EXPECTED_PARAM_IN_SESSION_VALUE: u16 = 96;
    pub(crate) const EXPECTED_SESSION_VALUE_EXPR: u16 = 98;
    pub(crate) const EXPECTED_BY_AFTER_GROUP: u16 = 99;
    pub(crate) const EXPECTED_GROUPBY_EXPR: u16 = 100;
    pub(crate) const EXPECTED_FIRST_OR_LAST_AFTER_NULLS: u16 = 104;
    pub(crate) const EXPECTED_OFFSET_EXPR: u16 = 105;
    pub(crate) const EXPECTED_LABEL_AFTER_BANG: u16 = 101;
    pub(crate) const EXPECTED_RPAREN_LABEL: u16 = 102;
    pub(crate) const EXPECTED_PIPE_PATTERN_COMP: u16 = 106;
    pub(crate) const EXPECTED_LABEL_EXPR: u16 = 103;
    pub(crate) const EXPECTED_RBRACE_BLOCK: u16 = 107;
    pub(crate) const EXPECTED_BLOCK: u16 = 108;
    pub(crate) const EXPECTED_OBJECT_REF: u16 = 109;
    pub(crate) const EXPECTED_EQ_BINDING: u16 = 110;
    pub(crate) const EXPECTED_IN_FOR: u16 = 111;
    pub(crate) const EXPECTED_SELECT_SOURCE: u16 = 112;
    pub(crate) const EXPECTED_PATH_PATTERN: u16 = 113;
    pub(crate) const EXPECTED_QUANTIFIER: u16 = 114;
    pub(crate) const EXPECTED_SIMPLIFIED_PATH: u16 = 115;
    pub(crate) const EXPECTED_TYPE: u16 = 116;
    pub(crate) const EXPECTED_PREDICATE: u16 = 117;
    pub(crate) const EXPECTED_SESSION_COMMAND: u16 = 118;
    pub(crate) const EXPECTED_TRANSACTION: u16 = 119;
    pub(crate) const EXPECTED_CATALOG_OBJECT: u16 = 120;
}

#[cfg(test)]
mod tests {
    use super::parse;
    use crate::SyntaxKind;
    use proptest::prelude::*;

    #[test]
    fn trees_print_back_unchanged() {
        for src in [
            "",
            "MATCH (n) RETURN n",
            "// leading\nMATCH (n) /* inline */ RETURN n // end\n",
        ] {
            let parsed = parse(src);
            assert_eq!(parsed.syntax().to_string(), src);
            assert_eq!(parsed.syntax().kind(), SyntaxKind::SOURCE_FILE);
        }
    }

    #[test]
    fn deep_nesting_is_an_error_not_a_crash() {
        for open in ["(", "[", "{a:", "NOT ", "- ", "CALL {", "MATCH (("] {
            let src = format!("RETURN {}", open.repeat(20_000));
            let codes: Vec<_> = parse(&src).errors().iter().map(|e| e.code).collect();
            assert!(!codes.is_empty(), "{open}");
        }
    }

    proptest! {
        #[test]
        fn lossless_on_arbitrary_text(src in "(?s).*") {
            prop_assert_eq!(parse(&src).syntax().to_string(), src);
        }
    }
}
