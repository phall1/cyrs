//! Graph patterns (spec 0001 §4.3; GQL §16.3-16.12).

use crate::SyntaxKind::{self, *};
use crate::parser::{CompletedMarker, Parser, syntax_codes as sc};

use super::clause;
use super::expression;

/// Where a pattern appears; decides how much of the syntax applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PatternContext {
    /// `MATCH` and `EXISTS`: everything.
    Match,
    /// `CREATE`, `INSERT`, `MERGE`: alternating nodes and edges.
    Write,
    /// Inside an expression, where a trailing `*` or `+` is arithmetic.
    Expression,
}

/// `(name '=')? prefix? path`
pub(crate) fn pattern(p: &mut Parser<'_>, cx: PatternContext) {
    let m = p.start();
    let named = p.at_name() && p.nth(1) == EQ;
    let bind = p.start();
    if named {
        p.name(sc::EXPECTED_IDENT, "expected identifier");
        p.bump(EQ);
    }
    if cx == PatternContext::Match {
        path_prefix(p);
    }
    path(p, cx);
    if named {
        bind.complete(p, NAMED_PATTERN_PART);
    } else {
        bind.abandon(p);
    }
    m.complete(p, PATTERN);
}

/// Whether a pattern can begin `n` tokens ahead.
pub(crate) fn nth_pattern_start(p: &Parser<'_>, n: usize) -> bool {
    nth_path_start(p, n)
        || (p.nth_name(n) && p.nth(n + 1) == EQ)
        || (nth_path_prefix(p, n) && !matches!(p.nth(n + 1), DOT | L_BRACK | MATCH_KW))
        || matches!(p.nth(n), SHORTESTPATH_KW | ALLSHORTESTPATHS_KW)
}

fn nth_path_prefix(p: &Parser<'_>, n: usize) -> bool {
    matches!(
        p.nth(n),
        WALK_KW | TRAIL_KW | SIMPLE_KW | ACYCLIC_KW | ALL_KW | ANY_KW | SHORTEST_KW
    )
}

/// Path mode or search prefix (GQL §16.6). Returns whether one was present.
pub(crate) fn path_prefix(p: &mut Parser<'_>) -> bool {
    if p.nth(1) == EQ || !nth_path_prefix(p, 0) {
        return false;
    }
    let m = p.start();
    let counted = match p.current() {
        ALL_KW => {
            p.bump(ALL_KW);
            p.eat(SHORTEST_KW);
            false
        }
        ANY_KW => {
            p.bump(ANY_KW);
            !p.eat(SHORTEST_KW)
        }
        _ => p.eat(SHORTEST_KW),
    };
    if counted && matches!(p.current(), INT_LITERAL | PARAM) {
        p.bump_keyword();
    }
    if matches!(p.current(), WALK_KW | TRAIL_KW | SIMPLE_KW | ACYCLIC_KW) {
        p.bump_keyword();
    }
    if matches!(p.current(), PATH_KW | PATHS_KW) {
        p.bump_keyword();
    }
    if matches!(p.current(), GROUP_KW | GROUPS_KW) && p.nth(1) != BY_KW {
        p.bump_keyword();
    }
    m.complete(p, PATH_SELECTOR);
    true
}

/// Terms joined by `|` or `|+|` (GQL §16.7).
fn path(p: &mut Parser<'_>, cx: PatternContext) {
    if matches!(p.current(), SHORTESTPATH_KW | ALLSHORTESTPATHS_KW) && p.nth(1) == L_PAREN {
        return shortest_path_function(p, cx);
    }
    let m = p.start();
    let term = p.start();
    path_term(p, cx);
    let union = p.at(PIPE) && !p.context.no_pipe;
    if cx == PatternContext::Match && (union || p.at(MULTISET_ALT)) {
        let first = term.complete(p, PATH_TERM);
        let alternation = first.precede(p);
        while (p.at(PIPE) && !p.context.no_pipe) || p.at(MULTISET_ALT) {
            p.bump_keyword();
            let term = p.start();
            path_term(p, cx);
            term.complete(p, PATH_TERM);
        }
        alternation.complete(p, PATH_ALTERNATION);
    } else {
        term.abandon(p);
    }
    m.complete(p, PATTERN_PART);
}

/// Cypher's `shortestPath(…)` and `allShortestPaths(…)`.
fn shortest_path_function(p: &mut Parser<'_>, cx: PatternContext) {
    let m = p.start();
    p.bump_keyword();
    p.bump(L_PAREN);
    if p.at(L_PAREN) {
        p.bracketed(|p| path(p, cx));
    } else {
        p.error(
            sc::EXPECTED_LPAREN_NODE,
            "expected '(' to start a node pattern",
        );
    }
    p.expect(
        R_PAREN,
        sc::EXPECTED_RPAREN_SHORTEST_PATH,
        "expected ')' to close `shortestPath` / `allShortestPaths`",
    );
    m.complete(p, SHORTEST_PATH_PATTERN);
}

fn path_term(p: &mut Parser<'_>, cx: PatternContext) {
    if cx != PatternContext::Match {
        return alternating_path(p, cx);
    }
    let before = p.position();
    loop {
        if p.at(L_PAREN) {
            if at_parenthesized_path(p) {
                parenthesized_path(p, cx);
            } else {
                node(p, cx);
            }
        } else if nth_edge(p, 0) {
            edge(p, cx);
        } else {
            break;
        }
    }
    if p.position() == before {
        p.error(
            sc::EXPECTED_LPAREN_NODE,
            "expected '(' to start a node pattern",
        );
    }
}

/// `node (edge node)*`
fn alternating_path(p: &mut Parser<'_>, cx: PatternContext) {
    if !p.at(L_PAREN) {
        p.error(
            sc::EXPECTED_LPAREN_NODE,
            "expected '(' to start a node pattern",
        );
        return;
    }
    node(p, cx);
    while nth_edge(p, 0) && (cx == PatternContext::Write || edge_follows(p, 0)) {
        edge(p, cx);
        if !p.at(L_PAREN) {
            p.error(
                sc::EXPECTED_NODE_AFTER_REL,
                "expected node pattern after relationship",
            );
            break;
        }
        node(p, cx);
    }
}

/// `(` that groups a path rather than opening a node (GQL §16.7).
pub(crate) fn at_parenthesized_path(p: &Parser<'_>) -> bool {
    nth_path_start(p, 1)
        || (p.nth_name(1) && p.nth(2) == EQ)
        || (matches!(p.nth(1), WALK_KW | TRAIL_KW | SIMPLE_KW | ACYCLIC_KW)
            && (matches!(p.nth(2), PATH_KW | PATHS_KW) || nth_path_start(p, 2)))
}

pub(crate) fn nth_path_start(p: &Parser<'_>, n: usize) -> bool {
    p.nth(n) == L_PAREN || nth_edge(p, n)
}

/// `'(' (name '=')? mode? path where? ')' quantifier?`
fn parenthesized_path(p: &mut Parser<'_>, cx: PatternContext) {
    let m = p.start();
    p.bump(L_PAREN);
    let done = p.nested(|p| {
        p.bracketed(|p| {
            if p.at_name() && p.nth(1) == EQ {
                p.name(sc::EXPECTED_IDENT, "expected identifier");
                p.bump(EQ);
            }
            path_prefix(p);
            path(p, cx);
            if p.at(WHERE_KW) {
                clause::where_clause(p);
            }
        });
    });
    if done.is_none() {
        p.recover();
    }
    p.expect(
        R_PAREN,
        sc::EXPECTED_PATH_PATTERN,
        "expected ')' to close the path pattern",
    );
    quantifier(p);
    m.complete(p, PAREN_PATH);
}

// --- Elements ------------------------------------------------------------

fn node(p: &mut Parser<'_>, cx: PatternContext) {
    let m = p.start();
    p.bump(L_PAREN);
    p.bracketed(|p| element_filler(p, LABEL_EXPR));
    p.expect(
        R_PAREN,
        sc::EXPECTED_RPAREN_NODE,
        "expected ')' to close node pattern",
    );
    if cx == PatternContext::Match {
        quantifier(p);
    }
    m.complete(p, NODE_PATTERN);
}

/// `name? ((':' | IS) labels)? ('*' range)? (properties | WHERE expr)*`
fn element_filler(p: &mut Parser<'_>, labels: SyntaxKind) {
    if p.at_name() {
        p.name(sc::EXPECTED_IDENT, "expected identifier");
    }
    if matches!(p.current(), COLON | IS_KW) {
        label_expr(p, labels);
    }
    if labels == REL_TYPE_EXPR && p.at(STAR) {
        hop_range(p);
    }
    if p.at(L_BRACE) {
        property_map(p);
    }
    if p.at(WHERE_KW) {
        clause::where_clause(p);
    }
}

/// `'*' (n | n? '..' m?)?`, Cypher's variable-length form.
fn hop_range(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(STAR);
    p.eat(INT_LITERAL);
    if p.eat(DOT_DOT) {
        p.eat(INT_LITERAL);
    }
    m.complete(p, REL_LENGTH);
}

/// `'*' | '+' | '?' | '{' n '}' | '{' n? ',' m? '}'` (GQL §16.11).
fn quantifier(p: &mut Parser<'_>) {
    let braced = p.at(L_BRACE) && matches!(p.nth(1), INT_LITERAL | COMMA);
    if !braced && !matches!(p.current(), STAR | PLUS | QUESTION) {
        return;
    }
    let m = p.start();
    p.bump_keyword();
    if braced {
        p.eat(INT_LITERAL);
        if p.eat(COMMA) {
            p.eat(INT_LITERAL);
        }
        p.expect(
            R_BRACE,
            sc::EXPECTED_QUANTIFIER,
            "expected '}' to close the quantifier",
        );
    }
    m.complete(p, REL_LENGTH);
}

fn nth_edge(p: &Parser<'_>, n: usize) -> bool {
    matches!(p.nth(n), MINUS | ARROW_L | ARROW_R | TILDE)
        || (p.nth(n) == LT && p.nth(n + 1) == TILDE)
}

/// Whether the tokens `n` ahead are an edge and not arithmetic. Only used
/// inside expressions, where `(a) - [1]` and `(a) - (b)` are subtractions.
pub(crate) fn edge_follows(p: &Parser<'_>, n: usize) -> bool {
    match p.nth(n) {
        ARROW_L | ARROW_R | TILDE => true,
        LT => p.nth(n + 1) == TILDE,
        MINUS => match p.nth(n + 1) {
            MINUS => p.nth_joined(n),
            ARROW_R | SLASH => true,
            L_BRACK => p
                .after_group(n + 1)
                .is_some_and(|end| matches!(p.nth(end), MINUS | ARROW_R)),
            _ => false,
        },
        _ => false,
    }
}

/// Any edge form. GQL's compound tokens arrive in pieces; the bare forms
/// are told apart by whether the pieces touch, because `<-` followed by a
/// separate `-` is two edges.
fn edge(p: &mut Parser<'_>, cx: PatternContext) {
    let m = p.start();
    let opener = p.current();
    if opener == LT {
        p.bump(LT);
        p.bump(TILDE);
    } else {
        let joined = p.joined();
        p.bump(opener);
        let second = match (opener, p.current()) {
            (MINUS, MINUS | ARROW_R) | (ARROW_L, MINUS | ARROW_R | GT) | (TILDE, GT) => joined,
            _ => false,
        };
        // Whitespace inside `- -> (` is fine as long as a node follows.
        let spaced = cx != PatternContext::Match
            && opener != TILDE
            && matches!(p.current(), MINUS | ARROW_R);
        if second || spaced {
            p.bump_keyword();
            finish_edge(p, m, cx);
            return;
        }
    }
    if p.at(SLASH) && opener != ARROW_R {
        simplified_path(p);
        if cx == PatternContext::Match {
            quantifier(p);
        }
        m.complete(p, SIMPLIFIED_PATH);
        return;
    }
    if p.at(L_BRACK) && opener != ARROW_R {
        edge_detail(p);
        edge_close(p, opener);
    }
    finish_edge(p, m, cx);
}

fn finish_edge(p: &mut Parser<'_>, m: crate::parser::Marker, cx: PatternContext) {
    if cx == PatternContext::Match {
        quantifier(p);
    }
    m.complete(p, REL_PATTERN);
}

fn edge_detail(p: &mut Parser<'_>) {
    let detail = p.start();
    p.bump(L_BRACK);
    p.bracketed(|p| element_filler(p, REL_TYPE_EXPR));
    p.expect(
        R_BRACK,
        sc::EXPECTED_RBRACK_REL,
        "expected ']' to close relationship detail",
    );
    detail.complete(p, REL_DETAIL);
}

fn edge_close(p: &mut Parser<'_>, opener: SyntaxKind) {
    if matches!(opener, MINUS | ARROW_L) {
        // `]- >` with a space is Cypher.
        if p.at(MINUS) && p.nth(1) == GT {
            p.bump(MINUS);
            p.bump(GT);
        } else if !(p.eat(ARROW_R) || p.eat(MINUS)) {
            p.error(
                sc::EXPECTED_DASH_OR_ARROW,
                "expected '-' or '->' to close relationship",
            );
        }
        return;
    }
    let joined = p.joined();
    if p.expect(
        TILDE,
        sc::EXPECTED_DASH_OR_ARROW,
        "expected '~' or '~>' to close relationship",
    ) && joined
        && opener == TILDE
    {
        p.eat(GT);
    }
}

/// `'{' (key ':' expr),* '}'`
fn property_map(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(L_BRACE);
    if !p.at(R_BRACE) {
        p.bracketed(|p| {
            p.comma_list(|p| {
                p.key(sc::EXPECTED_PROP_KEY, "expected property key");
                p.expect(
                    COLON,
                    sc::EXPECTED_COLON_PROP,
                    "expected ':' in property entry",
                );
                expression::required(
                    p,
                    sc::EXPECTED_PROP_VALUE,
                    "expected expression for property value",
                );
            });
        });
    }
    p.expect(
        R_BRACE,
        sc::EXPECTED_RBRACE_PROP,
        "expected '}' to close property map",
    );
    m.complete(p, PROPERTY_MAP);
}

// --- Labels -----------------------------------------------------------------

/// `(':' | IS) label-expression`. A plain name stays a bare token and
/// Cypher's `:A:B` a flat list; operators build a tree.
pub(crate) fn label_expr(p: &mut Parser<'_>, kind: SyntaxKind) {
    let m = p.start();
    p.bump_keyword();
    label_expr_body(p, kind);
    m.complete(p, kind);
}

pub(crate) fn label_expr_body(p: &mut Parser<'_>, kind: SyntaxKind) {
    let simple = p.at_key() && !(p.nth(1) == AMP || (p.nth(1) == PIPE && !p.context.no_pipe));
    if simple {
        p.bump_name();
        while p.eat(COLON) {
            p.key(sc::EXPECTED_LABEL, "expected label after ':'");
        }
    } else if p.at_key() || matches!(p.current(), BANG | PERCENT | L_PAREN) {
        label_or(p);
    } else if kind == REL_TYPE_EXPR {
        p.error(
            sc::EXPECTED_REL_TYPE,
            "expected relationship type after ':'",
        );
    } else {
        p.error(sc::EXPECTED_LABEL, "expected label after ':'");
    }
}

fn label_or(p: &mut Parser<'_>) {
    let Some(mut lhs) = label_and(p) else { return };
    while p.at(PIPE) && !p.context.no_pipe {
        let m = lhs.precede(p);
        p.bump(PIPE);
        p.eat(COLON); // `:A|:B`, pre-9 Cypher.
        label_and(p);
        lhs = m.complete(p, LABEL_DISJUNCTION_EXPR);
    }
}

fn label_and(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    let mut lhs = label_unary(p)?;
    while p.at(AMP) {
        let m = lhs.precede(p);
        p.bump(AMP);
        label_unary(p);
        lhs = m.complete(p, LABEL_CONJUNCTION_EXPR);
    }
    Some(lhs)
}

fn label_unary(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    let m = p.start();
    let kind = match p.current() {
        BANG => {
            p.bump(BANG);
            if p.at_key() || matches!(p.current(), BANG | PERCENT | L_PAREN) {
                p.nested(label_unary);
            } else {
                p.error(
                    sc::EXPECTED_LABEL_AFTER_BANG,
                    "expected label expression after '!'",
                );
            }
            LABEL_NEGATION_EXPR
        }
        PERCENT => {
            p.bump(PERCENT);
            LABEL_WILDCARD_EXPR
        }
        L_PAREN => {
            p.bump(L_PAREN);
            p.nested(|p| p.bracketed(label_or));
            p.expect(
                R_PAREN,
                sc::EXPECTED_RPAREN_LABEL,
                "expected ')' to close label expression",
            );
            LABEL_PAREN_EXPR
        }
        _ if p.at_key() => {
            p.bump_name();
            NAME
        }
        _ => {
            m.abandon(p);
            p.error(
                sc::EXPECTED_LABEL_EXPR,
                "expected label expression (label name, '%', '!', or '(')",
            );
            return None;
        }
    };
    Some(m.complete(p, kind))
}

// --- Simplified paths (GQL §16.12) ---------------------------------------------

/// `'/' contents '/' close`; the opening arrow is already consumed.
fn simplified_path(p: &mut Parser<'_>) {
    p.bump(SLASH);
    p.bracketed(simplified_contents);
    p.expect(
        SLASH,
        sc::EXPECTED_SIMPLIFIED_PATH,
        "expected '/' to close the simplified path",
    );
    let joined = p.joined();
    if p.eat(TILDE) {
        if joined {
            p.eat(GT);
        }
    } else if !(p.eat(ARROW_R) || p.eat(MINUS)) {
        p.error(
            sc::EXPECTED_DASH_OR_ARROW,
            "expected '-', '->', '~' or '~>' to close the simplified path",
        );
    }
}

fn simplified_contents(p: &mut Parser<'_>) {
    let Some(mut lhs) = simplified_term(p) else {
        p.error(
            sc::EXPECTED_SIMPLIFIED_PATH,
            "expected a label in the simplified path",
        );
        return;
    };
    while matches!(p.current(), PIPE | MULTISET_ALT) {
        let m = lhs.precede(p);
        p.bump_keyword();
        if simplified_term(p).is_none() {
            p.error(sc::EXPECTED_SIMPLIFIED_PATH, "expected a label");
        }
        lhs = m.complete(p, SIMPLIFIED_ALTERNATION);
    }
}

fn simplified_term(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    let mut lhs = simplified_and(p)?;
    while at_simplified_factor(p) {
        let m = lhs.precede(p);
        simplified_and(p);
        lhs = m.complete(p, SIMPLIFIED_CONCAT);
    }
    Some(lhs)
}

fn at_simplified_factor(p: &Parser<'_>) -> bool {
    p.at_key() || matches!(p.current(), BANG | L_PAREN | LT | TILDE | MINUS)
}

fn simplified_and(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    let mut lhs = simplified_factor(p)?;
    while p.at(AMP) {
        let m = lhs.precede(p);
        p.bump(AMP);
        if simplified_factor(p).is_none() {
            p.error(sc::EXPECTED_SIMPLIFIED_PATH, "expected a label after `&`");
        }
        lhs = m.complete(p, SIMPLIFIED_CONJUNCTION);
    }
    Some(lhs)
}

/// `override? label '>'? quantifier?`
fn simplified_factor(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    let lhs = match p.current() {
        LT | TILDE | MINUS => {
            let m = p.start();
            let opener = p.current();
            p.bump(opener);
            let left_or_undirected = opener == LT && p.eat(TILDE);
            if simplified_label(p).is_none() {
                p.error(sc::EXPECTED_SIMPLIFIED_PATH, "expected a label");
            }
            if opener != MINUS && !left_or_undirected {
                p.eat(GT);
            }
            m.complete(p, SIMPLIFIED_DIRECTED)
        }
        _ => {
            let label = simplified_label(p)?;
            if p.at(GT) {
                let m = label.precede(p);
                p.bump(GT);
                m.complete(p, SIMPLIFIED_DIRECTED)
            } else {
                label
            }
        }
    };
    if matches!(p.current(), STAR | PLUS | QUESTION | L_BRACE) {
        let m = lhs.precede(p);
        quantifier(p);
        return Some(m.complete(p, SIMPLIFIED_QUANTIFIED));
    }
    Some(lhs)
}

/// `'!'? (label | '(' contents ')')`
fn simplified_label(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    let m = p.start();
    let kind = if p.eat(BANG) {
        if p.nested(simplified_label).flatten().is_none() {
            p.error(sc::EXPECTED_LABEL_AFTER_BANG, "expected a label after '!'");
        }
        SIMPLIFIED_NEGATION
    } else if p.eat(L_PAREN) {
        p.nested(|p| p.bracketed(simplified_contents));
        p.expect(
            R_PAREN,
            sc::EXPECTED_RPAREN_LABEL,
            "expected ')' to close the group",
        );
        SIMPLIFIED_PAREN
    } else if p.at_key() {
        p.bump_name();
        NAME
    } else {
        m.abandon(p);
        return None;
    };
    Some(m.complete(p, kind))
}
