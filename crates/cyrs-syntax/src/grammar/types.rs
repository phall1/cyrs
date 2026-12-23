//! Value types and graph types (GQL §18).

use crate::SyntaxKind::*;
use crate::parser::{CompletedMarker, Parser, Reading, syntax_codes as sc};

use super::expression;

/// `'::' | TYPED`
pub(crate) fn eat_typed(p: &mut Parser<'_>) -> bool {
    p.eat(DOUBLE_COLON) || p.eat(TYPED_KW)
}

/// `(typed? type)?` in front of an initializer.
pub(crate) fn optional_annotation(p: &mut Parser<'_>) {
    if eat_typed(p) || at_type(p) {
        required(p, sc::EXPECTED_TYPE, "expected a type");
    }
}

/// Whether the token `n` ahead starts the type of a graph, table or value.
pub(crate) fn nth_annotation(p: &Parser<'_>, n: usize, kind: crate::SyntaxKind) -> bool {
    let literal = match (p.nth(n), p.nth(n + 1)) {
        (DOUBLE_COLON | TYPED_KW, _) => return true,
        (GRAPH_KW, L_BRACE) => Some(GRAPH_KW),
        (TABLE_KW, L_BRACE) => Some(TABLE_KW),
        (PROPERTY_KW, GRAPH_KW) if p.nth(n + 2) == L_BRACE => Some(GRAPH_KW),
        (BINDING_KW, TABLE_KW) if p.nth(n + 2) == L_BRACE => Some(TABLE_KW),
        _ => None,
    };
    if kind != VALUE_KW {
        return literal == Some(kind) || (kind == GRAPH_KW && p.nth(n) == ANY_KW);
    }
    literal.is_some()
        || matches!(p.nth(n), L_PAREN | L_BRACE | NULL_KW)
        || matches!(p.nth(n), NODE_KW | VERTEX_KW | EDGE_KW | RELATIONSHIP_KW)
        || matches!(p.nth(n), DIRECTED_KW | UNDIRECTED_KW)
        || (p.nth(n) == PROPERTY_KW && p.nth(n + 1) == VALUE_KW)
        || (p.nth_name(n) && (!p.nth_free_name(n) || p.nth(n + 1) == EQ))
}

pub(crate) fn required(p: &mut Parser<'_>, code: u16, message: &str) {
    if value_type(p).is_none() {
        p.error(code, message);
    }
}

fn at_type(p: &Parser<'_>) -> bool {
    p.at_name() || matches!(p.current(), L_PAREN | L_BRACE | NULL_KW)
}

/// A value type with its postfix forms: `T LIST`, `T[]`-style bounds,
/// `T NOT NULL` and `T | U`.
pub(crate) fn value_type(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    p.nested(type_with_postfix).flatten()
}

fn type_with_postfix(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    let mut lhs = type_atom(p)?;
    loop {
        if matches!(p.current(), LIST_KW | ARRAY_KW) {
            let m = lhs.precede(p);
            p.bump_keyword();
            list_bound(p);
            not_null(p);
            lhs = m.complete(p, LIST_TYPE);
        } else if p.at(PIPE) && !p.context.no_pipe {
            let m = lhs.precede(p);
            p.bump(PIPE);
            required(p, sc::EXPECTED_TYPE, "expected a type after `|`");
            lhs = m.complete(p, UNION_TYPE);
        } else {
            return Some(lhs);
        }
    }
}

fn type_atom(p: &mut Parser<'_>) -> Option<CompletedMarker> {
    if !at_type(p) {
        return None;
    }
    let m = p.start();
    let kind = match p.current() {
        ANY_KW => any_type(p),
        PROPERTY_KW if p.nth(1) == VALUE_KW => {
            p.bump(PROPERTY_KW);
            p.bump(VALUE_KW);
            TYPE_NAME
        }
        LIST_KW | ARRAY_KW => {
            p.bump_keyword();
            if opens_angle(p) && p.eat(LT) {
                p.bracketed(|p| required(p, sc::EXPECTED_TYPE, "expected an element type"));
                close_angle(p);
            } else if p.eat(OF_KW) {
                required(p, sc::EXPECTED_TYPE, "expected an element type");
            }
            list_bound(p);
            LIST_TYPE
        }
        RECORD_KW => {
            p.bump(RECORD_KW);
            // `VALUE a = b IS :: RECORD { FINISH }`
            let is_query = p.context.in_definition
                && expression::block_follows(p, 0)
                && expression::ends_statement(p, 0);
            if p.at(L_BRACE) && p.choose(0, Reading::TypeBody, !is_query) {
                fields(p);
            }
            RECORD_TYPE
        }
        L_BRACE => {
            fields(p);
            RECORD_TYPE
        }
        BINDING_KW | TABLE_KW => {
            p.eat(BINDING_KW);
            p.expect(TABLE_KW, sc::EXPECTED_TYPE, "expected TABLE after BINDING");
            fields(p);
            TABLE_TYPE
        }
        GRAPH_KW | PROPERTY_KW => {
            p.eat(PROPERTY_KW);
            p.expect(GRAPH_KW, sc::EXPECTED_TYPE, "expected GRAPH after PROPERTY");
            graph_type_body(p);
            GRAPH_TYPE
        }
        _ if at_element_type(p) => element_type(p),
        _ => {
            named_type(p);
            TYPE_NAME
        }
    };
    not_null(p);
    Some(m.complete(p, kind))
}

fn any_type(p: &mut Parser<'_>) -> crate::SyntaxKind {
    p.bump(ANY_KW);
    // `VALUE a = x IS :: ANY VALUE b = y`: the next definition.
    if super::program::binding_keywords(p, 0).is_some() {
        return TYPE_NAME;
    }
    match p.current() {
        PROPERTY_KW if p.nth(1) == GRAPH_KW => {
            p.bump(PROPERTY_KW);
            p.bump(GRAPH_KW);
            GRAPH_TYPE
        }
        GRAPH_KW => {
            p.bump(GRAPH_KW);
            GRAPH_TYPE
        }
        NODE_KW | VERTEX_KW => {
            p.bump_keyword();
            NODE_TYPE
        }
        EDGE_KW | RELATIONSHIP_KW => {
            p.bump_keyword();
            EDGE_TYPE
        }
        RECORD_KW => {
            p.bump(RECORD_KW);
            RECORD_TYPE
        }
        _ => {
            p.eat(PROPERTY_KW);
            p.eat(VALUE_KW);
            if !(opens_angle(p) && p.eat(LT)) {
                return TYPE_NAME;
            }
            // Alternatives are siblings here, so `|` must not nest them.
            let saved = std::mem::replace(&mut p.context.no_pipe, true);
            required(p, sc::EXPECTED_TYPE, "expected a type");
            while p.eat(PIPE) {
                required(p, sc::EXPECTED_TYPE, "expected a type after `|`");
            }
            p.context.no_pipe = saved;
            close_angle(p);
            UNION_TYPE
        }
    }
}

/// Predefined types, including the multi-word and parameterised ones. An
/// unknown single word is accepted and left to the type checker.
fn named_type(p: &mut Parser<'_>) {
    match p.current() {
        NULL_KW => p.bump(NULL_KW),
        DOUBLE_KW => {
            p.bump(DOUBLE_KW);
            p.eat(PRECISION_KW);
        }
        SIGNED_KW | UNSIGNED_KW | SMALL_KW | BIG_KW => {
            p.bump_keyword();
            if matches!(p.current(), SMALL_KW | BIG_KW) {
                p.bump_keyword();
            }
            let integer = p.text().get(..7).unwrap_or_default();
            if p.at(INTEGER_KW) || (p.at_name() && integer.eq_ignore_ascii_case("INTEGER")) {
                p.bump_any();
                precision(p);
            } else {
                p.error(sc::EXPECTED_TYPE, "expected INTEGER");
            }
        }
        LOCAL_KW | ZONED_KW => {
            p.bump_keyword();
            if !p.eat(DATETIME_KW) {
                p.expect(TIME_KW, sc::EXPECTED_TYPE, "expected DATETIME or TIME");
            }
        }
        TIME_KW | TIMESTAMP_KW => {
            p.bump_keyword();
            if matches!(p.current(), WITH_KW | WITHOUT_KW) && p.nth(1) == TIME_KW {
                p.bump_keyword();
                p.bump(TIME_KW);
                p.expect(ZONE_KW, sc::EXPECTED_ZONE_AFTER_TIME, "expected ZONE");
            }
        }
        DURATION_KW => {
            p.bump(DURATION_KW);
            if p.eat(L_PAREN) {
                duration_qualifier(p);
                p.expect(R_PAREN, sc::EXPECTED_TYPE, "expected `)`");
            }
        }
        _ => {
            p.bump_any();
            precision(p);
        }
    }
}

/// `'(' n (',' n)* ')'`
fn precision(p: &mut Parser<'_>) {
    if p.at(L_PAREN) && p.nth(1) == INT_LITERAL {
        p.bump(L_PAREN);
        p.comma_list(|p| {
            p.expect(
                INT_LITERAL,
                sc::EXPECTED_TYPE,
                "expected a length or precision",
            );
        });
        p.expect(R_PAREN, sc::EXPECTED_TYPE, "expected `)`");
    }
}

/// `YEAR TO MONTH | DAY TO SECOND`
pub(crate) fn duration_qualifier(p: &mut Parser<'_>) {
    let m = p.start();
    let end = if p.eat(YEAR_KW) {
        MONTH_KW
    } else {
        p.expect(
            DAY_KW,
            sc::EXPECTED_TYPE,
            "expected YEAR TO MONTH or DAY TO SECOND",
        );
        SECOND_KW
    };
    p.expect(TO_KW, sc::EXPECTED_TYPE, "expected TO");
    p.expect(end, sc::EXPECTED_TYPE, "expected MONTH or SECOND");
    m.complete(p, DURATION_QUALIFIER);
}

fn list_bound(p: &mut Parser<'_>) {
    if p.at(L_BRACK) && p.nth(1) == INT_LITERAL && p.nth(2) == R_BRACK {
        p.bump(L_BRACK);
        p.bump(INT_LITERAL);
        p.bump(R_BRACK);
    }
}

fn not_null(p: &mut Parser<'_>) {
    if p.at(NOT_KW) && p.nth(1) == NULL_KW {
        p.bump(NOT_KW);
        p.bump(NULL_KW);
    }
}

/// `LIST<T>`, and not the comparison in `x IS TYPED LIST < y`.
fn opens_angle(p: &Parser<'_>) -> bool {
    p.at(LT) && p.choose(0, Reading::Angle, angle_is_likely(p))
}

fn angle_is_likely(p: &Parser<'_>) -> bool {
    let typed =
        p.nth(1) == ANY_KW || nth_annotation(p, 1, VALUE_KW) || matches!(p.nth(2), GT | EOF);
    let (mut at, mut depth) = (1, 1);
    while typed && depth > 0 {
        at = match p.nth(at) {
            L_PAREN | L_BRACE | L_BRACK => match p.after_group(at) {
                Some(after) => after,
                None => return false,
            },
            LT => {
                depth += 1;
                at + 1
            }
            GT => {
                depth -= 1;
                at + 1
            }
            R_PAREN | R_BRACE | R_BRACK | COMMA | SEMI | EOF => return p.nth(1) == EOF,
            AND_KW | OR_KW | XOR_KW | EQ => return false,
            _ => at + 1,
        };
    }
    depth == 0
}

fn close_angle(p: &mut Parser<'_>) {
    p.expect(GT, sc::EXPECTED_TYPE, "expected `>` to close the type");
}

/// `'{' (name typed? type),* '}'`
fn fields(p: &mut Parser<'_>) {
    let m = p.start();
    p.expect(L_BRACE, sc::EXPECTED_TYPE, "expected `{` and field types");
    p.bracketed(|p| {
        if !p.at(R_BRACE) {
            p.comma_list(|p| {
                if !p.at(R_BRACE) {
                    field(p);
                }
            });
        }
    });
    p.expect(
        R_BRACE,
        sc::EXPECTED_RBRACE_PROP,
        "expected `}` to close property-type map",
    );
    m.complete(p, PROPERTY_TYPE_MAP);
}

fn field(p: &mut Parser<'_>) {
    let m = p.start();
    if p.key(sc::EXPECTED_PROP_KEY, "expected property key") {
        eat_typed(p);
        required(
            p,
            sc::EXPECTED_IDENT,
            "expected type name after property key",
        );
    }
    m.complete(p, PROPERTY_TYPE_DECL);
}

// --- Node, edge and graph types --------------------------------------------

/// `'{' element-type,* '}'` (GQL §18.1).
pub(crate) fn graph_type_body(p: &mut Parser<'_>) {
    let m = p.start();
    if p.expect(L_BRACE, sc::EXPECTED_TYPE, "expected `{` and element types") {
        p.bracketed(|p| {
            if !p.at(R_BRACE) {
                p.comma_list(|p| {
                    if p.at(R_BRACE) {
                        return;
                    }
                    if !at_element_type(p) {
                        p.error(
                            sc::EXPECTED_LPAREN_NODE,
                            "expected `(` to start a graph-type element",
                        );
                        skip_element(p);
                        return;
                    }
                    let element = p.start();
                    let kind = element_type(p);
                    element.complete(p, kind);
                });
            }
        });
        p.expect(
            R_BRACE,
            sc::EXPECTED_RBRACE_PROP,
            "expected `}` to close inline graph type",
        );
    }
    m.complete(p, INLINE_GRAPH_TYPE);
}

fn skip_element(p: &mut Parser<'_>) {
    let m = p.start();
    while !matches!(p.current(), COMMA | R_BRACE | EOF) {
        p.bump_any();
    }
    m.complete(p, ERROR);
}

fn at_element_type(p: &Parser<'_>) -> bool {
    matches!(
        p.current(),
        L_PAREN | NODE_KW | VERTEX_KW | EDGE_KW | RELATIONSHIP_KW | DIRECTED_KW | UNDIRECTED_KW
    )
}

/// Node or edge type in pattern or phrase form (GQL §18.2, §18.3). Returns
/// the node kind to complete with.
fn element_type(p: &mut Parser<'_>) -> crate::SyntaxKind {
    let edge = match p.current() {
        L_PAREN => return pattern_type(p),
        DIRECTED_KW | UNDIRECTED_KW => {
            p.bump_keyword();
            if !p.eat(EDGE_KW) {
                p.expect(RELATIONSHIP_KW, sc::EXPECTED_TYPE, "expected EDGE");
            }
            true
        }
        EDGE_KW | RELATIONSHIP_KW => {
            p.bump_keyword();
            true
        }
        _ => {
            p.bump_keyword();
            false
        }
    };
    // `NODE TYPE t`, but `NODE type` when nothing else could be the name.
    if p.at(TYPE_KW) && (p.nth_free_name(1) || p.nth_double_quoted(1)) {
        p.bump(TYPE_KW);
    }
    if at_type_name(p) && !(edge && at_connecting(p)) {
        p.name(sc::EXPECTED_IDENT, "expected type name");
    }
    if p.at(L_PAREN) {
        pattern_type(p);
        return if edge { EDGE_TYPE } else { NODE_TYPE };
    }
    type_filler(p);
    if edge {
        if p.eat(CONNECTING_KW) {
            endpoint_pair(p);
        }
        EDGE_TYPE
    } else {
        // Not in `CAST(x IS TYPED NODE AS ANY)`.
        let named = p.at(AS_KW) && p.choose(0, Reading::TypeAlias, p.nth(1) != ANY_KW);
        if named && p.eat(AS_KW) {
            p.name(sc::EXPECTED_IDENT_AFTER_AS, "expected alias after AS");
        }
        NODE_TYPE
    }
}

/// `(node)`, `(a)-[edge]->(b)`, `(a)<-[edge]-(b)` or `(a)~[edge]~(b)`.
fn pattern_type(p: &mut Parser<'_>) -> crate::SyntaxKind {
    let edge = p
        .after_group(0)
        .is_some_and(|i| matches!(p.nth(i), MINUS | ARROW_L | TILDE) && p.nth(i + 1) == L_BRACK);
    if !edge {
        node_type_body(p);
        return GRAPH_TYPE_ELEMENT;
    }
    endpoint(p);
    let open = p.current();
    // The endpoint can end early if something is wrong in it.
    if !matches!(open, MINUS | ARROW_L | TILDE) || p.nth(1) != L_BRACK {
        return EDGE_TYPE;
    }
    p.bump(open);
    p.bump(L_BRACK);
    type_filler(p);
    p.expect(
        R_BRACK,
        sc::EXPECTED_RBRACK_REL,
        "expected ']' to close edge type",
    );
    let close = match open {
        MINUS => ARROW_R,
        ARROW_L => MINUS,
        _ => TILDE,
    };
    p.expect(
        close,
        sc::EXPECTED_DASH_OR_ARROW,
        "expected matching edge end",
    );
    endpoint(p);
    EDGE_TYPE
}

fn endpoint(p: &mut Parser<'_>) {
    let m = p.start();
    if p.at(L_PAREN) {
        node_type_body(p);
    } else {
        p.error(
            sc::EXPECTED_LPAREN_NODE,
            "expected `(` to start an endpoint",
        );
    }
    m.complete(p, GRAPH_TYPE_ELEMENT);
}

/// `'(' alias? filler ')'`
fn node_type_body(p: &mut Parser<'_>) {
    p.bump(L_PAREN);
    if !p.at(IMPLIES_KW) && at_type_name(p) {
        p.bump_any();
    }
    type_filler(p);
    if !p.at(R_PAREN) {
        p.error(
            sc::EXPECTED_RPAREN_NODE,
            "expected `)` to close graph-type element; a name comes before any `:Label`",
        );
        while !matches!(p.current(), R_PAREN | COMMA | R_BRACE | EOF) {
            p.bump_any();
        }
    }
    p.eat(R_PAREN);
}

/// `CONNECTING (a TO b)`. In `EDGE connecting (a)-[…]->(b)` it is a name.
fn at_connecting(p: &Parser<'_>) -> bool {
    p.at(CONNECTING_KW)
        && p.nth(1) == L_PAREN
        && p.after_group(1)
            .is_none_or(|i| !matches!(p.nth(i), MINUS | ARROW_L | TILDE))
}

/// A name, and not `LABEL a`. `LABEL LABEL a` is a name before that.
fn at_type_name(p: &Parser<'_>) -> bool {
    (p.nth_free_name(0) || p.nth_double_quoted(0))
        && (!nth_label_phrase(p, 0) || nth_label_phrase(p, 1))
        && p.choose(0, Reading::TypeName, true)
}

fn nth_label_phrase(p: &Parser<'_>, n: usize) -> bool {
    let other_test = matches!(
        p.nth(n + 1),
        NOT_KW | NULL_KW | TRUE_KW | FALSE_KW | TYPED_KW | DOUBLE_COLON
    ) || p.nth(n + 2) == NORMALIZED_KW;
    p.nth(n) == COLON
        || (p.nth(n) == IS_KW && !other_test)
        || (matches!(p.nth(n), LABEL_KW | LABELS_KW)
            && p.nth(n + 1) != IMPLIES_KW
            && (p.nth(n + 1), p.nth(n + 2)) != (CONNECTING_KW, L_PAREN)
            && (p.nth_name(n + 1) || p.nth_double_quoted(n + 1))
            && p.choose(n, Reading::TypeBody, true))
}

/// `labels? (IMPLIES labels?)? properties?`
fn type_filler(p: &mut Parser<'_>) {
    let m = p.start();
    let before = p.position();
    label_phrase(p);
    if p.at(IMPLIES_KW) || p.at(FAT_ARROW) {
        p.bump_keyword();
        label_phrase(p);
    }
    if p.at(L_BRACE) && p.choose(0, Reading::TypeBody, true) {
        fields(p);
    }
    if p.position() == before {
        m.abandon(p);
    } else {
        m.complete(p, TYPE_FILLER);
    }
}

fn label_phrase(p: &mut Parser<'_>) {
    if !nth_label_phrase(p, 0) {
        return;
    }
    let m = p.start();
    let phrase = p.current();
    p.bump_keyword();
    p.key(sc::EXPECTED_LABEL, "expected label after `:`");
    if phrase != LABEL_KW {
        // `:A:B` is accepted next to the standard `:A&B`.
        while p.eat(AMP) || p.eat(COLON) {
            p.key(sc::EXPECTED_LABEL, "expected label");
        }
    }
    m.complete(p, LABEL_EXPR);
}

/// `'(' a (TO | '->' | '<-' | '~') b ')'`
fn endpoint_pair(p: &mut Parser<'_>) {
    let m = p.start();
    p.expect(L_PAREN, sc::EXPECTED_LPAREN_NODE, "expected `(`");
    p.name(sc::EXPECTED_IDENT, "expected node type alias");
    if !(p.eat(TO_KW) || p.eat(ARROW_R) || p.eat(ARROW_L)) {
        p.expect(
            TILDE,
            sc::EXPECTED_DASH_OR_ARROW,
            "expected TO, `->`, `<-` or `~`",
        );
    }
    p.name(sc::EXPECTED_IDENT, "expected node type alias");
    p.expect(R_PAREN, sc::EXPECTED_RPAREN_NODE, "expected `)`");
    m.complete(p, ENDPOINT_PAIR);
}
