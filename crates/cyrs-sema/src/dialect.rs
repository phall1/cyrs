//! What each dialect accepts (spec §9).
//!
//! The grammar is the union of both languages, and [`DialectMode::GqlAligned`]
//! accepts all of it. [`DialectMode::OpenCypherV9`] accepts the syntax listed
//! here and nothing else, so a new GQL construct is gated without anyone
//! remembering to gate it.

use cyrs_diag::{DiagCode, Diagnostic, DiagnosticsSink};
use cyrs_syntax::{NodeOrToken, SyntaxKind as K, SyntaxNode, TextRange, WalkEvent};

/// The language a query is written in.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DialectMode {
    /// GQL (ISO/IEC 39075:2024) together with the openCypher syntax it does
    /// not have.
    #[default]
    GqlAligned,
    /// openCypher 9 only.
    OpenCypherV9,
}

/// Reports syntax that `dialect` does not have.
pub fn check_dialect(root: &SyntaxNode, dialect: DialectMode, sink: &mut DiagnosticsSink) {
    if dialect == DialectMode::GqlAligned {
        return;
    }
    let mut walk = root.preorder_with_tokens();
    while let Some(event) = walk.next() {
        let WalkEvent::Enter(element) = event else {
            continue;
        };
        let gate = match &element {
            NodeOrToken::Node(node) => node_gate(node),
            NodeOrToken::Token(token) => token_gate(token.kind()),
        };
        if let Some((code, construct)) = gate {
            sink.push(denied(code, &construct, content_range(&element)));
            walk.skip_subtree();
        }
    }
}

fn denied(code: DiagCode, construct: &str, span: TextRange) -> Diagnostic {
    let message = format!(
        "construct `{construct}` is not allowed in dialect `OpenCypherV9`; allowed in: GqlAligned"
    );
    Diagnostic::error(code, span, message)
}

/// The range of an element without the trivia before it.
fn content_range(element: &NodeOrToken<SyntaxNode, cyrs_syntax::SyntaxToken>) -> TextRange {
    let whole = element.text_range();
    let NodeOrToken::Node(node) = element else {
        return whole;
    };
    let mut tokens = node
        .descendants_with_tokens()
        .filter_map(NodeOrToken::into_token);
    let first = tokens.find(|token| !token.kind().is_trivia());
    first.map_or(whole, |token| {
        TextRange::new(token.text_range().start(), whole.end())
    })
}

/// The code and the name of a construct that openCypher 9 does not have.
fn node_gate(node: &SyntaxNode) -> Option<(DiagCode, String)> {
    let kind = node.kind();
    let (code, name) = match kind {
        K::SESSION_SET_STMT => (DiagCode::E4020, "session_set"),
        K::CATALOG_CREATE_GRAPH_STMT
        | K::CATALOG_CREATE_SCHEMA_STMT
        | K::CATALOG_CREATE_GRAPH_TYPE_STMT
        | K::CATALOG_DROP_STMT => (DiagCode::E4021, "catalog_ddl"),
        K::LABEL_NEGATION_EXPR => (DiagCode::E4010, "label_negation"),
        K::UNION_TAIL if !has_token(node, K::UNION_KW) => (DiagCode::E4024, "set_operator"),
        K::UNION_TAIL if has_token(node, K::DISTINCT_KW) => (DiagCode::E4024, "union_distinct"),
        K::REL_PATTERN if !is_cypher_edge(node) => (DiagCode::E4024, "edge_pattern"),
        _ if is_cypher(kind) => return None,
        _ => {
            let name = format!("{kind:?}").to_ascii_lowercase();
            return Some((DiagCode::E4024, name));
        }
    };
    Some((code, name.to_owned()))
}

fn has_token(node: &SyntaxNode, kind: K) -> bool {
    let mut tokens = node
        .children_with_tokens()
        .filter_map(NodeOrToken::into_token);
    tokens.any(|token| token.kind() == kind)
}

/// openCypher quantifies inside the brackets and has no undirected `~` form.
fn is_cypher_edge(node: &SyntaxNode) -> bool {
    let gql = [K::TILDE, K::PLUS, K::STAR, K::QUESTION, K::L_BRACE];
    !gql.iter().any(|kind| has_token(node, *kind))
}

fn token_gate(kind: K) -> Option<(DiagCode, String)> {
    let name = match kind {
        K::CONCAT => "concatenation",
        K::DOUBLE_COLON => "typed",
        K::AMP => "label_conjunction",
        K::OFFSET_KW => "offset",
        K::NODETACH_KW => "nodetach",
        K::IMPLIES_KW => "implies",
        K::BYTE_STRING_LITERAL => "byte_string",
        K::SUBST_PARAM => "substituted_parameter",
        K::MULTISET_ALT => "multiset_alternation",
        _ => return None,
    };
    Some((DiagCode::E4024, name.to_owned()))
}

/// Node kinds that openCypher 9 queries consist of.
fn is_cypher(kind: K) -> bool {
    matches!(
        kind,
        K::SOURCE_FILE
            | K::STATEMENT
            | K::MATCH_CLAUSE
            | K::OPTIONAL_MATCH_CLAUSE
            | K::WHERE_CLAUSE
            | K::WITH_CLAUSE
            | K::RETURN_CLAUSE
            | K::CREATE_CLAUSE
            | K::MERGE_CLAUSE
            | K::SET_CLAUSE
            | K::REMOVE_CLAUSE
            | K::DELETE_CLAUSE
            | K::UNWIND_CLAUSE
            | K::CALL_CLAUSE
            | K::UNION_TAIL
            | K::MERGE_ACTION
            | K::RETURN_BODY
            | K::RETURN_ITEMS
            | K::RETURN_ITEM
            | K::ORDER_BY
            | K::ORDER_ITEM
            | K::SKIP_SUBCLAUSE
            | K::LIMIT_SUBCLAUSE
            | K::PATTERN
            | K::PATTERN_PART
            | K::NAMED_PATTERN_PART
            | K::SHORTEST_PATH_PATTERN
            | K::NODE_PATTERN
            | K::REL_PATTERN
            | K::REL_DETAIL
            | K::REL_LENGTH
            | K::LABEL_EXPR
            | K::REL_TYPE_EXPR
            | K::LABEL_CONJUNCTION_EXPR
            | K::LABEL_DISJUNCTION_EXPR
            | K::LABEL_PREDICATE
            | K::PROPERTY_MAP
            | K::SET_ITEM
            | K::REMOVE_ITEM
            | K::YIELD_SUBCLAUSE
            | K::YIELD_ITEM
            | K::PROCEDURE_NAME
            | K::BINARY_EXPR
            | K::UNARY_EXPR
            | K::POSTFIX_EXPR
            | K::LITERAL_EXPR
            | K::VAR_EXPR
            | K::PROP_ACCESS_EXPR
            | K::SUBSCRIPT_EXPR
            | K::INDEX_EXPR
            | K::SLICE_EXPR
            | K::LIST_LITERAL
            | K::MAP_LITERAL
            | K::MAP_PROJECTION
            | K::MAP_PROJECTION_ITEM
            | K::CASE_EXPR
            | K::CASE_WHEN_ARM
            | K::CASE_ELSE_ARM
            | K::FUNCTION_CALL
            | K::CALL_ARGS
            | K::ARG_LIST
            | K::PAREN_EXPR
            | K::LIST_COMPREHENSION
            | K::PATTERN_COMPREHENSION
            | K::PATTERN_PREDICATE
            | K::EXISTS_SUBQUERY_EXPR
            | K::LIST_PREDICATE_EXPR
            | K::PARAM_EXPR
            | K::IS_NULL_EXPR
            | K::IN_EXPR
            | K::REGEX_MATCH_EXPR
            | K::STRING_OP_EXPR
            | K::NAME
            | K::ERROR
    )
}
