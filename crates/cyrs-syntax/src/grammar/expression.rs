//! Value expressions (spec 0001 §4.3; GQL §19-20).
//!
//! Precedence climbing over one operator table. Forms that GQL reserves a
//! word for but Cypher does not, such as `LIST [1, 2]`, are recognised only
//! when they cannot be a Cypher expression over a variable of that name.
//! Ambiguous ones (`list[0]`, `RECORD {a: 1}`, `CURRENT_DATE`) parse as the
//! Cypher form, and name resolution picks the GQL one if no such variable
//! is in scope.

use crate::SyntaxKind::{self, *};
use crate::parser::{CompletedMarker, Parser, Reading, syntax_codes as sc};

use super::pattern::{self, PatternContext};
use super::{catalog, clause, program, types};

/// Binding powers. All operators are left-associative: they bind their right
/// side one tighter.
mod bp {
    pub(super) const OR: u8 = 2;
    pub(super) const XOR: u8 = 4;
    pub(super) const AND: u8 = 6;
    pub(super) const NOT: u8 = 8;
    pub(super) const COMPARE: u8 = 10;
    pub(super) const PREDICATE: u8 = 12;
    pub(super) const CONCAT: u8 = 14;
    pub(super) const ADD: u8 = 16;
    pub(super) const MULTIPLY: u8 = 18;
    pub(super) const POWER: u8 = 20;
    pub(super) const SIGN: u8 = 22;
}

/// Parse an expression, or report `code` when none starts here.
pub(crate) fn required(p: &mut Parser<'_>, code: u16, message: &str) {
    if expr(p).is_none() {
        p.error(code, message);
    }
}

fn expr(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    expr_bp(p, 0)
}

fn expr_bp(p: &mut Parser<'_>, min: u8) -> Option<CompletedMarker> {
    p.nested(|p| operators(p, min)).flatten()
}

fn operators(p: &mut Parser<'_>, min: u8) -> Option<CompletedMarker> {
    let mut lhs = if let Some(power) = prefix_power(p.current()) {
        let m = p.start();
        let op = p.current();
        p.bump(op);
        if expr_bp(p, power).is_none() {
            p.error(
                sc::EXPECTED_UNARY_OPERAND,
                format!("expected operand after unary {op:?}"),
            );
        }
        m.complete(p, UNARY_EXPR)
    } else {
        primary(p)?
    };
    loop {
        if matches!(p.current(), IS_KW | DOUBLE_COLON) {
            let after_not = p.nth(1 + usize::from(p.nth(1) == NOT_KW));
            // `a = b IS NULL` compares with `b IS NULL`, but `a = b IS TRUE`
            // tests the comparison.
            let power = match after_not {
                TRUE_KW | FALSE_KW | UNKNOWN_KW if p.at(IS_KW) => bp::COMPARE,
                _ => bp::PREDICATE,
            };
            if power < min {
                return Some(lhs);
            }
            let m = lhs.precede(p);
            let kind = if p.at(IS_KW) {
                is_predicate(p)
            } else {
                p.bump(DOUBLE_COLON);
                types::required(
                    p,
                    sc::EXPECTED_TYPE_AFTER_DOUBLE_COLON,
                    "expected type name after `::`",
                );
                TYPE_CAST_EXPR
            };
            lhs = m.complete(p, kind);
            continue;
        }
        let Some((power, node)) = infix(p.current()) else {
            return Some(lhs);
        };
        if power < min || (p.context.no_in && p.at(IN_KW)) {
            return Some(lhs);
        }
        let op = p.current();
        let m = lhs.precede(p);
        infix_operator(p);
        if expr_bp(p, power + 1).is_none() {
            p.error(
                sc::EXPECTED_BINOP_RHS,
                "expected right-hand side of binary expression",
            );
        }
        lhs = if matches!(op, AND_KW | OR_KW | XOR_KW) {
            m.complete_logic(p, node)
        } else {
            m.complete(p, node)
        };
    }
}

fn prefix_power(kind: SyntaxKind) -> Option<u8> {
    match kind {
        NOT_KW => Some(bp::NOT),
        MINUS | PLUS => Some(bp::SIGN),
        _ => None,
    }
}

fn infix(kind: SyntaxKind) -> Option<(u8, SyntaxKind)> {
    Some(match kind {
        OR_KW => (bp::OR, BINARY_EXPR),
        XOR_KW => (bp::XOR, BINARY_EXPR),
        AND_KW => (bp::AND, BINARY_EXPR),
        EQ | NEQ | BANG_EQ | LT | LE | GT | GE => (bp::COMPARE, BINARY_EXPR),
        REGEX_EQ => (bp::PREDICATE, REGEX_MATCH_EXPR),
        IN_KW => (bp::PREDICATE, IN_EXPR),
        STARTS_KW | ENDS_KW | CONTAINS_KW => (bp::PREDICATE, STRING_OP_EXPR),
        CONCAT => (bp::CONCAT, BINARY_EXPR),
        PLUS | MINUS => (bp::ADD, BINARY_EXPR),
        STAR | SLASH | PERCENT | DIV_KW => (bp::MULTIPLY, BINARY_EXPR),
        CARET => (bp::POWER, BINARY_EXPR),
        _ => return None,
    })
}

fn infix_operator(p: &mut Parser<'_>) {
    let op = p.current();
    p.bump(op);
    let (code, message) = match op {
        STARTS_KW => (sc::EXPECTED_WITH_AFTER_STARTS, "expected WITH after STARTS"),
        ENDS_KW => (sc::EXPECTED_WITH_AFTER_ENDS, "expected WITH after ENDS"),
        _ => return,
    };
    p.expect(WITH_KW, code, message);
}

/// `IS NOT? …` after an operand, or alone in a `CASE` arm (GQL §19).
fn is_predicate(p: &mut Parser<'_>) -> SyntaxKind {
    p.bump(IS_KW);
    p.eat(NOT_KW);
    match p.current() {
        NULL_KW => {
            p.bump(NULL_KW);
            IS_NULL_EXPR
        }
        TRUE_KW | FALSE_KW | UNKNOWN_KW => {
            p.bump_keyword();
            TRUTH_VALUE_PREDICATE
        }
        TYPED_KW | DOUBLE_COLON => {
            p.bump_keyword();
            types::required(
                p,
                sc::EXPECTED_TYPE_AFTER_TYPED,
                "expected type name after `IS [NOT] TYPED`",
            );
            IS_TYPED_EXPR
        }
        NFC_KW | NFD_KW | NFKC_KW | NFKD_KW | NORMALIZED_KW => {
            if !p.at(NORMALIZED_KW) {
                p.bump_keyword();
            }
            p.expect(
                NORMALIZED_KW,
                sc::EXPECTED_PREDICATE,
                "expected NORMALIZED after the normal form",
            );
            NORMALIZED_PREDICATE
        }
        DIRECTED_KW => {
            p.bump(DIRECTED_KW);
            DIRECTED_PREDICATE
        }
        LABELED_KW => {
            pattern::label_expr(p, LABEL_EXPR);
            LABEL_PREDICATE
        }
        SOURCE_KW | DESTINATION_KW => {
            p.bump_keyword();
            p.expect(OF_KW, sc::EXPECTED_PREDICATE, "expected OF");
            if primary(p).is_none() {
                p.error(sc::EXPECTED_PREDICATE, "expected an edge variable");
            }
            ENDPOINT_PREDICATE
        }
        _ => {
            p.error(sc::EXPECTED_NULL_AFTER_IS, "expected NULL after IS");
            IS_NULL_EXPR
        }
    }
}

// --- Primaries ---------------------------------------------------------------

/// Whether the token `n` ahead can begin an operand. Conservative about GQL
/// reserved words, which may instead continue the surrounding statement.
pub(crate) fn nth_operand(p: &Parser<'_>, n: usize) -> bool {
    let kind = p.nth(n);
    p.nth_free_name(n)
        // Among these are `CURRENT_DATE` and `SESSION_USER`.
        || kind == IDENT
        || kind.is_literal()
        || matches!(
            kind,
            L_PAREN | L_BRACK | L_BRACE | NULL_KW | TRUE_KW | FALSE_KW | CASE_KW
        )
        || (p.nth_name(n)
            && !clause::CLAUSE_START.contains(kind)
            && matches!(p.nth(n + 1), L_PAREN | L_BRACK | L_BRACE))
        || (p.nth(n + 1) == STRING_LITERAL
            && matches!(kind, DATE_KW | DATETIME_KW | TIME_KW | TIMESTAMP_KW | DURATION_KW))
        || (kind == LET_KW && p.nth_name(n + 1))
}

/// An operand with its postfix operators.
pub(crate) fn primary(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    let (callee, before) = (p.current(), p.position());
    let named = p.at_name();
    let mut lhs = atom(p)?;
    // `f(x)` and `ns.f(x)` are calls; `(a)(b)` is not.
    let mut callable = named && p.position() == before + 1;
    loop {
        lhs = match p.current() {
            DOT => {
                lhs = property_access(p, lhs);
                continue;
            }
            L_PAREN if callable => call(p, lhs, callee),
            L_BRACK => index_or_slice(p, lhs),
            L_BRACE
                if (!p.context.no_brace || callee == RECORD_KW && callable)
                    && !block_follows(p, 0) =>
            {
                map_projection(p, lhs)
            }
            COLON => {
                let m = lhs.precede(p);
                pattern::label_expr(p, LABEL_EXPR);
                m.complete(p, LABEL_PREDICATE)
            }
            _ => return Some(lhs),
        };
        callable = false;
    }
}

fn atom(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    if p.at_name() {
        return Some(named_atom(p));
    }
    let kind = match p.current() {
        INT_LITERAL | FLOAT_LITERAL | STRING_LITERAL | BYTE_STRING_LITERAL | TRUE_KW | FALSE_KW
        | NULL_KW => LITERAL_EXPR,
        PARAM | SUBST_PARAM => PARAM_EXPR,
        ALL_KW if at_list_predicate(p) => return Some(list_predicate(p)),
        L_PAREN if at_pattern_predicate(p) && p.choose(0, Reading::Pattern, true) => {
            return Some(pattern_predicate(p));
        }
        L_PAREN => return Some(paren_expr(p)),
        L_BRACK => return Some(list(p)),
        L_BRACE => return Some(map_literal(p)),
        CASE_KW => return Some(p.bracketed(case_expr)),
        _ => return None,
    };
    let m = p.start();
    p.bump_any();
    Some(m.complete(p, kind))
}

/// Atoms that begin with a word: keyword-led forms, else a variable.
fn named_atom(p: &mut Parser<'_>) -> CompletedMarker {
    let next = p.nth(1);
    match p.current() {
        ANY_KW | NONE_KW | SINGLE_KW if at_list_predicate(p) => return list_predicate(p),
        EXISTS_KW if matches!(next, L_BRACE | L_PAREN) => {
            if let Some(exists) = exists(p) {
                return exists;
            }
        }
        DATE_KW | DATETIME_KW | TIME_KW | TIMESTAMP_KW | DURATION_KW if next == STRING_LITERAL => {
            let m = p.start();
            p.bump_keyword();
            p.bump(STRING_LITERAL);
            return m.complete(p, TYPED_TEMPORAL_LITERAL);
        }
        CAST_KW if next == L_PAREN => return cast(p),
        LET_KW if p.nth_name(1) && (p.nth(2) == EQ || next == VALUE_KW) => {
            return p.bracketed(let_expr);
        }
        VALUE_KW if next == L_BRACE && block_follows(p, 1) => {
            let m = p.start();
            p.bump(VALUE_KW);
            program::block(p);
            return m.complete(p, VALUE_QUERY_EXPR);
        }
        LIST_KW | ARRAY_KW | PATH_KW if next == L_BRACK && at_enumeration(p) => {
            let m = p.start();
            let kind = if p.at(PATH_KW) {
                PATH_CONSTRUCTOR
            } else {
                LIST_LITERAL
            };
            p.bump_keyword();
            list_elements(p);
            return m.complete(p, kind);
        }
        GRAPH_KW if object_follows(p, 1) => return object_expr(p, GRAPH_EXPR),
        PROPERTY_KW if next == GRAPH_KW && object_follows(p, 2) => {
            return object_expr(p, GRAPH_EXPR);
        }
        TABLE_KW if object_follows(p, 1) => return object_expr(p, TABLE_EXPR),
        BINDING_KW if next == TABLE_KW && object_follows(p, 2) => {
            return object_expr(p, TABLE_EXPR);
        }
        SHORTESTPATH_KW | ALLSHORTESTPATHS_KW if next == L_PAREN && p.nth(2) == L_PAREN => {
            return pattern_predicate(p);
        }
        _ => {}
    }
    let m = p.start();
    p.bump_any();
    m.complete(p, VAR_EXPR)
}

/// `{` that opens a procedure body: it holds a statement, not map items.
pub(crate) fn block_follows(p: &Parser<'_>, n: usize) -> bool {
    program::nth_statement_start(p, n + 1)
        && !matches!(p.nth(n + 2), COLON | COMMA)
        && p.choose(n, Reading::Block, true)
}

/// Nothing follows the group `n` tokens ahead that could be a query.
pub(crate) fn ends_statement(p: &Parser<'_>, n: usize) -> bool {
    p.after_group(n).is_none_or(|end| {
        matches!(
            p.nth(end),
            EOF | SEMI
                | R_BRACE
                | R_PAREN
                | NEXT_KW
                | UNION_KW
                | EXCEPT_KW
                | INTERSECT_KW
                | OTHERWISE_KW
        )
    })
}

/// `LIST []` or `LIST [a, b]`; one element could be an index instead.
fn at_enumeration(p: &Parser<'_>) -> bool {
    p.nth(2) == R_BRACK || has_comma(p, 2)
}

/// Whether there is a comma between the token `n` ahead and the end of the
/// list it is in.
fn has_comma(p: &Parser<'_>, mut n: usize) -> bool {
    loop {
        n = match p.nth(n) {
            COMMA => return true,
            // `[TABLE ../t, 1]`
            DOT_DOT if p.nth(n + 1) == SLASH => n + 1,
            R_BRACK | DOT_DOT | EOF => return false,
            L_PAREN | L_BRACK | L_BRACE => match p.after_group(n) {
                Some(after) => after,
                None => return false,
            },
            _ => n + 1,
        };
    }
}

/// An object reference follows `GRAPH` or `TABLE`, so it is not a variable.
pub(crate) fn object_follows(p: &Parser<'_>, n: usize) -> bool {
    p.choose(n, Reading::Object, object_is_likely(p, n))
}

fn object_is_likely(p: &Parser<'_>, n: usize) -> bool {
    // `PROPERTY GRAPH` and `BINDING TABLE` cannot be anything else, except
    // in `VALUE a = x IS SOURCE OF property GRAPH g TYPED …`.
    if n > 1 {
        return !(p.nth_free_name(n) && types::nth_annotation(p, n + 1, p.nth(n - 1)));
    }
    // `VALUE v = GRAPH TABLE t = …`: the next definition.
    if program::binding_keywords(p, n).is_some() {
        return false;
    }
    let queried = p.context.in_definition || p.context.in_from;
    match p.nth(n) {
        DOT_DOT
        | SUBST_PARAM
        | HOME_SCHEMA_KW
        | CURRENT_SCHEMA_KW
        | HOME_GRAPH_KW
        | HOME_PROPERTY_GRAPH_KW
        | CURRENT_GRAPH_KW
        | CURRENT_PROPERTY_GRAPH_KW
        | VARIABLE_KW => true,
        DOT => p.nth(n + 1) == SLASH,
        // `TABLE /a/b t`; without the last name it is a division.
        SLASH => {
            let mut at = n + 1;
            let segment = |at| {
                let likely = !catalog::nth_operand(p, at);
                catalog::nth_segment(p, at) && p.choose(at, Reading::PathName, likely)
            };
            while segment(at) && p.nth(at + 1) == SLASH {
                at += 2;
            }
            let named = segment(at) && catalog::nth_segment(p, at + 1);
            named || p.nth(at) == SLASH
        }
        // The last block after a definition or `FROM` is the query itself.
        L_BRACE if queried && ends_statement(p, n) => false,
        L_BRACE => p.nth(n + 1) == R_BRACE || block_follows(p, n),
        // One element could be an index instead.
        L_BRACK => p.nth(n + 1) == R_BRACK || has_comma(p, n + 1),
        _ => nth_operand(p, n),
    }
}

fn object_expr(p: &mut Parser<'_>, kind: SyntaxKind) -> CompletedMarker {
    let m = p.start();
    if !p.eat(PROPERTY_KW) {
        p.eat(BINDING_KW);
    }
    p.bump_keyword();
    if p.at(L_BRACE) && block_follows(p, 0) {
        program::block(p);
    } else {
        let saved = std::mem::replace(&mut p.context.in_object, true);
        catalog::object_ref(p);
        p.context.in_object = saved;
    }
    m.complete(p, kind)
}

fn cast(p: &mut Parser<'_>) -> CompletedMarker {
    let m = p.start();
    p.bump(CAST_KW);
    p.bump(L_PAREN);
    p.bracketed(|p| {
        required(p, sc::EXPECTED_CALL_ARG, "expected an operand to cast");
        p.expect(AS_KW, sc::EXPECTED_TYPE, "expected AS and a type");
        types::required(p, sc::EXPECTED_TYPE, "expected a type");
    });
    p.expect(
        R_PAREN,
        sc::EXPECTED_RPAREN_CALL,
        "expected ')' to close CAST",
    );
    m.complete(p, CAST_EXPR)
}

/// `LET x = e, … IN body END`
fn let_expr(p: &mut Parser<'_>) -> CompletedMarker {
    let m = p.start();
    p.bump(LET_KW);
    // The first `IN` outside brackets ends the definitions, so `IN` is not
    // an operator here. GQL has no `IN` operator to confuse it with.
    p.comma_list(|p| {
        let item = p.start();
        clause::let_binding(p);
        if expr_without_in(p).is_none() {
            p.error(sc::EXPECTED_BINOP_RHS, "expected a value");
        }
        item.complete(p, LET_ITEM);
    });
    p.expect(
        IN_KW,
        sc::EXPECTED_IN_FOR,
        "expected IN after the LET items",
    );
    required(p, sc::EXPECTED_BINOP_RHS, "expected the LET result");
    p.expect(
        END_KW,
        sc::EXPECTED_END_CASE,
        "expected END to close the LET expression",
    );
    m.complete(p, LET_EXPR)
}

fn expr_without_in(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    let saved = std::mem::replace(&mut p.context.no_in, true);
    let out = expr(p);
    p.context.no_in = saved;
    out
}

pub(crate) fn paren_expr(p: &mut Parser<'_>) -> CompletedMarker {
    let m = p.start();
    p.bump(L_PAREN);
    p.bracketed(|p| {
        required(
            p,
            sc::EXPECTED_EXPR_IN_PARENS,
            "expected expression inside parentheses",
        );
    });
    p.expect(
        R_PAREN,
        sc::EXPECTED_RPAREN_EXPR,
        "expected ')' to close expression",
    );
    m.complete(p, PAREN_EXPR)
}

// --- Patterns as values ----------------------------------------------------------

/// `(` that opens a node pattern: `(:L)` and `()` always; `(a)` and friends
/// when an edge follows.
fn at_pattern_predicate(p: &Parser<'_>) -> bool {
    let filler = 1 + usize::from(p.nth_name(1));
    match p.nth(filler) {
        R_PAREN | COLON if filler == 1 => true,
        // `(TABLE { … }) - …`
        L_BRACE if block_follows(p, filler) => false,
        R_PAREN | COLON | L_BRACE | WHERE_KW | IS_KW => p
            .after_group(0)
            .is_some_and(|end| pattern::edge_follows(p, end)),
        _ => false,
    }
}

fn pattern_predicate(p: &mut Parser<'_>) -> CompletedMarker {
    let m = p.start();
    pattern::pattern(p, PatternContext::Expression);
    m.complete(p, PATTERN_PREDICATE)
}

/// `EXISTS { … }` and `EXISTS ( … )` over a query or a pattern (GQL §19.4).
/// `None` when it is a call of Cypher's `exists()` function.
fn exists(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    let braced = p.nth(1) == L_BRACE;
    let query = if braced {
        !pattern::nth_path_start(p, 2) && program::nth_statement_start(p, 2)
    } else {
        matches!(p.nth(2), MATCH_KW | OPTIONAL_KW)
    };
    if !query && !braced && !exists_pattern(p) {
        return None;
    }
    let m = p.start();
    p.bump(EXISTS_KW);
    p.bump_keyword();
    p.bracketed(|p| {
        if !query {
            clause::graph_pattern(p);
        } else if p.nested(program::statement).is_none() {
            p.recover();
        }
    });
    let (close, code, message) = if braced {
        (
            R_BRACE,
            sc::EXPECTED_RBRACE_BLOCK,
            "expected '}' to close EXISTS { ... }",
        )
    } else {
        (
            R_PAREN,
            sc::EXPECTED_RPAREN_EXISTS,
            "expected ')' to close EXISTS ( ... )",
        )
    };
    p.expect(close, code, message);
    let kind = if query {
        EXISTS_SUBQUERY_EXPR
    } else {
        PATTERN_PREDICATE
    };
    Some(m.complete(p, kind))
}

/// `EXISTS (` followed by a graph pattern.
fn exists_pattern(p: &Parser<'_>) -> bool {
    pattern::nth_path_start(p, 2)
        || (p.nth_name(2) && p.nth(3) == EQ)
        || matches!(
            p.nth(2),
            WALK_KW
                | TRAIL_KW
                | SIMPLE_KW
                | ACYCLIC_KW
                | ANY_KW
                | ALL_KW
                | SHORTEST_KW
                | REPEATABLE_KW
                | DIFFERENT_KW
        ) && !matches!(p.nth(3), R_PAREN | DOT | L_BRACK)
            && !(p.nth(3) == L_PAREN && p.nth_name(4) && p.nth(5) == IN_KW)
}

// --- Collections --------------------------------------------------------------------

fn list(p: &mut Parser<'_>) -> CompletedMarker {
    if at_pattern_comprehension(p) {
        return pattern_comprehension(p);
    }
    // `[x IN xs, 1]` is a list whose first element is a test.
    if p.nth_name(1) && p.nth(2) == IN_KW && !has_comma(p, 3) {
        return list_comprehension(p);
    }
    let m = p.start();
    list_elements(p);
    m.complete(p, LIST_LITERAL)
}

/// `'[' expr,* ']'`
fn list_elements(p: &mut Parser<'_>) {
    p.bump(L_BRACK);
    if !p.at(R_BRACK) {
        p.bracketed(|p| {
            p.comma_list(|p| {
                required(
                    p,
                    sc::EXPECTED_LIST_ELEM,
                    "expected expression in list literal",
                );
            });
        });
    }
    p.expect(
        R_BRACK,
        sc::EXPECTED_RBRACK_LIST,
        "expected ']' to close list literal",
    );
}

/// `'[' x IN source (WHERE p)? ('|' e)? ']'`
fn list_comprehension(p: &mut Parser<'_>) -> CompletedMarker {
    let m = p.start();
    p.bump(L_BRACK);
    p.bracketed(|p| {
        p.name(sc::EXPECTED_IDENT, "expected iteration variable");
        p.bump(IN_KW);
        p.context.no_pipe = true;
        required(
            p,
            sc::EXPECTED_LIST_ELEM,
            "expected expression for list-comprehension source",
        );
        if p.eat(WHERE_KW) {
            required(
                p,
                sc::EXPECTED_WHERE_EXPR,
                "expected predicate expression after `WHERE` in list comprehension",
            );
        }
        if p.eat(PIPE) {
            required(
                p,
                sc::EXPECTED_BINOP_RHS,
                "expected projection expression after `|` in list comprehension",
            );
        }
    });
    p.expect(
        R_BRACK,
        sc::EXPECTED_PIPE_OR_RBRACK_LIST_COMP,
        "expected `|` or `]` in list comprehension",
    );
    m.complete(p, LIST_COMPREHENSION)
}

/// `[(a)-->(b) … |`: a node, then edges and nodes up to `|` or `WHERE`.
fn at_pattern_comprehension(p: &Parser<'_>) -> bool {
    let mut n = if p.nth_name(1) && p.nth(2) == EQ {
        3
    } else {
        1
    };
    if p.nth(n) != L_PAREN {
        return false;
    }
    let filler = n + 1 + usize::from(p.nth_name(n + 1));
    if !matches!(p.nth(filler), R_PAREN | COLON | L_BRACE | WHERE_KW | IS_KW) {
        return false;
    }
    loop {
        n = match p.nth(n) {
            L_PAREN | L_BRACK => match p.after_group(n) {
                Some(after) => after,
                None => return false,
            },
            MINUS | ARROW_R | ARROW_L | TILDE => n + 1,
            PIPE | WHERE_KW => return true,
            _ => return false,
        };
    }
}

fn pattern_comprehension(p: &mut Parser<'_>) -> CompletedMarker {
    let m = p.start();
    p.bump(L_BRACK);
    p.bracketed(|p| {
        p.context.no_pipe = true;
        pattern::pattern(p, PatternContext::Expression);
        if p.at(WHERE_KW) {
            clause::where_clause(p);
        }
        if p.expect(
            PIPE,
            sc::EXPECTED_PIPE_PATTERN_COMP,
            "expected `|` and a projection in pattern comprehension",
        ) {
            required(
                p,
                sc::EXPECTED_BINOP_RHS,
                "expected projection expression after `|` in pattern comprehension",
            );
        }
    });
    p.expect(
        R_BRACK,
        sc::EXPECTED_RBRACK_LIST,
        "expected ']' to close pattern comprehension",
    );
    m.complete(p, PATTERN_COMPREHENSION)
}

/// `(ANY | ALL | NONE | SINGLE) '(' x IN …`
fn at_list_predicate(p: &Parser<'_>) -> bool {
    p.nth(1) == L_PAREN && (!p.nth_name(2) || matches!(p.nth(3), IN_KW | R_PAREN))
        || (p.nth(1) == L_PAREN && p.nth_name(2) && p.nth_name(3))
}

fn list_predicate(p: &mut Parser<'_>) -> CompletedMarker {
    let m = p.start();
    p.bump_keyword();
    p.bump(L_PAREN);
    p.bracketed(|p| {
        p.name(
            sc::EXPECTED_IDENT,
            "expected binder identifier in list predicate",
        );
        p.expect(IN_KW, sc::EXPECTED_IN_LIST_PREDICATE, "expected `IN`");
        required(
            p,
            sc::EXPECTED_BINOP_RHS,
            "expected iterable expression in list predicate",
        );
        if p.eat(WHERE_KW) {
            required(
                p,
                sc::EXPECTED_WHERE_EXPR,
                "expected predicate expression after WHERE in list predicate",
            );
        }
    });
    p.expect(
        R_PAREN,
        sc::EXPECTED_RPAREN_LIST_PREDICATE,
        "expected `)` to close list predicate",
    );
    m.complete(p, LIST_PREDICATE_EXPR)
}

fn map_literal(p: &mut Parser<'_>) -> CompletedMarker {
    let m = p.start();
    p.bump(L_BRACE);
    p.bracketed(|p| {
        if p.at(R_BRACE) {
            return;
        }
        p.comma_list(|p| {
            // Trailing comma.
            if p.at(R_BRACE) {
                return;
            }
            p.key(sc::EXPECTED_MAP_KEY, "expected key in map literal");
            p.expect(COLON, sc::EXPECTED_COLON_MAP, "expected ':' in map entry");
            required(
                p,
                sc::EXPECTED_MAP_VALUE,
                "expected expression for map value",
            );
        });
    });
    p.expect(
        R_BRACE,
        sc::EXPECTED_RBRACE_MAP,
        "expected '}' to close map literal",
    );
    m.complete(p, MAP_LITERAL)
}

/// `subject '{' (.key | .* | * | key: expr | variable),* '}'`
fn map_projection(p: &mut Parser<'_>, lhs: CompletedMarker) -> CompletedMarker {
    let m = lhs.precede(p);
    p.bump(L_BRACE);
    p.bracketed(|p| {
        if !p.at(R_BRACE) {
            p.comma_list(|p| {
                if !p.at(R_BRACE) {
                    map_projection_item(p);
                }
            });
        }
    });
    p.expect(
        R_BRACE,
        sc::EXPECTED_RBRACE_MAP_PROJECTION,
        "expected '}' to close map projection",
    );
    m.complete(p, MAP_PROJECTION)
}

fn map_projection_item(p: &mut Parser<'_>) {
    let m = p.start();
    if p.eat(DOT) {
        if !p.eat(STAR) {
            p.key(
                sc::EXPECTED_PROP_OR_STAR_AFTER_DOT_IN_PROJECTION,
                "expected property name or '*' after '.' in map projection item",
            );
        }
    } else if p.at_key() {
        p.bump_name();
        p.expect(
            COLON,
            sc::EXPECTED_COLON_MAP_PROJECTION,
            "expected ':' in map projection literal item",
        );
        required(
            p,
            sc::EXPECTED_VALUE_MAP_PROJECTION,
            "expected expression for map projection value",
        );
    } else if !p.eat(STAR) {
        p.error(
            sc::EXPECTED_MAP_PROJECTION_ITEM,
            "expected `.name`, `key: expr`, `.*`, or `*` in map projection",
        );
        if !matches!(p.current(), R_BRACE | COMMA) {
            p.bump_any();
        }
    }
    m.complete(p, MAP_PROJECTION_ITEM);
}

// --- CASE ----------------------------------------------------------------------------

fn case_expr(p: &mut Parser<'_>) -> CompletedMarker {
    let m = p.start();
    p.bump(CASE_KW);
    if !matches!(p.current(), WHEN_KW | ELSE_KW | END_KW) {
        required(
            p,
            sc::EXPECTED_BINOP_RHS,
            "expected expression after `CASE` (simple-when scrutinee)",
        );
    }
    while p.at(WHEN_KW) {
        let arm = p.start();
        p.bump(WHEN_KW);
        p.comma_list(when_operand);
        p.expect(
            THEN_KW,
            sc::EXPECTED_THEN_CASE,
            "expected `THEN` in CASE arm",
        );
        required(
            p,
            sc::EXPECTED_BINOP_RHS,
            "expected expression after `THEN` in CASE arm",
        );
        arm.complete(p, CASE_WHEN_ARM);
    }
    if p.at(ELSE_KW) {
        let arm = p.start();
        p.bump(ELSE_KW);
        required(
            p,
            sc::EXPECTED_BINOP_RHS,
            "expected expression after `ELSE` in CASE",
        );
        arm.complete(p, CASE_ELSE_ARM);
    }
    p.expect(
        END_KW,
        sc::EXPECTED_END_CASE,
        "expected `END` to close CASE expression",
    );
    m.complete(p, CASE_EXPR)
}

/// A value, or a predicate missing its left side: `WHEN < 3`, `WHEN IS
/// NULL`, `WHEN :Label` (GQL §20.7). The partial forms keep the node kind
/// of the full predicate, inside a `WHEN_OPERAND`.
fn when_operand(p: &mut Parser<'_>) {
    let comparison = matches!(p.current(), EQ | NEQ | BANG_EQ | LT | LE | GT | GE);
    if !comparison && !matches!(p.current(), IS_KW | COLON) {
        required(
            p,
            sc::EXPECTED_BINOP_RHS,
            "expected expression after `WHEN` in CASE arm",
        );
        return;
    }
    let outer = p.start();
    let m = p.start();
    let kind = match p.current() {
        IS_KW => is_predicate(p),
        COLON => {
            pattern::label_expr(p, LABEL_EXPR);
            LABEL_PREDICATE
        }
        op => {
            p.bump(op);
            required(p, sc::EXPECTED_BINOP_RHS, "expected right-hand side");
            BINARY_EXPR
        }
    };
    m.complete(p, kind);
    outer.complete(p, WHEN_OPERAND);
}

// --- Postfix ----------------------------------------------------------------------------

pub(crate) fn property_access(p: &mut Parser<'_>, lhs: CompletedMarker) -> CompletedMarker {
    let m = lhs.precede(p);
    p.bump(DOT);
    p.key(
        sc::EXPECTED_PROP_KEY_AFTER_DOT,
        "expected property key after '.'",
    );
    m.complete(p, PROP_ACCESS_EXPR)
}

/// `[i]`, `[a..b]`, `[..b]`, `[a..]`, `[..]`
fn index_or_slice(p: &mut Parser<'_>, lhs: CompletedMarker) -> CompletedMarker {
    let m = lhs.precede(p);
    p.bump(L_BRACK);
    let kind = p.bracketed(|p| {
        if !p.at(DOT_DOT) {
            required(p, sc::EXPECTED_INDEX_EXPR, "expected index expression");
        }
        if !p.eat(DOT_DOT) {
            return INDEX_EXPR;
        }
        if !p.at(R_BRACK) {
            required(p, sc::EXPECTED_INDEX_EXPR, "expected slice end expression");
        }
        SLICE_EXPR
    });
    p.expect(
        R_BRACK,
        sc::UNCLOSED_INDEX_BRACKET,
        "expected ']' to close indexing bracket",
    );
    m.complete(p, kind)
}

fn call(p: &mut Parser<'_>, lhs: CompletedMarker, callee: SyntaxKind) -> CompletedMarker {
    let m = lhs.precede(p);
    p.bump(L_PAREN);
    p.bracketed(|p| {
        if callee == TRIM_KW {
            return trim_arguments(p);
        }
        let quantified = p.position();
        clause::set_quantifier(p);
        if !p.at(R_PAREN) || p.position() > quantified {
            let args = p.start();
            p.comma_list(|p| {
                if p.at(STAR) && p.nth(1) == R_PAREN {
                    p.bump(STAR);
                } else {
                    required(p, sc::EXPECTED_CALL_ARG, "expected function argument");
                }
            });
            args.complete(p, ARG_LIST);
        }
    });
    p.expect(
        R_PAREN,
        sc::EXPECTED_RPAREN_CALL,
        "expected ')' to close function call",
    );
    let qualified = callee == DURATION_BETWEEN_KW
        && matches!(p.current(), YEAR_KW | DAY_KW)
        && p.nth(1) == TO_KW;
    if qualified {
        types::duration_qualifier(p);
    }
    m.complete(p, FUNCTION_CALL)
}

/// `(LEADING | TRAILING | BOTH)? characters? FROM source`, or plain
/// arguments (GQL §20.24).
fn trim_arguments(p: &mut Parser<'_>) {
    let args = p.start();
    let side = matches!(p.current(), LEADING_KW | TRAILING_KW | BOTH_KW)
        && (p.nth(1) == FROM_KW || nth_operand(p, 1) || matches!(p.nth(1), PLUS | MINUS | NOT_KW));
    if side {
        p.bump_keyword();
    }
    if !p.at(FROM_KW) {
        required(p, sc::EXPECTED_CALL_ARG, "expected function argument");
    }
    if side || p.at(FROM_KW) {
        p.expect(FROM_KW, sc::EXPECTED_CALL_ARG, "expected FROM and a string");
        required(p, sc::EXPECTED_CALL_ARG, "expected a string after FROM");
    }
    while p.eat(COMMA) {
        required(p, sc::EXPECTED_CALL_ARG, "expected function argument");
    }
    args.complete(p, ARG_LIST);
}
