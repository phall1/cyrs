//! Catalog statements and object references (GQL §12, §17, §18).

use crate::SyntaxKind::*;
use crate::parser::{Parser, Reading, syntax_codes as sc};

use super::{expression, program, types};

/// `CREATE` or `DROP` of a schema, graph or graph type. `CREATE graph = …`
/// and `CREATE (n)` are Cypher pattern creation instead.
pub(crate) fn at_catalog_statement(p: &Parser<'_>) -> bool {
    match p.current() {
        DROP_KW => true,
        CREATE_KW => {
            matches!(p.nth(1), GRAPH_KW | SCHEMA_KW | PROPERTY_KW | OR_KW) && p.nth(2) != EQ
        }
        _ => false,
    }
}

pub(crate) fn catalog_statement(p: &mut Parser<'_>) {
    let m = p.start();
    let create = p.at(CREATE_KW);
    p.bump_keyword();
    if create && p.eat(OR_KW) {
        p.expect(
            REPLACE_KW,
            sc::EXPECTED_CATALOG_OBJECT,
            "expected REPLACE after OR",
        );
    }
    p.eat(PROPERTY_KW);
    let schema = p.at(SCHEMA_KW);
    if !schema && !p.at(GRAPH_KW) {
        p.error(
            sc::EXPECTED_CATALOG_OBJECT,
            "expected SCHEMA, GRAPH or GRAPH TYPE",
        );
        m.complete(p, CATALOG_DROP_STMT);
        return;
    }
    p.bump_keyword();
    let graph_type = !schema && at_graph_type(p, create) && p.eat(TYPE_KW);
    program::if_exists(p, create);
    p.context.in_create = create && !schema && !graph_type;
    catalog_name(p, schema);
    p.context.in_create = false;
    let kind = match (create, schema, graph_type) {
        (false, ..) => CATALOG_DROP_STMT,
        (_, true, _) => CATALOG_CREATE_SCHEMA_STMT,
        (_, _, true) => {
            graph_type_source(p);
            CATALOG_CREATE_GRAPH_TYPE_STMT
        }
        _ => {
            graph_definition(p);
            CATALOG_CREATE_GRAPH_STMT
        }
    };
    m.complete(p, kind);
}

/// `TYPE name`. A graph can have that name too, as in `CREATE GRAPH type ANY`
/// or `CREATE GRAPH type t`.
fn at_graph_type(p: &Parser<'_>, create: bool) -> bool {
    let schema = matches!(
        p.nth(1),
        SLASH | DOT_DOT | SUBST_PARAM | HOME_SCHEMA_KW | CURRENT_SCHEMA_KW
    ) || (p.nth(1) == DOT && p.nth(2) == SLASH);
    let end = after_dots(p, 1);
    let source = matches!(p.nth(end), AS_KW | LIKE_KW | COPY_KW | L_BRACE);
    let named = schema || nth_segment(p, 1) || p.nth(1) == IF_KW || (end > 1 && source);
    let typed = types::nth_annotation(p, 1, GRAPH_KW)
        || (create && !schema && ends(p, after_dots(p, 2)))
        || (create && p.nth(1) == SUBST_PARAM && ends(p, 2));
    p.at(TYPE_KW) && p.choose(0, Reading::GraphType, named && !typed)
}

/// Where the dotted names end that go on `n` tokens ahead.
fn after_dots(p: &Parser<'_>, mut n: usize) -> usize {
    while p.nth(n) == DOT {
        n += 2;
    }
    n
}

/// The statement ends `n` tokens ahead.
fn ends(p: &Parser<'_>, n: usize) -> bool {
    let next = p.nth(n);
    super::clause::CLAUSE_START.contains(next)
        || matches!(
            next,
            EOF | SEMI | R_BRACE | NEXT_KW | SESSION_KW | COMMIT_KW | ROLLBACK_KW
        )
}

fn catalog_name(p: &mut Parser<'_>, schema: bool) {
    let m = p.start();
    if at_reference(p) {
        reference_path(p);
    } else {
        let what = if schema {
            "expected schema path or identifier"
        } else {
            "expected graph name (identifier or `/path`)"
        };
        p.error(sc::EXPECTED_IDENT, what);
    }
    m.complete(p, GRAPH_NAME);
}

/// The type of a new graph, then `AS COPY OF` its contents.
fn graph_definition(p: &mut Parser<'_>) {
    if p.at(LIKE_KW) {
        graph_source(p);
    } else if matches!(p.current(), DOUBLE_COLON | TYPED_KW | ANY_KW | L_BRACE)
        || p.at(GRAPH_KW)
        || (at_reference(p) && p.choose(0, Reading::TypeName, true))
    {
        graph_type_ref(p);
    }
    if p.at(AS_KW) || p.at(LIKE_KW) {
        graph_source(p);
    }
}

fn graph_type_ref(p: &mut Parser<'_>) {
    let m = p.start();
    let annotated = types::eat_typed(p);
    if p.eat(ANY_KW) {
        p.eat(PROPERTY_KW);
        p.eat(GRAPH_KW);
    } else {
        let qualified =
            matches!(p.current(), PROPERTY_KW | GRAPH_KW) && matches!(p.nth(1), GRAPH_KW | L_BRACE);
        if qualified {
            p.eat(PROPERTY_KW);
            p.eat(GRAPH_KW);
        }
        if p.at(L_BRACE) {
            types::graph_type_body(p);
        } else if at_reference(p) {
            reference_path(p);
        } else {
            let what = if annotated {
                "expected graph-type name or inline literal"
            } else {
                "expected graph type"
            };
            p.error(sc::EXPECTED_IDENT, what);
        }
    }
    m.complete(p, GRAPH_TYPE_REF);
}

/// `LIKE graph` or `AS COPY OF graph`.
fn graph_source(p: &mut Parser<'_>) {
    let m = p.start();
    if !p.eat(LIKE_KW) {
        p.bump(AS_KW);
        copy_of(p);
    }
    object_ref(p);
    m.complete(p, GRAPH_SOURCE);
}

fn copy_of(p: &mut Parser<'_>) {
    p.expect(COPY_KW, sc::EXPECTED_IDENT, "expected `COPY` after `AS`");
    p.expect(OF_KW, sc::EXPECTED_IDENT, "expected `OF` after `AS COPY`");
}

/// `AS? COPY OF type | LIKE graph | AS? '{' … '}'` (GQL §12.6).
fn graph_type_source(p: &mut Parser<'_>) {
    let m = p.start();
    if p.eat(LIKE_KW) {
        object_ref(p);
    } else {
        p.eat(AS_KW);
        if p.at(L_BRACE) {
            types::graph_type_body(p);
        } else {
            copy_of(p);
            object_ref(p);
        }
    }
    m.complete(p, GRAPH_SOURCE);
}

// --- References (GQL §11, §17) -------------------------------------------

/// A graph, table or schema: a catalog path, or an expression that yields
/// one. `USE a.b` stays a path; whether `a` is a variable is up to name
/// resolution.
pub(crate) fn object_ref(p: &mut Parser<'_>) {
    let is_name = program::binding_keywords(p, 1).is_some();
    if p.at(VARIABLE_KW) && expression::nth_operand(p, 1) && !is_name {
        let m = p.start();
        p.bump(VARIABLE_KW);
        reference_expression(p);
        m.complete(p, CATALOG_REF);
    } else if at_reference(p) && !at_call(p) {
        reference_path(p);
    } else {
        reference_expression(p);
    }
}

fn reference_expression(p: &mut Parser<'_>) {
    let saved = (p.context.no_brace, p.context.in_object);
    (p.context.no_brace, p.context.in_object) = (true, false);
    if expression::primary(p).is_none() {
        p.error(
            sc::EXPECTED_OBJECT_REF,
            "expected a graph, table or schema reference",
        );
    }
    (p.context.no_brace, p.context.in_object) = saved;
}

/// `VALUE {`, `CAST (`, `PATH [` and friends start expressions, not paths.
fn at_call(p: &Parser<'_>) -> bool {
    p.at_name() && matches!(p.nth(1), L_PAREN | L_BRACK)
        || (p.at(VALUE_KW) && p.nth(1) == L_BRACE)
        || (p.at(RECORD_KW) && p.nth(1) == L_BRACE && !expression::block_follows(p, 1))
        || (p.at(LET_KW) && p.nth_name(1))
        || (p.at_name() && !at_schema(p) && p.nth(1) == STRING_LITERAL)
}

fn at_schema(p: &Parser<'_>) -> bool {
    matches!(p.current(), HOME_SCHEMA_KW | CURRENT_SCHEMA_KW)
}

fn at_reference(p: &Parser<'_>) -> bool {
    p.at_identifier() || matches!(p.current(), SLASH | DOT | DOT_DOT | SUBST_PARAM)
}

/// Schema prefix, then dotted names:
/// `(('/' | '..' ('/' '..')* | '.' | HOME_SCHEMA | $$p) '/'?)? name ('/' name)* ('.' name)*`
fn reference_path(p: &mut Parser<'_>) {
    let m = p.start();
    let mut absolute = false;
    match p.current() {
        DOT_DOT => {
            p.bump(DOT_DOT);
            while p.at(SLASH) && p.nth(1) == DOT_DOT {
                p.bump(SLASH);
                p.bump(DOT_DOT);
            }
            if p.at(SLASH) {
                absolute = true;
            } else {
                p.error(sc::EXPECTED_OBJECT_REF, "expected `/` after `..`");
            }
        }
        DOT | SUBST_PARAM | HOME_SCHEMA_KW | CURRENT_SCHEMA_KW => p.bump_keyword(),
        HOME_GRAPH_KW | HOME_PROPERTY_GRAPH_KW | CURRENT_GRAPH_KW | CURRENT_PROPERTY_GRAPH_KW => {
            p.bump_keyword();
            m.complete(p, CATALOG_REF);
            return;
        }
        SLASH => absolute = true,
        _ => {
            p.bump_any();
            dotted_names(p);
            m.complete(p, CATALOG_REF);
            return;
        }
    }
    let path = p.start();
    let mut segments = 0;
    // A lone `/` is the root schema; `/ /g` is graph `g` in it.
    while p.at(SLASH) {
        let is_root = absolute && segments == 0;
        let ends = if is_root {
            // `AT / TABLE t = …`
            !p.context.in_create && program::binding_keywords(p, 1).is_some()
        } else {
            p.context.in_object && nth_operand(p, 1)
        };
        let named = nth_segment(p, 1) && p.choose(1, Reading::PathName, !ends);
        if !named && !is_root {
            // `$$t / 2` is a division.
            let next = p.nth(1);
            if next == EOF || (super::clause::CLAUSE_START.contains(next) && next != LET_KW) {
                p.bump(SLASH);
                p.error(sc::EXPECTED_IDENT, "expected identifier after `/`");
            }
            break;
        }
        p.bump(SLASH);
        if named {
            p.bump_any();
            segments += 1;
        } else if !(p.at(SLASH) && nth_segment(p, 1)) {
            break;
        }
    }
    if absolute || segments > 0 {
        path.complete(p, PATH_IDENT);
    } else {
        path.abandon(p);
    }
    // `/dir/schema graph` and `$$schema graph`: the name follows directly.
    let done =
        program::binding_keywords(p, 0).is_some() || (p.context.in_object && nth_operand(p, 0));
    // `CREATE GRAPH ./g t` and `CREATE GRAPH /s/g t`: `t` is its type.
    let is_type = !absolute || (p.context.in_create && ends(p, after_dots(p, 1)));
    let likely = !done && (segments == 0 || !is_type);
    if nth_segment(p, 0) && p.choose(0, Reading::PathName, likely) {
        p.bump_any();
    }
    dotted_names(p);
    m.complete(p, CATALOG_REF);
}

/// The token `n` ahead can be part of a path.
pub(crate) fn nth_segment(p: &Parser<'_>, n: usize) -> bool {
    p.nth_free_name(n) || p.nth_double_quoted(n)
}

/// The token `n` ahead starts an operand, as in `$$t / GRAPH $$g` and
/// `$$t / f(1)`, although it could be part of a path.
pub(crate) fn nth_operand(p: &Parser<'_>, n: usize) -> bool {
    match (p.nth(n), p.nth(n + 1)) {
        (_, SUBST_PARAM | L_PAREN) | (PROPERTY_KW, GRAPH_KW) | (BINDING_KW, TABLE_KW) => true,
        (GRAPH_KW | TABLE_KW, _) => expression::object_follows(p, n + 1),
        _ => false,
    }
}

fn dotted_names(p: &mut Parser<'_>) {
    // In `CREATE GRAPH g ./t` and `CREATE GRAPH g .t` the type starts there.
    while p.at(DOT) && p.nth(1) != SLASH && !(p.context.in_create && ends(p, 2)) {
        p.bump(DOT);
        p.key(sc::EXPECTED_IDENT, "expected identifier after `.`");
    }
}

/// Procedure in a `CALL`: `ns.name`, or any catalog path.
pub(crate) fn procedure_ref(p: &mut Parser<'_>) {
    let m = p.start();
    if at_reference(p) {
        if p.at_identifier() && !at_schema(p) {
            p.bump_any();
            dotted_names(p);
        } else {
            reference_path(p);
        }
    } else {
        p.error(
            sc::EXPECTED_PROCEDURE_NAME,
            "expected procedure name after CALL",
        );
    }
    m.complete(p, PROCEDURE_NAME);
}
