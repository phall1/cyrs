//! Query and data-modifying clauses (spec 0001 §4.3; GQL §13-16).

use crate::SyntaxKind::{self, *};
use crate::parser::{Parser, Reading, TokenSet, syntax_codes as sc};

use super::pattern::{self, PatternContext};
use super::{catalog, expression, program, types};

/// Tokens that begin a clause.
pub(crate) const CLAUSE_START: TokenSet = TokenSet::new(&[
    MATCH_KW,
    OPTIONAL_KW,
    WHERE_KW,
    WITH_KW,
    RETURN_KW,
    CREATE_KW,
    DROP_KW,
    INSERT_KW,
    FILTER_KW,
    MERGE_KW,
    SET_KW,
    REMOVE_KW,
    DELETE_KW,
    DETACH_KW,
    NODETACH_KW,
    UNWIND_KW,
    CALL_KW,
    LET_KW,
    FOR_KW,
    USE_KW,
    SELECT_KW,
    FINISH_KW,
    ORDER_KW,
    SKIP_KW,
    OFFSET_KW,
    LIMIT_KW,
]);

pub(crate) fn clause(p: &mut Parser<'_>) {
    if catalog::at_catalog_statement(p) {
        return catalog::catalog_statement(p);
    }
    match p.current() {
        MATCH_KW => match_clause(p),
        OPTIONAL_KW => optional_clause(p),
        WHERE_KW => where_clause(p),
        FILTER_KW => filter_clause(p),
        RETURN_KW => return_clause(p),
        WITH_KW => with_clause(p),
        UNWIND_KW => unwind_clause(p),
        CREATE_KW => write_clause(p, CREATE_CLAUSE),
        INSERT_KW => write_clause(p, INSERT_CLAUSE),
        MERGE_KW => merge_clause(p),
        SET_KW => set_clause(p),
        REMOVE_KW => remove_clause(p),
        DELETE_KW | DETACH_KW | NODETACH_KW => delete_clause(p),
        CALL_KW => {
            let m = p.start();
            let kind = call(p, CALL_CLAUSE);
            m.complete(p, kind);
        }
        LET_KW => let_clause(p),
        FOR_KW => for_clause(p),
        USE_KW => use_clause(p),
        SELECT_KW => select_clause(p),
        FINISH_KW => {
            let m = p.start();
            p.bump(FINISH_KW);
            m.complete(p, FINISH_CLAUSE);
        }
        _ => {
            let m = p.start();
            order_and_page(p);
            m.complete(p, PAGE_CLAUSE);
        }
    }
}

// --- Reading -----------------------------------------------------------

fn match_clause(p: &mut Parser<'_>) {
    let m = p.start();
    match_body(p);
    m.complete(p, MATCH_CLAUSE);
}

fn match_body(p: &mut Parser<'_>) {
    p.expect(
        MATCH_KW,
        sc::EXPECTED_MATCH_OR_CALL_AFTER_OPTIONAL,
        "expected MATCH or CALL after OPTIONAL",
    );
    graph_pattern(p);
    if p.at(YIELD_KW) {
        yield_clause(p);
    }
}

/// `mode? pattern,* (KEEP prefix)? where?` (GQL §16.4).
pub(crate) fn graph_pattern(p: &mut Parser<'_>) {
    if matches!(p.current(), REPEATABLE_KW | DIFFERENT_KW) && p.nth(1) != EQ {
        match_mode(p);
    }
    pattern::pattern(p, PatternContext::Match);
    // In `FROM g MATCH (a), h MATCH (b)` the comma starts the next source.
    let source_follows = |p: &Parser<'_>| {
        let end = p.after_group(1).unwrap_or(1);
        !pattern::nth_pattern_start(p, 1) || (p.nth(1) == L_PAREN && p.nth(end) == MATCH_KW)
    };
    while p.at(COMMA) && !(p.context.in_from && p.choose(0, Reading::Source, source_follows(p))) {
        p.bump(COMMA);
        pattern::pattern(p, PatternContext::Match);
    }
    if p.at(KEEP_KW) {
        let m = p.start();
        p.bump(KEEP_KW);
        if !pattern::path_prefix(p) {
            p.error(
                sc::EXPECTED_PATH_PATTERN,
                "expected a path mode or selector after KEEP",
            );
        }
        m.complete(p, KEEP_CLAUSE);
    }
    if p.at(WHERE_KW) {
        where_clause(p);
    }
}

/// `REPEATABLE ELEMENT[S] | DIFFERENT EDGE[S]`, with optional `BINDINGS`.
fn match_mode(p: &mut Parser<'_>) {
    let m = p.start();
    let elements = p.at(REPEATABLE_KW);
    p.bump_keyword();
    let (plural, singular) = if elements {
        (p.at(ELEMENTS_KW), p.at(ELEMENT_KW))
    } else {
        (
            matches!(p.current(), EDGES_KW | RELATIONSHIPS_KW),
            matches!(p.current(), EDGE_KW | RELATIONSHIP_KW),
        )
    };
    if plural || singular {
        p.bump_keyword();
        if singular && p.nth(1) != EQ {
            p.eat(BINDINGS_KW);
        }
    } else {
        p.error(
            sc::EXPECTED_ELEMENTS_OR_EDGES,
            if elements {
                "expected ELEMENTS after REPEATABLE"
            } else {
                "expected EDGES after DIFFERENT"
            },
        );
        if matches!(p.current(), EDGES_KW | ELEMENTS_KW) {
            p.bump_keyword();
        }
    }
    m.complete(p, PATH_MODE);
}

fn optional_clause(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(OPTIONAL_KW);
    let kind = match p.current() {
        CALL_KW => call(p, OPTIONAL_CALL_CLAUSE),
        open @ (L_BRACE | L_PAREN) => {
            p.bump(open);
            if !matches!(p.current(), MATCH_KW | OPTIONAL_KW) {
                p.error(sc::EXPECTED_CLAUSE, "expected MATCH in the OPTIONAL block");
            }
            match_block(p);
            let close = if open == L_BRACE { R_BRACE } else { R_PAREN };
            p.expect(
                close,
                sc::EXPECTED_RBRACE_BLOCK,
                "expected the OPTIONAL block to be closed",
            );
            OPTIONAL_BLOCK
        }
        _ => {
            match_body(p);
            OPTIONAL_MATCH_CLAUSE
        }
    };
    m.complete(p, kind);
}

/// `(MATCH … | OPTIONAL …)+` inside brackets (GQL §14.4).
pub(crate) fn match_block(p: &mut Parser<'_>) {
    let done = p.nested(|p| {
        p.bracketed(|p| {
            while matches!(p.current(), MATCH_KW | OPTIONAL_KW) {
                clause(p);
            }
        });
    });
    if done.is_none() {
        p.recover();
    }
}

pub(crate) fn where_clause(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(WHERE_KW);
    expression::required(
        p,
        sc::EXPECTED_WHERE_EXPR,
        "expected expression after WHERE",
    );
    m.complete(p, WHERE_CLAUSE);
}

fn filter_clause(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(FILTER_KW);
    p.eat(WHERE_KW);
    expression::required(
        p,
        sc::EXPECTED_FILTER_EXPR,
        "expected expression after FILTER",
    );
    m.complete(p, FILTER_CLAUSE);
}

fn unwind_clause(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(UNWIND_KW);
    expression::required(
        p,
        sc::EXPECTED_UNWIND_EXPR,
        "expected expression after UNWIND",
    );
    p.expect(
        AS_KW,
        sc::EXPECTED_AS_UNWIND,
        "expected AS after UNWIND expression",
    );
    p.name(sc::EXPECTED_IDENT, "expected identifier");
    m.complete(p, UNWIND_CLAUSE);
}

/// `FOR x IN list (WITH (ORDINALITY | OFFSET) i)?`
fn for_clause(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(FOR_KW);
    p.name(sc::EXPECTED_IDENT, "expected variable after FOR");
    p.expect(
        IN_KW,
        sc::EXPECTED_IN_FOR,
        "expected IN after the FOR variable",
    );
    expression::required(p, sc::EXPECTED_UNWIND_EXPR, "expected a list after IN");
    if p.at(WITH_KW) && matches!(p.nth(1), ORDINALITY_KW | OFFSET_KW) && p.nth_name(2) {
        p.bump(WITH_KW);
        p.bump_keyword();
        p.name(sc::EXPECTED_IDENT, "expected identifier");
    }
    m.complete(p, FOR_CLAUSE);
}

fn let_clause(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(LET_KW);
    p.comma_list(let_item);
    m.complete(p, LET_CLAUSE);
}

/// `x = expr` or `VALUE x (typed? type)? = expr`
fn let_item(p: &mut Parser<'_>) {
    let m = p.start();
    let_binding(p);
    expression::required(p, sc::EXPECTED_BINOP_RHS, "expected a value");
    m.complete(p, LET_ITEM);
}

/// Everything before the value of a `LET` item.
pub(crate) fn let_binding(p: &mut Parser<'_>) {
    let typed = p.at(VALUE_KW) && p.nth(1) != EQ;
    if typed {
        p.bump(VALUE_KW);
    }
    p.name(sc::EXPECTED_IDENT, "expected variable name");
    if typed && !p.at(EQ) {
        types::optional_annotation(p);
    }
    p.expect(EQ, sc::EXPECTED_EQ_BINDING, "expected `=` and a value");
}

fn use_clause(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(USE_KW);
    catalog::object_ref(p);
    m.complete(p, USE_CLAUSE);
}

// --- Calling --------------------------------------------------------------

/// The part of a call after `OPTIONAL`; returns the kind to complete with.
fn call(p: &mut Parser<'_>, named: SyntaxKind) -> SyntaxKind {
    p.bump(CALL_KW);
    if p.at(L_BRACE) || p.at(L_PAREN) {
        if p.at(L_PAREN) {
            let m = p.start();
            p.bump(L_PAREN);
            if !p.at(R_PAREN) {
                p.comma_list(|p| p.name(sc::EXPECTED_IDENT, "expected variable"));
            }
            p.expect(R_PAREN, sc::EXPECTED_RPAREN_CALL_ARGS, "expected `)`");
            m.complete(p, SCOPE_CLAUSE);
        }
        program::block(p);
        return INLINE_CALL_CLAUSE;
    }
    catalog::procedure_ref(p);
    if p.eat(L_PAREN) {
        p.bracketed(|p| {
            if !p.at(R_PAREN) {
                p.comma_list(|p| {
                    expression::required(p, sc::EXPECTED_CALL_ARG, "expected procedure argument");
                });
            }
        });
        p.expect(
            R_PAREN,
            sc::EXPECTED_RPAREN_CALL_ARGS,
            "expected `)` to close CALL argument list",
        );
    }
    if p.at(YIELD_KW) {
        yield_clause(p);
        if p.at(WHERE_KW) {
            where_clause(p);
        }
    }
    named
}

/// `YIELD ('*' | (name (AS name)?),*)`
pub(crate) fn yield_clause(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(YIELD_KW);
    if !p.eat(STAR) {
        yield_item(p);
        // In `FROM g MATCH … YIELD a, h MATCH …` the comma starts a source.
        let source_follows = |p: &Parser<'_>| {
            let named = p.nth_free_name(1) || p.nth_double_quoted(1);
            let more = matches!(
                p.nth(2),
                MATCH_KW | OPTIONAL_KW | DOT | SLASH | L_PAREN | L_BRACE | L_BRACK
            );
            !named || more || (p.nth(1) == VARIABLE_KW && p.nth_name(2))
        };
        while p.at(COMMA) && !(p.context.in_from && p.choose(0, Reading::Source, source_follows(p)))
        {
            p.bump(COMMA);
            yield_item(p);
        }
    }
    m.complete(p, YIELD_SUBCLAUSE);
}

fn yield_item(p: &mut Parser<'_>) {
    let m = p.start();
    if p.at_identifier() {
        p.bump_any();
        alias(p);
    } else {
        p.error(sc::EXPECTED_YIELD_ITEM, "expected identifier in YIELD item");
    }
    m.complete(p, YIELD_ITEM);
}

fn alias(p: &mut Parser<'_>) {
    if p.eat(AS_KW) {
        if p.at_identifier() {
            p.bump_any();
        } else {
            p.error(sc::EXPECTED_IDENT_AFTER_AS, "expected identifier after AS");
        }
    }
}

// --- Writing --------------------------------------------------------------

fn write_clause(p: &mut Parser<'_>, kind: SyntaxKind) {
    let m = p.start();
    p.bump_keyword();
    if p.at(L_PAREN) || (p.at_name() && p.nth(1) == EQ) {
        p.comma_list(|p| pattern::pattern(p, PatternContext::Write));
    } else if kind == CREATE_CLAUSE {
        p.error(sc::EXPECTED_CREATE_PATTERN, "expected pattern after CREATE");
    } else {
        p.error(sc::EXPECTED_INSERT_PATTERN, "expected pattern after INSERT");
    }
    m.complete(p, kind);
}

fn merge_clause(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(MERGE_KW);
    if p.at(L_PAREN) || (p.at_name() && p.nth(1) == EQ) {
        pattern::pattern(p, PatternContext::Write);
    } else {
        p.error(sc::EXPECTED_MERGE_PATTERN, "expected pattern after MERGE");
    }
    while p.at(ON_KW) {
        let action = p.start();
        p.bump(ON_KW);
        if !(p.eat(CREATE_KW) || p.eat(MATCH_KW)) {
            p.error(
                sc::EXPECTED_ON_ACTION,
                "expected CREATE or MATCH after ON in MERGE action",
            );
        }
        if p.at(SET_KW) {
            set_clause(p);
        }
        action.complete(p, MERGE_ACTION);
    }
    m.complete(p, MERGE_CLAUSE);
}

fn set_clause(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(SET_KW);
    p.comma_list(set_item);
    m.complete(p, SET_CLAUSE);
}

fn set_item(p: &mut Parser<'_>) {
    let m = p.start();
    if write_target(p) {
        match p.current() {
            COLON | IS_KW => set_labels(p),
            EQ => {
                p.bump(EQ);
                expression::required(
                    p,
                    sc::EXPECTED_PROP_VALUE,
                    "expected expression for SET value",
                );
            }
            PLUS if p.nth(1) == EQ => {
                p.bump(PLUS);
                p.bump(EQ);
                expression::required(
                    p,
                    sc::EXPECTED_PROP_VALUE,
                    "expected expression for SET value",
                );
            }
            _ => p.error(
                sc::EXPECTED_SET_ITEM,
                "expected ':', '=', or '+=' in SET item",
            ),
        }
    } else {
        p.error(sc::EXPECTED_SET_ITEM, "expected SET item");
    }
    m.complete(p, SET_ITEM);
}

/// `n`, `n.p`, `n[k]`, or a parenthesised expression with such a suffix.
fn write_target(p: &mut Parser<'_>) -> bool {
    if !(p.at_name() || p.at(L_PAREN)) {
        return false;
    }
    let mut head = if p.at(L_PAREN) {
        expression::paren_expr(p)
    } else {
        let m = p.start();
        p.bump_any();
        m.complete(p, VAR_EXPR)
    };
    loop {
        if p.at(DOT) {
            head = expression::property_access(p, head);
        } else if p.at(L_BRACK) {
            let m = head.precede(p);
            p.bump(L_BRACK);
            p.bracketed(|p| {
                expression::required(p, sc::EXPECTED_INDEX_EXPR, "expected index expression");
            });
            p.expect(
                R_BRACK,
                sc::EXPECTED_RBRACK_INDEX,
                "expected ']' to close index expression",
            );
            head = m.complete(p, SUBSCRIPT_EXPR);
        } else {
            return true;
        }
    }
}

fn remove_clause(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(REMOVE_KW);
    p.comma_list(|p| {
        let item = p.start();
        if !write_target(p) {
            p.error(sc::EXPECTED_REMOVE_ITEM, "expected REMOVE item");
        } else if matches!(p.current(), COLON | IS_KW) {
            set_labels(p);
        }
        item.complete(p, REMOVE_ITEM);
    });
    m.complete(p, REMOVE_CLAUSE);
}

/// `(':' | IS) label (':' label)*`
fn set_labels(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump_keyword();
    p.key(sc::EXPECTED_LABEL, "expected label after ':'");
    while p.eat(COLON) {
        p.key(sc::EXPECTED_LABEL, "expected label after ':'");
    }
    m.complete(p, LABEL_EXPR);
}

fn delete_clause(p: &mut Parser<'_>) {
    let m = p.start();
    if !p.eat(DETACH_KW) {
        p.eat(NODETACH_KW);
    }
    p.expect(
        DELETE_KW,
        sc::EXPECTED_DELETE_AFTER_DETACH,
        "expected DELETE after DETACH",
    );
    p.comma_list(|p| {
        expression::required(
            p,
            sc::EXPECTED_DELETE_EXPR,
            "expected expression after DELETE",
        );
    });
    m.complete(p, DELETE_CLAUSE);
}

// --- Projecting -------------------------------------------------------------

/// `DISTINCT | ALL`. `ALL(` begins an expression in Cypher, so it counts as
/// a quantifier only when it is not a list predicate.
pub(crate) fn set_quantifier(p: &mut Parser<'_>) {
    let list_predicate = p.nth(1) == L_PAREN && p.nth_name(2) && p.nth(3) == IN_KW;
    if !p.eat(DISTINCT_KW) && !list_predicate {
        p.eat(ALL_KW);
    }
}

fn with_clause(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(WITH_KW);
    p.eat(DISTINCT_KW);
    let body = p.start();
    projection_items(p);
    // Cypher puts WHERE last, but both orders were accepted historically.
    if p.at(WHERE_KW) {
        where_clause(p);
    }
    if p.at(GROUP_KW) {
        group_by(p);
    }
    order_and_page(p);
    if p.at(WHERE_KW) {
        where_clause(p);
    }
    body.complete(p, RETURN_BODY);
    m.complete(p, WITH_CLAUSE);
}

fn return_clause(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(RETURN_KW);
    set_quantifier(p);
    let body = p.start();
    projection_items(p);
    if p.at(EXCLUDE_KW) {
        return_exclude(p);
    }
    if p.at(GROUP_KW) {
        group_by(p);
    }
    order_and_page(p);
    body.complete(p, RETURN_BODY);
    m.complete(p, RETURN_CLAUSE);
}

/// `SELECT items (FROM source where? group? having? order? page?)?`
fn select_clause(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(SELECT_KW);
    set_quantifier(p);
    let body = p.start();
    projection_items(p);
    if p.at(FROM_KW) {
        select_source(p);
    }
    if p.at(WHERE_KW) {
        where_clause(p);
    }
    if p.at(GROUP_KW) {
        group_by(p);
    }
    if p.at(HAVING_KW) {
        let having = p.start();
        p.bump(HAVING_KW);
        expression::required(
            p,
            sc::EXPECTED_WHERE_EXPR,
            "expected expression after HAVING",
        );
        having.complete(p, HAVING_CLAUSE);
    }
    order_and_page(p);
    body.complete(p, RETURN_BODY);
    m.complete(p, SELECT_CLAUSE);
}

/// `FROM (graph match),*` or `FROM graph? '{' query '}'`
fn select_source(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(FROM_KW);
    p.context.in_from = true;
    p.comma_list(|p| {
        // `FROM {} MATCH …` and `FROM {a: b} MATCH …` have a record.
        if !p.at(L_BRACE) || p.nth(1) == R_BRACE || p.nth(2) == COLON {
            catalog::object_ref(p);
        }
        match p.current() {
            L_BRACE => program::block(p),
            MATCH_KW | OPTIONAL_KW => clause(p),
            _ => p.error(
                sc::EXPECTED_SELECT_SOURCE,
                "expected MATCH or a nested query after FROM",
            ),
        }
    });
    p.context.in_from = false;
    m.complete(p, SELECT_SOURCE);
}

/// `('*' | item) (',' item)*`
fn projection_items(p: &mut Parser<'_>) {
    let items = p.start();
    p.comma_list(|p| {
        let item = p.start();
        if !p.eat(STAR) {
            expression::required(
                p,
                sc::EXPECTED_RETURN_EXPR,
                "expected expression in RETURN item",
            );
            alias(p);
        }
        item.complete(p, RETURN_ITEM);
    });
    items.complete(p, RETURN_ITEMS);
}

fn return_exclude(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(EXCLUDE_KW);
    p.comma_list(|p| {
        p.name(
            sc::EXPECTED_EXCLUDE_ITEM,
            "expected identifier after EXCLUDE",
        );
    });
    m.complete(p, RETURN_EXCLUDE);
}

/// `GROUP BY (expr,* | '(' ')')`
fn group_by(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(GROUP_KW);
    p.expect(
        BY_KW,
        sc::EXPECTED_BY_AFTER_GROUP,
        "expected BY after GROUP",
    );
    if p.at(L_PAREN) && p.nth(1) == R_PAREN {
        p.bump(L_PAREN);
        p.bump(R_PAREN);
    } else {
        p.comma_list(|p| {
            expression::required(
                p,
                sc::EXPECTED_GROUPBY_EXPR,
                "expected expression in GROUP BY",
            );
        });
    }
    m.complete(p, GROUP_BY);
}

/// `(ORDER BY items)? (SKIP | OFFSET n)? (LIMIT n)?`
fn order_and_page(p: &mut Parser<'_>) {
    if p.at(ORDER_KW) {
        order_by(p);
    }
    if matches!(p.current(), SKIP_KW | OFFSET_KW) {
        let m = p.start();
        let (code, message) = if p.at(OFFSET_KW) {
            (sc::EXPECTED_OFFSET_EXPR, "expected expression after OFFSET")
        } else {
            (sc::EXPECTED_SKIP_EXPR, "expected expression after SKIP")
        };
        p.bump_keyword();
        expression::required(p, code, message);
        m.complete(p, SKIP_SUBCLAUSE);
    }
    if p.at(LIMIT_KW) {
        let m = p.start();
        p.bump(LIMIT_KW);
        expression::required(
            p,
            sc::EXPECTED_LIMIT_EXPR,
            "expected expression after LIMIT",
        );
        m.complete(p, LIMIT_SUBCLAUSE);
    }
}

fn order_by(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(ORDER_KW);
    p.expect(
        BY_KW,
        sc::EXPECTED_BY_AFTER_ORDER,
        "expected BY after ORDER",
    );
    p.comma_list(|p| {
        let item = p.start();
        expression::required(
            p,
            sc::EXPECTED_ORDERBY_EXPR,
            "expected expression in ORDER BY",
        );
        if matches!(p.current(), ASC_KW | ASCENDING_KW | DESC_KW | DESCENDING_KW) {
            p.bump_keyword();
        }
        if p.at(NULLS_KW) {
            let nulls = p.start();
            p.bump(NULLS_KW);
            if !p.eat(FIRST_KW) {
                p.expect(
                    LAST_KW,
                    sc::EXPECTED_FIRST_OR_LAST_AFTER_NULLS,
                    "expected FIRST or LAST after NULLS",
                );
            }
            nulls.complete(p, NULL_ORDERING);
        }
        item.complete(p, ORDER_ITEM);
    });
    m.complete(p, ORDER_BY);
}
