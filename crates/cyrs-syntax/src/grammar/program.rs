//! Programs: sessions, transactions, procedures and blocks (GQL §6-9).

use crate::SyntaxKind::*;
use crate::parser::{Parser, Reading, syntax_codes as sc};

use super::clause::CLAUSE_START;
use super::{catalog, clause, expression, types};

/// `item ((';' | NEXT)? item)*`
pub(crate) fn source_file(p: &mut Parser<'_>) {
    let m = p.start();
    if !p.at_end() && !p.at(SEMI) && !at_item(p) {
        p.error(sc::EXPECTED_STATEMENT, "expected statement");
        p.recover();
    }
    while !p.at_end() {
        if !p.eat(SEMI) {
            p.segment(items);
        }
    }
    p.finish_skipped();
    m.complete(p, SOURCE_FILE);
}

/// Items up to a `;`.
fn items(p: &mut Parser<'_>) {
    while !p.at_end() && !p.at(SEMI) {
        let before = p.position();
        item(p);
        if !p.at_end() && !p.at(SEMI) && !at_item(p) {
            p.error(
                sc::EXPECTED_SEMICOLON_OR_EOF,
                "expected ';' or end of input",
            );
            p.recover();
        }
        if p.position() == before {
            let err = p.start();
            p.error(sc::UNEXPECTED_TOKEN, "unexpected token");
            p.bump_any();
            err.complete(p, ERROR);
        }
    }
}

fn at_item(p: &Parser<'_>) -> bool {
    nth_statement_start(p, 0)
        || matches!(
            p.current(),
            UNION_KW | SESSION_KW | START_KW | COMMIT_KW | ROLLBACK_KW
        )
}

fn item(p: &mut Parser<'_>) {
    match p.current() {
        SESSION_KW => session_command(p),
        START_KW => start_transaction(p),
        COMMIT_KW | ROLLBACK_KW => {
            let m = p.start();
            let kind = if p.at(COMMIT_KW) {
                COMMIT_STMT
            } else {
                ROLLBACK_STMT
            };
            p.bump_keyword();
            m.complete(p, kind);
        }
        _ => statement(p),
    }
}

/// Whether the token `n` ahead can begin a procedure body.
pub(crate) fn nth_statement_start(p: &Parser<'_>, n: usize) -> bool {
    let kind = p.nth(n);
    CLAUSE_START.contains(kind)
        || matches!(kind, L_BRACE | NEXT_KW | AT_KW)
        || binding_keywords(p, n).is_some()
}

/// Procedure body (GQL §9.2):
/// `AT schema? binding* query (NEXT (YIELD items)? query)*`
pub(crate) fn statement(p: &mut Parser<'_>) {
    let m = p.start();
    if p.at(AT_KW) {
        let at = p.start();
        p.bump(AT_KW);
        catalog::object_ref(p);
        at.complete(p, AT_SCHEMA_CLAUSE);
    }
    while let Some(keywords) = binding_keywords(p, 0) {
        binding_definition(p, keywords);
    }
    if p.at(NEXT_KW) {
        p.error(sc::EXPECTED_STATEMENT, "expected a query before NEXT");
    } else {
        composite_query(p);
    }
    while p.at(NEXT_KW) {
        let next = p.start();
        p.bump(NEXT_KW);
        if p.at(YIELD_KW) {
            clause::yield_clause(p);
        }
        if p.at_end() {
            p.error(sc::EXPECTED_STATEMENT, "expected a query after NEXT");
        } else {
            composite_query(p);
        }
        next.complete(p, NEXT_TAIL);
    }
    m.complete(p, STATEMENT);
}

/// Number of tokens in a `GRAPH | PROPERTY GRAPH | TABLE | BINDING TABLE |
/// VALUE` prefix that defines a variable, if there is one `n` ahead.
pub(crate) fn binding_keywords(p: &Parser<'_>, n: usize) -> Option<usize> {
    let len = match (p.nth(n), p.nth(n + 1)) {
        (PROPERTY_KW, GRAPH_KW) | (BINDING_KW, TABLE_KW) => 2,
        (GRAPH_KW | TABLE_KW | VALUE_KW, _) => 1,
        _ => return None,
    };
    // The last word can be the name of the variable, and so can `GRAPH` or
    // `TABLE`: only what follows tells.
    let name = n + len;
    let defines = p.nth(name + 1) == EQ || types::nth_annotation(p, name + 1, p.nth(name - 1));
    let likely = p.nth_free_name(name) && defines;
    (likely && p.choose(n, Reading::Definition, true)).then_some(len)
}

/// `(GRAPH | TABLE | VALUE) name (typed? type)? '=' initializer` (GQL §10).
fn binding_definition(p: &mut Parser<'_>, keywords: usize) {
    let m = p.start();
    for _ in 1..keywords {
        p.bump_keyword();
    }
    let kind = p.current();
    p.bump_keyword();
    p.name(sc::EXPECTED_IDENT, "expected variable name");
    initializer(p, kind);
    m.complete(p, BINDING_DEF);
}

/// `(typed? type)? '=' value`, shared by definitions and session parameters.
fn initializer(p: &mut Parser<'_>, kind: crate::SyntaxKind) {
    if !p.at(EQ) {
        types::optional_annotation(p);
    }
    p.expect(EQ, sc::EXPECTED_EQ_BINDING, "expected `=` and a value");
    let saved = std::mem::replace(&mut p.context.in_definition, true);
    match kind {
        TABLE_KW if p.at(L_BRACE) && expression::block_follows(p, 0) => block(p),
        GRAPH_KW | TABLE_KW => catalog::object_ref(p),
        _ => expression::required(p, sc::EXPECTED_SESSION_VALUE_EXPR, "expected a value"),
    }
    p.context.in_definition = saved;
}

/// Linear queries joined by set operators (GQL §14.2).
fn composite_query(p: &mut Parser<'_>) {
    linear_query(p);
    while matches!(
        p.current(),
        UNION_KW | EXCEPT_KW | INTERSECT_KW | OTHERWISE_KW
    ) {
        let m = p.start();
        p.bump_keyword();
        if !p.eat(DISTINCT_KW) {
            p.eat(ALL_KW);
        }
        linear_query(p);
        m.complete(p, UNION_TAIL);
    }
}

fn linear_query(p: &mut Parser<'_>) {
    let before = p.position();
    loop {
        if p.at(L_BRACE) {
            block(p);
        } else if p.at_ts(&CLAUSE_START) {
            clause::clause(p);
        } else {
            break;
        }
    }
    if p.position() == before {
        p.error(
            sc::EXPECTED_CLAUSE,
            "expected a clause (MATCH/WITH/RETURN/...)",
        );
    }
}

/// `'{' procedure-body '}'`
pub(crate) fn block(p: &mut Parser<'_>) {
    let m = p.start();
    if p.expect(L_BRACE, sc::EXPECTED_BLOCK, "expected `{` to open a block") {
        if p.nested(|p| p.bracketed(statement)).is_none() {
            p.recover();
        }
        p.expect(
            R_BRACE,
            sc::EXPECTED_RBRACE_BLOCK,
            "expected '}' to close the block",
        );
    }
    m.complete(p, PROCEDURE_BLOCK);
}

// --- Sessions (GQL §7) -------------------------------------------------

fn session_command(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(SESSION_KW);
    let kind = match p.current() {
        SET_KW => {
            p.bump(SET_KW);
            session_set(p);
            SESSION_SET_STMT
        }
        RESET_KW => {
            p.bump(RESET_KW);
            session_reset_target(p);
            SESSION_RESET_STMT
        }
        CLOSE_KW => {
            p.bump(CLOSE_KW);
            SESSION_CLOSE_STMT
        }
        _ => {
            p.error(
                sc::EXPECTED_SET_AFTER_SESSION,
                "expected SET, RESET or CLOSE after SESSION",
            );
            SESSION_SET_STMT
        }
    };
    m.complete(p, kind);
}

fn session_set(p: &mut Parser<'_>) {
    let m = p.start();
    let kind = match p.current() {
        SCHEMA_KW => {
            p.bump(SCHEMA_KW);
            catalog::object_ref(p);
            SESSION_SET_SCHEMA_VARIANT
        }
        GRAPH_KW | PROPERTY_KW => {
            if p.eat(PROPERTY_KW) && !p.at(GRAPH_KW) {
                p.error(
                    sc::EXPECTED_SESSION_SET_TARGET,
                    "expected GRAPH after PROPERTY in SESSION SET PROPERTY GRAPH",
                );
            }
            p.eat(GRAPH_KW);
            if at_parameter_definition(p) {
                session_parameter(p, GRAPH_KW);
            } else {
                catalog::object_ref(p);
            }
            SESSION_SET_GRAPH_VARIANT
        }
        BINDING_KW | TABLE_KW => {
            p.eat(BINDING_KW);
            p.expect(TABLE_KW, sc::EXPECTED_SESSION_SET_TARGET, "expected TABLE");
            session_parameter(p, TABLE_KW);
            SESSION_SET_TABLE_VARIANT
        }
        TIME_KW => {
            p.bump(TIME_KW);
            p.expect(
                ZONE_KW,
                sc::EXPECTED_ZONE_AFTER_TIME,
                "expected ZONE after TIME in SESSION SET TIME ZONE",
            );
            p.expect(
                STRING_LITERAL,
                sc::EXPECTED_TIME_ZONE_LITERAL,
                "expected string literal time zone after TIME ZONE",
            );
            SESSION_SET_TIME_ZONE_VARIANT
        }
        VALUE_KW => {
            p.bump(VALUE_KW);
            session_parameter(p, VALUE_KW);
            SESSION_SET_VALUE_VARIANT
        }
        _ => {
            p.error(
                sc::EXPECTED_SESSION_SET_TARGET,
                "expected SCHEMA, GRAPH, TABLE, VALUE or TIME ZONE after SESSION SET",
            );
            m.abandon(p);
            return;
        }
    };
    m.complete(p, kind);
}

/// `IF NOT EXISTS $p …`, or `$p` followed by a type or `=`. A lone `$p`
/// names the graph instead.
fn at_parameter_definition(p: &Parser<'_>) -> bool {
    p.at(IF_KW) || (p.at(PARAM) && !matches!(p.nth(1), EOF | SEMI | DOT | SESSION_KW))
}

fn session_parameter(p: &mut Parser<'_>, kind: crate::SyntaxKind) {
    if_exists(p, true);
    p.expect(
        PARAM,
        sc::EXPECTED_PARAM_IN_SESSION_VALUE,
        "expected `$param` in SESSION SET",
    );
    initializer(p, kind);
}

/// `IF NOT EXISTS` when `negated`, else `IF EXISTS`; optional.
pub(crate) fn if_exists(p: &mut Parser<'_>, negated: bool) {
    if p.eat(IF_KW) {
        if negated {
            p.expect(
                NOT_KW,
                sc::EXPECTED_SESSION_SET_TARGET,
                "expected NOT EXISTS after IF",
            );
        }
        p.expect(
            EXISTS_KW,
            sc::EXPECTED_SESSION_SET_TARGET,
            "expected EXISTS",
        );
    }
}

fn session_reset_target(p: &mut Parser<'_>) {
    match p.current() {
        ALL_KW => {
            p.bump(ALL_KW);
            if !p.eat(PARAMETERS_KW) {
                p.expect(
                    CHARACTERISTICS_KW,
                    sc::EXPECTED_SESSION_COMMAND,
                    "expected PARAMETERS or CHARACTERISTICS after ALL",
                );
            }
        }
        PARAMETERS_KW | CHARACTERISTICS_KW | SCHEMA_KW | GRAPH_KW | PARAM => p.bump_keyword(),
        PROPERTY_KW => {
            p.bump(PROPERTY_KW);
            p.expect(GRAPH_KW, sc::EXPECTED_SESSION_COMMAND, "expected GRAPH");
        }
        TIME_KW => {
            p.bump(TIME_KW);
            p.expect(
                ZONE_KW,
                sc::EXPECTED_ZONE_AFTER_TIME,
                "expected ZONE after TIME",
            );
        }
        PARAMETER_KW => {
            p.bump(PARAMETER_KW);
            p.expect(PARAM, sc::EXPECTED_SESSION_COMMAND, "expected `$param`");
        }
        _ => {}
    }
}

// --- Transactions (GQL §8) ----------------------------------------------

fn start_transaction(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump(START_KW);
    p.expect(
        TRANSACTION_KW,
        sc::EXPECTED_TRANSACTION,
        "expected TRANSACTION after START",
    );
    if p.at(READ_KW) {
        p.comma_list(|p| {
            p.expect(
                READ_KW,
                sc::EXPECTED_TRANSACTION,
                "expected READ ONLY or READ WRITE",
            );
            if !p.eat(ONLY_KW) {
                p.expect(
                    WRITE_KW,
                    sc::EXPECTED_TRANSACTION,
                    "expected ONLY or WRITE after READ",
                );
            }
        });
    }
    m.complete(p, START_TRANSACTION_STMT);
}
