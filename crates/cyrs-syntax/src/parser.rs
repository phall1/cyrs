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

use std::cell::{OnceCell, RefCell};

use rowan::{GreenNode, Language as _, NodeOrToken};
use text_size::{TextRange, TextSize};
use thiserror::Error;

use crate::lexer::{LexToken, Lexed, lex};
use crate::{Lang, Node, SyntaxKind, SyntaxNode, builder};

/// Result of parsing one source text.
#[derive(Debug, Clone)]
pub struct Parse {
    green: GreenNode,
    trivia: Vec<TextRange>,
    errors: Vec<SyntaxError>,
}

impl Parse {
    /// Root of the syntax tree.
    #[must_use]
    pub fn syntax(&self) -> SyntaxNode {
        SyntaxNode::new_root(self.green.clone())
    }

    /// The same to be read from the top, which is much cheaper.
    #[must_use]
    pub fn root(&self) -> Node<'_> {
        Node::root(&self.green)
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

    /// Runs of whitespace and comments, in source order.
    #[must_use]
    pub fn trivia(&self) -> &[TextRange] {
        &self.trivia
    }

    /// Visits the tree in source order. Cheaper than a cursor, which is an
    /// allocation for each node and token.
    pub fn walk(&self, mut visit: impl FnMut(Step)) {
        let kind = Lang::kind_from_raw;
        visit(Step::Enter(kind(self.green.kind())));
        let mut open = vec![self.green.children()];
        let mut at = TextSize::new(0);
        while let Some(children) = open.last_mut() {
            match children.next() {
                Some(NodeOrToken::Node(node)) => {
                    visit(Step::Enter(kind(node.kind())));
                    open.push(node.children());
                }
                Some(NodeOrToken::Token(token)) => {
                    let range = TextRange::at(at, token.text_len());
                    at = range.end();
                    visit(Step::Token(kind(token.kind()), range));
                }
                None => {
                    visit(Step::Leave);
                    open.pop();
                }
            }
        }
    }
}

/// One step of [`Parse::walk`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// A node begins.
    Enter(SyntaxKind),
    /// A token, which can be trivia.
    Token(SyntaxKind, TextRange),
    /// The last node that began ends.
    Leave,
}

/// Runs of trivia among the tokens of a text.
fn trivia(tokens: &[LexToken]) -> Vec<TextRange> {
    let mut out: Vec<TextRange> = Vec::with_capacity(tokens.len() / 2);
    for token in tokens.iter().filter(|token| token.kind.is_trivia()) {
        match out.last_mut() {
            Some(last) if last.end() == token.range.start() => *last = last.cover(token.range),
            _ => out.push(token.range),
        }
    }
    out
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
        trivia: trivia(&tokens),
        errors,
    }
}

/// A syntax error with a stable numeric code (spec §10.2).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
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

/// Recursion allowed in the grammar. With [`MAX_HEIGHT`] it keeps hostile
/// input from overflowing the stack here and in whatever walks the tree.
const MAX_DEPTH: u32 = 128;

/// Height allowed for a tree that grows without recursion, as `1 + 1 + …`
/// does: 500 links, or 10,000 of `AND` and `OR`, which lowering balances.
const MAX_HEIGHT: u32 = 10_000;
const NODE_HEIGHT: u32 = 20;
const LOGIC_HEIGHT: u32 = 1;

#[allow(clippy::struct_excessive_bools)] // four unrelated restrictions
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
    /// Height of the tallest finished child of the open node.
    height: u32,
    /// What is left after the nesting limit was hit.
    skipped: Vec<LexToken>,
    /// See [`Self::after_group`]; filled on first use.
    groups: OnceCell<Vec<u32>>,
    /// Decisions taken since the start of the segment, see [`Self::choose`].
    choices: RefCell<Vec<Choice>>,
    /// Those of them to take the other way.
    flipped: Vec<Choice>,
    /// Token index of the first error of the segment.
    first_error: Option<usize>,
    /// Tokens that may still be parsed again, see [`Self::segment`].
    retry_budget: usize,
    /// See [`Context`].
    pub(crate) context: Context,
}

/// A decision about the token at an index.
type Choice = (usize, Reading);

/// What a word or bracket is taken for where GQL allows two readings, and
/// only text far behind it can tell which: `TABLE`, `VALUE`, `TYPE` and most
/// other words of the language are also names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Reading {
    /// `VALUE a …` defines a variable.
    Definition,
    /// `GRAPH a` and `TABLE a` refer to an object.
    Object,
    /// `{` opens a query.
    Block,
    /// `(a)` in front of an edge is a node.
    Pattern,
    /// `TYPE` in `CREATE GRAPH TYPE` is a keyword.
    GraphType,
    /// The name belongs to the path in front of it.
    PathName,
    /// `<` opens the type of an element.
    Angle,
    /// `{` or `LABEL a` belongs to the type in front of it.
    TypeBody,
    /// The word names a type: `NODE a`, `CREATE GRAPH g a`.
    TypeName,
    /// `AS a` names the type in front of it.
    TypeAlias,
    /// The comma in `FROM g MATCH (a), …` starts another source.
    Source,
}

/// Tokens parsed again at most, for a file.
const RETRY_BUDGET: usize = 1 << 18;

/// What surrounds the current token. Brackets start afresh.
#[derive(Debug, Clone, Copy, Default)]
#[allow(clippy::struct_excessive_bools)] // independent of each other
pub(crate) struct Context {
    /// `|` ends the current construct instead of continuing it.
    pub(crate) no_pipe: bool,
    /// `{` starts a block instead of a map projection.
    pub(crate) no_brace: bool,
    /// In `GRAPH ref` as an operand, which others may follow.
    pub(crate) in_object: bool,
    /// `IN` ends the current construct instead of testing membership.
    pub(crate) no_in: bool,
    /// Inside `FROM`, where a comma may start another graph source.
    pub(crate) in_from: bool,
    /// In the name of a new graph, which its type must follow.
    pub(crate) in_create: bool,
    /// In the value of a definition, which a query must follow.
    pub(crate) in_definition: bool,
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
            height: 0,
            skipped: Vec::new(),
            groups: OnceCell::new(),
            choices: RefCell::default(),
            flipped: Vec::new(),
            first_error: None,
            retry_budget: RETRY_BUDGET,
            context: Context::default(),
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
        let Some(token) = self.tokens.get(self.pos + n) else {
            return false;
        };
        let is_other_word = token.keyword == SyntaxKind::IDENT;
        let is_reserved = token.gql_reserved
            || (is_other_word && crate::kind::is_gql_reserved(&self.src[token.range]));
        self.nth_name(n)
            && !is_reserved
            && !matches!(
                token.keyword,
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
        self.nth_joined(0)
    }

    pub(crate) fn nth_joined(&self, n: usize) -> bool {
        match self.tokens.get(self.pos + n..self.pos + n + 2) {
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
        let groups = self.groups.get_or_init(|| groups(&self.tokens));
        let end = *groups.get(self.pos + n)? as usize;
        (end > 0).then(|| end - self.pos)
    }

    // --- Consuming ----------------------------------------------------

    /// Consume the current token as `kind`, which it must be.
    pub(crate) fn bump(&mut self, kind: SyntaxKind) {
        let current = self.current();
        debug_assert!(
            current == kind || !self.skipped.is_empty(),
            "at {current:?}, not {kind:?}"
        );
        self.push_token(kind);
    }

    /// Consume the current token as it was lexed: a contextual keyword
    /// becomes a name.
    pub(crate) fn bump_any(&mut self) {
        if let Some(token) = self.tokens.get(self.pos) {
            self.push_token(token.kind);
        }
    }

    /// Consume the current token as a name, even if it is a reserved word:
    /// after this, a keyword in the tree is always used as one.
    pub(crate) fn bump_name(&mut self) {
        if self
            .tokens
            .get(self.pos)
            .is_some_and(|t| t.kind.is_keyword())
        {
            self.push_token(SyntaxKind::IDENT);
        } else {
            self.bump_any();
        }
    }

    /// Consume the current token as the keyword it spells.
    pub(crate) fn bump_keyword(&mut self) {
        self.push_token(self.current());
    }

    fn push_token(&mut self, kind: SyntaxKind) {
        if self.at_end() {
            return;
        }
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
            self.bump_name();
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
        self.first_error.get_or_insert(self.pos);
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

    // --- Choices ------------------------------------------------------

    /// Whether the token `n` ahead has this reading: `likely`, unless the
    /// text turned out to be wrong that way.
    pub(crate) fn choose(&self, n: usize, reading: Reading, likely: bool) -> bool {
        let choice = (self.pos + n, reading);
        let mut choices = self.choices.borrow_mut();
        if choices.last() != Some(&choice) {
            choices.push(choice);
        }
        likely != self.flipped.contains(&choice)
    }

    /// Run `rule` up to a `;`. If it reports errors, look for a reading
    /// without any: change the choice next to the first error, and keep the
    /// change if the error moves back. Without success, the likely reading
    /// and its errors stay.
    pub(crate) fn segment(&mut self, rule: impl Fn(&mut Self)) {
        let start = (self.pos, self.events.len(), self.errors.len());
        let run = |p: &mut Self| {
            if !p.skipped.is_empty() {
                p.tokens.append(&mut p.skipped);
                p.groups.take();
            }
            p.pos = start.0;
            p.events.truncate(start.1);
            p.errors.truncate(start.2);
            (p.error_pos, p.first_error) = (None, None);
            p.choices.get_mut().clear();
            rule(p);
            p.first_error
        };
        let Some(mut error) = run(self) else { return };
        let mut tried = false;
        while self.skipped.is_empty() {
            let mut choices = std::mem::take(self.choices.get_mut());
            // Rules look a few tokens ahead.
            choices.retain(|choice| choice.0 <= error + 2 && !self.flipped.contains(choice));
            choices.sort_unstable();
            choices.dedup();
            let better = choices.into_iter().rev().find_map(|choice| {
                if self.retry_budget == 0 {
                    return None;
                }
                self.flipped.push(choice);
                let outcome = run(self);
                self.retry_budget = self.retry_budget.saturating_sub(self.pos - start.0);
                tried = true;
                let better = self.skipped.is_empty() && outcome.is_none_or(|at| at > error);
                if !better {
                    self.flipped.pop();
                }
                better.then_some(outcome)
            });
            match better {
                Some(None) => break,
                Some(Some(at)) => error = at,
                None => {
                    self.flipped.clear();
                    if tried {
                        run(self);
                    }
                    break;
                }
            }
        }
        self.flipped.clear();
    }

    // --- Structure ----------------------------------------------------

    /// Run `f` one level deeper, or give up and return `None`.
    pub(crate) fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> Option<T> {
        if self.depth >= MAX_DEPTH {
            self.give_up();
            return None;
        }
        self.depth += 1;
        let out = f(self);
        self.depth -= 1;
        Some(out)
    }

    /// Report that the input is nested too deeply. The parser then sees the
    /// end of the input, so that every open rule finishes at once.
    fn give_up(&mut self) {
        self.error(
            syntax_codes::EXPR_NESTING_LIMIT,
            "nesting exceeds the parser limit",
        );
        self.skipped.extend(self.tokens.drain(self.pos..));
        self.error_pos = Some(self.pos);
    }

    /// Consume what [`Self::give_up`] skipped.
    pub(crate) fn finish_skipped(&mut self) {
        if self.skipped.is_empty() {
            return;
        }
        let m = self.start();
        for token in std::mem::take(&mut self.skipped) {
            self.events.push(Event::Token { kind: token.kind });
        }
        m.complete(self, SyntaxKind::ERROR);
    }

    /// Run `f` inside brackets, where `|` and `{` have their usual meaning.
    pub(crate) fn bracketed<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let saved = std::mem::take(&mut self.context);
        let out = f(self);
        self.context = saved;
        out
    }

    pub(crate) fn start(&mut self) -> Marker {
        let pos = u32::try_from(self.events.len()).expect("event count fits u32");
        self.events.push(Event::Start {
            kind: SyntaxKind::ERROR,
            forward_parent: 0,
        });
        Marker {
            pos,
            siblings: std::mem::take(&mut self.height),
        }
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

/// For each opening bracket the index after the one that closes it, else 0.
fn groups(tokens: &[LexToken]) -> Vec<u32> {
    let mut ends = vec![0; tokens.len()];
    let mut open = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        match token.kind {
            SyntaxKind::L_PAREN | SyntaxKind::L_BRACK | SyntaxKind::L_BRACE => open.push(i),
            SyntaxKind::R_PAREN | SyntaxKind::R_BRACK | SyntaxKind::R_BRACE => {
                if let Some(start) = open.pop() {
                    ends[start] = u32::try_from(i + 1).expect("token count fits u32");
                }
            }
            _ => {}
        }
    }
    ends
}

/// An open node; must be completed or abandoned.
#[must_use = "a marker must be completed or abandoned"]
pub(crate) struct Marker {
    pos: u32,
    /// Height of the tallest finished sibling before it.
    siblings: u32,
}

impl Marker {
    pub(crate) fn complete(self, p: &mut Parser<'_>, kind: SyntaxKind) -> CompletedMarker {
        self.complete_with(p, kind, NODE_HEIGHT)
    }

    /// Complete an `AND`, `OR` or `XOR`.
    pub(crate) fn complete_logic(self, p: &mut Parser<'_>, kind: SyntaxKind) -> CompletedMarker {
        self.complete_with(p, kind, LOGIC_HEIGHT)
    }

    fn complete_with(self, p: &mut Parser<'_>, kind: SyntaxKind, own: u32) -> CompletedMarker {
        if let Event::Start { kind: slot, .. } = &mut p.events[self.pos as usize] {
            *slot = kind;
        }
        p.events.push(Event::Finish);
        let height = p.height + own;
        p.height = self.siblings.max(height);
        CompletedMarker {
            pos: self.pos,
            siblings: self.siblings,
            height,
        }
    }

    /// Drop the node; its children join the parent.
    pub(crate) fn abandon(self, p: &mut Parser<'_>) {
        p.events[self.pos as usize] = Event::Abandoned;
        p.height = p.height.max(self.siblings);
    }
}

/// A finished node that can still be wrapped.
#[derive(Debug, Copy, Clone)]
pub(crate) struct CompletedMarker {
    pos: u32,
    siblings: u32,
    height: u32,
}

impl CompletedMarker {
    /// Open a node that contains this one, which was completed last.
    pub(crate) fn precede(self, p: &mut Parser<'_>) -> Marker {
        if self.height >= MAX_HEIGHT {
            p.give_up();
        }
        let outer = p.start();
        if let Event::Start { forward_parent, .. } = &mut p.events[self.pos as usize] {
            *forward_parent = outer.pos - self.pos;
        }
        p.height = self.height;
        Marker {
            siblings: self.siblings,
            ..outer
        }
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
