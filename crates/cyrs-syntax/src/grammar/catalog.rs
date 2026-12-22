//! Catalog statements and object references (GQL §12, §17, §18).

use crate::SyntaxKind::*;
use crate::parser::{Parser, syntax_codes as sc};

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
    let graph_type = !schema && p.eat(TYPE_KW);
    program::if_exists(p, create);
    catalog_name(p, schema);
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
        || at_reference(p)
        || p.at(GRAPH_KW)
    {
        graph_type_ref(p);
    }
    if p.at(AS_KW) {
        graph_source(p);
    } else if p.at(LIKE_KW) {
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
    if p.at(VARIABLE_KW) && expression::nth_operand(p, 1) {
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
    let saved = std::mem::replace(&mut p.no_brace, true);
    if expression::primary(p).is_none() {
        p.error(
            sc::EXPECTED_OBJECT_REF,
            "expected a graph, table or schema reference",
        );
    }
    p.no_brace = saved;
}

/// `VALUE {`, `CAST (`, `PATH [` and friends start expressions, not paths.
fn at_call(p: &Parser<'_>) -> bool {
    p.at_name() && matches!(p.nth(1), L_PAREN | L_BRACK)
        || (p.at(VALUE_KW) && p.nth(1) == L_BRACE)
        || (p.at(LET_KW) && p.nth_name(1))
        || (p.at_name() && p.nth(1) == STRING_LITERAL)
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
    while p.at(SLASH) {
        p.bump(SLASH);
        if at_segment(p) {
            p.bump_any();
            segments += 1;
        } else {
            // A lone `/` is the root schema.
            if segments > 0 {
                p.error(sc::EXPECTED_IDENT, "expected identifier after `/`");
            }
            break;
        }
    }
    if absolute || segments > 0 {
        path.complete(p, PATH_IDENT);
    } else {
        path.abandon(p);
    }
    // `/dir/schema graph` and `$$schema graph`: the name follows directly.
    if at_segment(p) {
        p.bump_any();
    }
    dotted_names(p);
    m.complete(p, CATALOG_REF);
}

fn at_segment(p: &Parser<'_>) -> bool {
    p.nth_free_name(0) || p.nth_double_quoted(0)
}

fn dotted_names(p: &mut Parser<'_>) {
    while p.eat(DOT) {
        p.key(sc::EXPECTED_IDENT, "expected identifier after `.`");
    }
}

/// Procedure in a `CALL`: `ns.name`, or any catalog path.
pub(crate) fn procedure_ref(p: &mut Parser<'_>) {
    let m = p.start();
    if at_reference(p) {
        if p.at_identifier() {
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
