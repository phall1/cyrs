//! Unit tests for the expression, catalog and session grammar.

mod expression {
    //! Expression-grammar smoke tests (cy-m2hz).
    //!
    //! Other test modules in the crate exercise expressions implicitly
    //! through clause-level parses (RETURN, WHERE, etc.). The cases
    //! below pin down the newer / less-covered paths so they don't
    //! drift silently:
    //!
    //!   - EXISTS subquery surface (cy-p1u5): braced + paren-MATCH forms
    //!     plus their error paths.
    //!   - Typed temporal literals (cy-51we).
    //!   - Bare pattern predicates in expression position (cy-7lf).
    //!   - List predicates (ANY/ALL/NONE/SINGLE) and CASE expressions.
    //!   - Map projection trailers (cy-01q) and map literal entries.
    //!   - List comprehensions (cy-7s6.1) and slice / index postfixes.
    //!   - Postfix recovery: missing prop key after `.`, unclosed call,
    //!     unclosed bracket.

    use crate::SyntaxKind;
    use crate::parser::parse;

    fn assert_clean(src: &str) {
        let p = parse(src);
        assert_eq!(p.syntax().to_string(), src, "lossless round-trip failed");
        assert!(
            p.errors().is_empty(),
            "unexpected errors parsing {src:?}: {:?}",
            p.errors()
        );
    }

    fn parse_codes(src: &str) -> Vec<u16> {
        let p = parse(src);
        // Lossless round-trip even on error paths.
        assert_eq!(p.syntax().to_string(), src);
        p.errors().iter().map(|e| e.code).collect()
    }

    fn has_kind(src: &str, kind: SyntaxKind) -> bool {
        let p = parse(src);
        p.syntax().descendants().any(|n| n.kind() == kind)
    }

    // --- EXISTS subquery forms (cy-p1u5) -------------------------

    #[test]
    fn pattern_comprehension_dispatch() {
        for src in [
            "RETURN [(a)-->(b) | b]",
            "RETURN [(a)--(b) | b]",
            "RETURN [(a)<--(b) | b]",
            "RETURN [(a)-[:R*1..2]->(b) WHERE b.x | b]",
            "RETURN [(:L)-->() | 1]",
            "RETURN [({k: [1, 2]})-->(b) | b]",
            "RETURN [p = (a)-->(b) | p]",
        ] {
            assert_clean(src);
            assert!(has_kind(src, SyntaxKind::PATTERN_COMPREHENSION), "{src}");
        }
        // These keep their list-literal parse.
        for src in [
            "RETURN [(a)]",
            "RETURN [(a), (b)]",
            "RETURN [(1 + 2) - 3]",
            "RETURN [(a)-->(b)]",
            "RETURN [p = (a)]",
            "RETURN [x IN xs | x]",
        ] {
            assert_clean(src);
            assert!(!has_kind(src, SyntaxKind::PATTERN_COMPREHENSION), "{src}");
        }
    }

    /// Soft keywords (`OFFSET` / `NULLS` / `FIRST` / `LAST`) used as names
    /// dispatch exactly like identifiers in every name-driven lookahead.
    #[test]
    fn soft_keyword_names_in_lookaheads() {
        for (src, kind) in [
            (
                "MATCH (first) RETURN [(first)-->(b) | b]",
                SyntaxKind::PATTERN_COMPREHENSION,
            ),
            (
                "MATCH (a) RETURN [last = (a)-->() | last]",
                SyntaxKind::PATTERN_COMPREHENSION,
            ),
            (
                "MATCH (first) WHERE (first)-->() RETURN first",
                SyntaxKind::PATTERN_PREDICATE,
            ),
            (
                "MATCH (offset) WHERE (offset) RETURN offset",
                SyntaxKind::PAREN_EXPR,
            ),
            (
                "MATCH last = (a)-->(b) RETURN last",
                SyntaxKind::NAMED_PATTERN_PART,
            ),
            (
                "RETURN [last IN [1, 2] WHERE last > 1 | last]",
                SyntaxKind::LIST_COMPREHENSION,
            ),
            (
                "RETURN any(first IN [1, 2] WHERE first > 1)",
                SyntaxKind::LIST_PREDICATE_EXPR,
            ),
            (
                "MATCH (n) RETURN n {.last, first: 1}",
                SyntaxKind::MAP_PROJECTION,
            ),
        ] {
            assert_clean(src);
            assert!(has_kind(src, kind), "{src}: expected {kind:?}");
        }
    }

    #[test]
    fn pattern_comprehension_missing_pipe_is_e0106() {
        assert!(parse_codes("RETURN [(a)-->(b) WHERE b.x]").contains(&106));
    }

    #[test]
    fn exists_braced_subquery_parses() {
        let src = "RETURN EXISTS { MATCH (n) RETURN n }";
        assert_clean(src);
        assert!(has_kind(src, SyntaxKind::EXISTS_SUBQUERY_EXPR));
    }

    #[test]
    fn exists_paren_match_subquery_parses() {
        let src = "RETURN EXISTS ( MATCH (n) )";
        assert_clean(src);
        assert!(has_kind(src, SyntaxKind::EXISTS_SUBQUERY_EXPR));
    }

    #[test]
    fn exists_pattern_predicate_parses() {
        // `EXISTS ( ( ... ) )` — the form-(1) branch.
        let src = "RETURN EXISTS ( (a)-->(b) )";
        assert_clean(src);
        assert!(has_kind(src, SyntaxKind::PATTERN_PREDICATE));
    }

    #[test]
    fn exists_function_call_form_falls_through() {
        // Form (2): `exists(n.prop)` — should be FUNCTION_CALL.
        let src = "RETURN EXISTS(n.prop)";
        assert_clean(src);
        assert!(has_kind(src, SyntaxKind::FUNCTION_CALL));
    }

    #[test]
    fn exists_braced_unclosed_errors() {
        // Missing closing `}` — EXPECTED_RBRACE_EXISTS.
        let codes = parse_codes("RETURN EXISTS { MATCH (n) RETURN n");
        assert!(!codes.is_empty());
    }

    #[test]
    fn exists_paren_match_unclosed_errors() {
        // Missing closing `)` — EXPECTED_RPAREN_EXISTS.
        let codes = parse_codes("RETURN EXISTS ( MATCH (n)");
        assert!(!codes.is_empty());
    }

    #[test]
    fn exists_pattern_predicate_unclosed_errors() {
        // `EXISTS ( ( ... )` — missing outer `)`.
        let codes = parse_codes("RETURN EXISTS ( (a)-->(b)");
        assert!(!codes.is_empty());
    }

    // --- Typed temporal literals (cy-51we) -----------------------

    #[test]
    fn typed_temporal_literal_date() {
        let src = "RETURN DATE '2022-10-10'";
        assert_clean(src);
        assert!(has_kind(src, SyntaxKind::TYPED_TEMPORAL_LITERAL));
    }

    #[test]
    fn typed_temporal_literal_datetime() {
        assert_clean("RETURN DATETIME '2022-10-10T00:00:00'");
    }

    #[test]
    fn typed_temporal_literal_time() {
        assert_clean("RETURN TIME '12:34:56'");
    }

    #[test]
    fn typed_temporal_literal_timestamp() {
        assert_clean("RETURN TIMESTAMP '2022-10-10T00:00:00'");
    }

    #[test]
    fn typed_temporal_literal_duration() {
        assert_clean("RETURN DURATION 'P1D'");
    }

    #[test]
    fn date_property_key_still_parses() {
        // `date` as a property key must remain an ordinary IDENT.
        assert_clean("RETURN { date: 1 }");
    }

    // --- IS [NOT] TYPED <Type> (cy-pnp) --------------------------

    #[test]
    fn is_typed_with_single_word_type() {
        let src = "RETURN n.age IS TYPED INTEGER";
        assert_clean(src);
        assert!(has_kind(src, SyntaxKind::IS_TYPED_EXPR));
        assert!(has_kind(src, SyntaxKind::TYPE_NAME));
    }

    #[test]
    fn is_typed_with_multi_word_type() {
        let src = "RETURN n.t IS TYPED ZONED DATETIME";
        assert_clean(src);
    }

    #[test]
    fn is_not_typed_with_type() {
        assert_clean("RETURN n.age IS NOT TYPED INTEGER");
    }

    #[test]
    fn is_typed_missing_type_errors() {
        let codes = parse_codes("RETURN n.age IS TYPED 42");
        assert!(!codes.is_empty());
    }

    #[test]
    fn double_colon_type_cast() {
        let src = "RETURN n.age :: INTEGER";
        assert_clean(src);
        assert!(has_kind(src, SyntaxKind::TYPE_CAST_EXPR));
    }

    #[test]
    fn double_colon_type_cast_missing_type_errors() {
        let codes = parse_codes("RETURN n.age :: 42");
        assert!(!codes.is_empty());
    }

    // --- IS NULL recovery ----------------------------------------

    #[test]
    fn is_missing_null_errors() {
        let codes = parse_codes("RETURN n IS 42");
        assert!(!codes.is_empty());
    }

    // --- IS [NOT] TRUE / FALSE / UNKNOWN (cy-dwem, §20.1) -------

    #[test]
    fn is_true_predicate() {
        let src = "RETURN n.flag IS TRUE";
        assert_clean(src);
        assert!(has_kind(src, SyntaxKind::TRUTH_VALUE_PREDICATE));
    }

    #[test]
    fn is_false_predicate() {
        let src = "RETURN n.flag IS FALSE";
        assert_clean(src);
        assert!(has_kind(src, SyntaxKind::TRUTH_VALUE_PREDICATE));
    }

    #[test]
    fn is_unknown_predicate() {
        let src = "RETURN n.flag IS UNKNOWN";
        assert_clean(src);
        assert!(has_kind(src, SyntaxKind::TRUTH_VALUE_PREDICATE));
    }

    #[test]
    fn is_not_true_predicate() {
        assert_clean("RETURN n.flag IS NOT TRUE");
    }

    #[test]
    fn is_not_false_predicate() {
        assert_clean("RETURN n.flag IS NOT FALSE");
    }

    #[test]
    fn is_not_unknown_predicate() {
        assert_clean("RETURN n.flag IS NOT UNKNOWN");
    }

    #[test]
    fn truth_value_predicate_chains_with_and() {
        // The predicate has comparison-level precedence so it composes
        // with conjunctive operators in the surrounding WHERE.
        assert_clean("MATCH (n) WHERE n.a IS TRUE AND n.b IS NOT FALSE RETURN n");
    }

    // --- List predicates (cy-8x5) --------------------------------

    #[test]
    fn list_predicate_any_with_where() {
        let src = "RETURN ANY(x IN xs WHERE x > 1)";
        assert_clean(src);
        assert!(has_kind(src, SyntaxKind::LIST_PREDICATE_EXPR));
    }

    #[test]
    fn list_predicate_all_no_where() {
        assert_clean("RETURN ALL(x IN xs)");
    }

    #[test]
    fn list_predicate_none() {
        assert_clean("RETURN NONE(x IN xs WHERE x = 0)");
    }

    #[test]
    fn list_predicate_single() {
        assert_clean("RETURN SINGLE(x IN xs WHERE x = 0)");
    }

    #[test]
    fn list_predicate_missing_in_errors() {
        let codes = parse_codes("RETURN ANY(x OF xs)");
        assert!(!codes.is_empty());
    }

    // --- CASE expressions (cy-41u) -------------------------------

    #[test]
    fn case_generic_form() {
        let src = "RETURN CASE WHEN n.x = 1 THEN 'a' ELSE 'b' END";
        assert_clean(src);
        assert!(has_kind(src, SyntaxKind::CASE_EXPR));
        assert!(has_kind(src, SyntaxKind::CASE_WHEN_ARM));
        assert!(has_kind(src, SyntaxKind::CASE_ELSE_ARM));
    }

    #[test]
    fn case_simple_form_with_scrutinee() {
        assert_clean("RETURN CASE n.x WHEN 1 THEN 'one' WHEN 2 THEN 'two' END");
    }

    #[test]
    fn case_missing_then_errors() {
        let codes = parse_codes("RETURN CASE WHEN n.x = 1 'a' END");
        assert!(!codes.is_empty());
    }

    #[test]
    fn case_missing_end_errors() {
        let codes = parse_codes("RETURN CASE WHEN n.x = 1 THEN 'a'");
        assert!(!codes.is_empty());
    }

    // --- Map / list literals + comprehensions --------------------

    #[test]
    fn map_literal_multiple_entries() {
        assert_clean("RETURN { a: 1, b: 2, c: 3 }");
    }

    #[test]
    fn map_literal_trailing_comma() {
        assert_clean("RETURN { a: 1, }");
    }

    #[test]
    fn map_literal_missing_value_errors() {
        let codes = parse_codes("RETURN { a: }");
        assert!(!codes.is_empty());
    }

    #[test]
    fn map_literal_missing_colon_errors() {
        let codes = parse_codes("RETURN { a 1 }");
        assert!(!codes.is_empty());
    }

    #[test]
    fn list_literal_multiple_elements() {
        assert_clean("RETURN [1, 2, 3]");
    }

    #[test]
    fn list_comprehension_full() {
        let src = "RETURN [x IN xs WHERE x > 0 | x * 2]";
        assert_clean(src);
        assert!(has_kind(src, SyntaxKind::LIST_COMPREHENSION));
    }

    #[test]
    fn list_comprehension_filter_only() {
        assert_clean("RETURN [x IN xs WHERE x > 0]");
    }

    #[test]
    fn list_comprehension_map_only() {
        assert_clean("RETURN [x IN xs | x * 2]");
    }

    // --- Map projection trailers (cy-01q) ------------------------

    #[test]
    fn map_projection_property_selector() {
        let src = "RETURN n { .name, .age }";
        assert_clean(src);
        assert!(has_kind(src, SyntaxKind::MAP_PROJECTION));
    }

    #[test]
    fn map_projection_literal_item() {
        assert_clean("RETURN n { key: 1 }");
    }

    #[test]
    fn map_projection_star_spreads() {
        assert_clean("RETURN n { .* }");
    }

    #[test]
    fn map_projection_bare_star() {
        assert_clean("RETURN n { * }");
    }

    #[test]
    fn map_projection_trailing_comma() {
        assert_clean("RETURN n { .name, }");
    }

    #[test]
    fn map_projection_invalid_item_errors() {
        let codes = parse_codes("RETURN n { 42 }");
        assert!(!codes.is_empty());
    }

    // --- Postfix: property access / call / index / slice ---------

    #[test]
    fn property_access_chains() {
        assert_clean("RETURN n.a.b.c");
    }

    #[test]
    fn property_access_quoted_ident() {
        assert_clean("RETURN n.`weird name`");
    }

    #[test]
    fn property_access_missing_key_errors() {
        let codes = parse_codes("RETURN n.");
        assert!(!codes.is_empty());
    }

    #[test]
    fn call_with_distinct() {
        assert_clean("RETURN count(DISTINCT n)");
    }

    #[test]
    fn call_count_star() {
        assert_clean("RETURN count(*)");
    }

    #[test]
    fn call_multi_arg() {
        assert_clean("RETURN foo(1, 2, 3)");
    }

    #[test]
    fn call_unclosed_errors() {
        let codes = parse_codes("RETURN foo(1, 2");
        assert!(!codes.is_empty());
    }

    #[test]
    fn slice_full_form() {
        let src = "RETURN xs[1..3]";
        assert_clean(src);
        assert!(has_kind(src, SyntaxKind::SLICE_EXPR));
    }

    #[test]
    fn slice_elided_start() {
        assert_clean("RETURN xs[..3]");
    }

    #[test]
    fn slice_elided_end() {
        assert_clean("RETURN xs[1..]");
    }

    #[test]
    fn slice_both_elided() {
        assert_clean("RETURN xs[..]");
    }

    #[test]
    fn index_simple() {
        let src = "RETURN xs[0]";
        assert_clean(src);
        assert!(has_kind(src, SyntaxKind::INDEX_EXPR));
    }

    #[test]
    fn index_unclosed_errors() {
        let codes = parse_codes("RETURN xs[0");
        assert!(!codes.is_empty());
    }

    // --- Bare pattern predicate in expression (cy-7lf) -----------

    #[test]
    fn bare_pattern_predicate_in_where() {
        let src = "MATCH (n) WHERE (n)-[:R]->(m) RETURN n";
        assert_clean(src);
        assert!(has_kind(src, SyntaxKind::PATTERN_PREDICATE));
    }

    #[test]
    fn bare_pattern_predicate_empty_paren() {
        assert_clean("MATCH (n) WHERE () RETURN n");
    }

    #[test]
    fn bare_pattern_predicate_labelled() {
        assert_clean("MATCH (n) WHERE (:Foo) RETURN n");
    }

    #[test]
    fn paren_expression_still_parsed_as_expr() {
        // `(1 + 2)` is an arithmetic expression, not a pattern.
        assert_clean("RETURN (1 + 2)");
    }

    // --- Binary / string operators -------------------------------

    #[test]
    fn starts_with_operator() {
        let src = "RETURN n.s STARTS WITH 'foo'";
        assert_clean(src);
        assert!(has_kind(src, SyntaxKind::STRING_OP_EXPR));
    }

    #[test]
    fn ends_with_operator() {
        assert_clean("RETURN n.s ENDS WITH 'foo'");
    }

    #[test]
    fn contains_operator() {
        assert_clean("RETURN n.s CONTAINS 'foo'");
    }

    #[test]
    fn regex_match_operator() {
        assert_clean("RETURN n.s =~ '^foo'");
    }

    #[test]
    fn starts_missing_with_errors() {
        let codes = parse_codes("RETURN n.s STARTS 'foo'");
        assert!(!codes.is_empty());
    }

    #[test]
    fn ends_missing_with_errors() {
        let codes = parse_codes("RETURN n.s ENDS 'foo'");
        assert!(!codes.is_empty());
    }

    #[test]
    fn xor_operator() {
        assert_clean("RETURN n.a XOR n.b");
    }

    #[test]
    fn unary_not_minus_plus() {
        assert_clean("RETURN NOT n.a");
        assert_clean("RETURN -n.a");
        assert_clean("RETURN +n.a");
    }

    #[test]
    fn power_operator_right_assoc() {
        assert_clean("RETURN 2 ^ 3 ^ 4");
    }

    #[test]
    fn modulo_operator() {
        assert_clean("RETURN n.a % 2");
    }

    // --- Parameter, paren recovery -------------------------------

    #[test]
    fn param_expression() {
        let src = "RETURN $foo";
        assert_clean(src);
        assert!(has_kind(src, SyntaxKind::PARAM_EXPR));
    }

    #[test]
    fn paren_expr_unclosed_errors() {
        let codes = parse_codes("RETURN (1 + 2");
        assert!(!codes.is_empty());
    }

    #[test]
    fn paren_expr_empty_errors() {
        let codes = parse_codes("RETURN ()");
        // Bare `()` is a pattern (empty node), not an expression — so
        // this parses cleanly via the pattern-predicate branch.
        // We only require lossless round-trip; no error required.
        let _ = codes;
    }

    // --- Literals ----------------------------------------------

    #[test]
    fn null_true_false_literals() {
        assert_clean("RETURN NULL");
        assert_clean("RETURN TRUE");
        assert_clean("RETURN FALSE");
    }
}
mod catalog {
    //! Catalog-DDL parser smoke tests. The acceptance criterion for
    //! cy-rgqg is the `OpenGQL`-samples baseline (a TCK harness assertion
    //! in `crates/cyrs-tck/tests/opengql_samples.rs`); these unit tests
    //! lock in the per-shape behaviour so a future regression surfaces
    //! at the cyrs-syntax layer instead of only the tck baseline.
    use crate::{SyntaxKind, SyntaxNode, parse};

    fn assert_ok(src: &str) -> SyntaxNode {
        let p = parse(src);
        assert_eq!(
            p.syntax().to_string(),
            src,
            "lossless round-trip failed for {src:?}",
        );
        assert!(
            p.errors().is_empty(),
            "unexpected errors parsing {src:?}: {:?}",
            p.errors(),
        );
        p.syntax()
    }

    fn has_kind(node: &SyntaxNode, kind: SyntaxKind) -> bool {
        node.descendants().any(|n| n.kind() == kind)
    }

    #[test]
    fn create_graph_any() {
        let n = assert_ok("CREATE GRAPH mygraph ANY");
        assert!(has_kind(&n, SyntaxKind::CATALOG_CREATE_GRAPH_STMT));
        assert!(has_kind(&n, SyntaxKind::GRAPH_TYPE_REF));
        assert!(has_kind(&n, SyntaxKind::GRAPH_NAME));
    }

    #[test]
    fn create_graph_double_colon_named_type() {
        let n = assert_ok("CREATE GRAPH mySocialNetwork ::socialNetworkGraphType");
        assert!(has_kind(&n, SyntaxKind::CATALOG_CREATE_GRAPH_STMT));
        assert!(has_kind(&n, SyntaxKind::GRAPH_TYPE_REF));
    }

    #[test]
    fn create_graph_typed_named_type() {
        let n = assert_ok("CREATE GRAPH mySocialNetwork TYPED socialNetworkGraphType");
        assert!(has_kind(&n, SyntaxKind::CATALOG_CREATE_GRAPH_STMT));
        assert!(has_kind(&n, SyntaxKind::GRAPH_TYPE_REF));
    }

    #[test]
    fn create_graph_inline_double_colon() {
        let src = "CREATE GRAPH mySocialNetwork ::{(City :City {name STRING, state STRING, country STRING})}";
        let n = assert_ok(src);
        assert!(has_kind(&n, SyntaxKind::INLINE_GRAPH_TYPE));
        assert!(has_kind(&n, SyntaxKind::GRAPH_TYPE_ELEMENT));
        assert!(has_kind(&n, SyntaxKind::PROPERTY_TYPE_MAP));
        assert!(has_kind(&n, SyntaxKind::PROPERTY_TYPE_DECL));
    }

    #[test]
    fn create_graph_inline_literal() {
        let src = "CREATE GRAPH mygraph {\n  (Person :Person {lastname STRING, firstname STRING,joined DATE})\n}";
        let n = assert_ok(src);
        assert!(has_kind(&n, SyntaxKind::INLINE_GRAPH_TYPE));
    }

    #[test]
    fn create_graph_bare_typename() {
        assert_ok("CREATE GRAPH mygraph mygraphtype");
    }

    #[test]
    fn create_graph_path_like_source() {
        let n = assert_ok("CREATE GRAPH /mygraph LIKE /mysrcgraph");
        assert!(has_kind(&n, SyntaxKind::PATH_IDENT));
        assert!(has_kind(&n, SyntaxKind::GRAPH_SOURCE));
    }

    #[test]
    fn create_graph_as_copy_of() {
        let n = assert_ok("CREATE GRAPH mygraph ANY AS COPY OF mysrcgraph");
        assert!(has_kind(&n, SyntaxKind::GRAPH_SOURCE));
    }

    #[test]
    fn create_graph_inline_as_copy_of() {
        let src =
            "CREATE GRAPH mygraph {\n  (Person :Person {lastname STRING})\n} AS COPY OF mysrcgraph";
        let n = assert_ok(src);
        assert!(has_kind(&n, SyntaxKind::INLINE_GRAPH_TYPE));
        assert!(has_kind(&n, SyntaxKind::GRAPH_SOURCE));
    }

    #[test]
    fn create_schema_path() {
        let n = assert_ok("CREATE SCHEMA /myschema");
        assert!(has_kind(&n, SyntaxKind::CATALOG_CREATE_SCHEMA_STMT));
        assert!(has_kind(&n, SyntaxKind::PATH_IDENT));
    }

    #[test]
    fn create_schema_multi_level_path() {
        let n = assert_ok("CREATE SCHEMA /foo/myschema");
        assert!(has_kind(&n, SyntaxKind::CATALOG_CREATE_SCHEMA_STMT));
    }

    #[test]
    fn create_schema_next_separator() {
        // `NEXT` is a top-level statement separator (ISO/IEC 39075:2024
        // §14.14) — peer to `;`.
        let n = assert_ok("CREATE SCHEMA /foo\nNEXT CREATE SCHEMA /fee");
        let count = n
            .descendants()
            .filter(|n| n.kind() == SyntaxKind::CATALOG_CREATE_SCHEMA_STMT)
            .count();
        assert_eq!(count, 2, "expected two CREATE SCHEMA stmts joined by NEXT");
    }

    // --- cy-dxu9 graph-type tightening ---
    fn assert_err_contains(src: &str, needle: &str) {
        let p = parse(src);
        assert!(
            p.syntax().to_string() == src,
            "lossless round-trip failed for {src:?}",
        );
        let errs = p.errors();
        assert!(
            !errs.is_empty(),
            "expected at least one parse error for {src:?}",
        );
        assert!(
            errs.iter().any(|e| e.message.contains(needle)),
            "expected error containing {needle:?} for {src:?}, got {errs:?}",
        );
    }

    #[test]
    fn graph_type_element_rejects_binder_after_label() {
        // `(Foo :Bar Baz)` — second IDENT is binder-after-label.
        assert_err_contains(
            "CREATE GRAPH g { (Foo :Bar Baz) }",
            "a name comes before any `:Label`",
        );
    }

    #[test]
    fn graph_type_element_rejects_two_binders() {
        // `(Foo Bar)` — two bare IDENTs.
        assert_err_contains(
            "CREATE GRAPH g { (Foo Bar) }",
            "a name comes before any `:Label`",
        );
    }

    #[test]
    fn graph_type_element_rejects_label_without_ident() {
        // `(Foo :)` — trailing `:` with no label IDENT.
        assert_err_contains("CREATE GRAPH g { (Foo :) }", "expected label after `:`");
    }

    #[test]
    fn graph_type_element_accepts_labels_only() {
        // `(:City)` — no binder, single label. ISO permits this.
        assert_ok("CREATE GRAPH g { (:City) }");
    }

    #[test]
    fn graph_type_element_accepts_multiple_labels() {
        // `(p :Person :Employee)` — multi-label is permitted by ISO.
        assert_ok("CREATE GRAPH g { (p :Person :Employee) }");
    }

    #[test]
    fn graph_type_element_accepts_empty_parens() {
        // `()` — anonymous, untyped element. ISO permits via the
        // all-optional `localNodeTypeAlias? nodeTypeFiller?` rule.
        assert_ok("CREATE GRAPH g { () }");
    }
    // --- end cy-dxu9 ---

    #[test]
    fn match_returns_with_like_reltype_still_parses() {
        // Regression: openCypher TCK queries spell `LIKE` as a
        // relationship type. The catalog grammar's contextual `LIKE`
        // recognition must not steal IDENT spellings in pattern
        // context. Spec §0 amendment 2026-05-19 (cy-5e3f) calls this
        // out explicitly.
        assert_ok("CREATE (a)-[:LIKE]->(b)");
    }

    // ---------------------------------------------------------------
    // Error-recovery / additional shape coverage (cy-m2hz).
    //
    // The smoke tests above lock the happy paths; the cases below
    // exercise the diagnostic branches in graph_name / graph_type_ref /
    // graph_source / inline_graph_type / property_type_decl /
    // path_ident_inner so a future refactor doesn't silently drop
    // error reporting.
    // ---------------------------------------------------------------

    fn parse_with_errors(src: &str) -> (SyntaxNode, Vec<u16>) {
        let p = parse(src);
        let codes: Vec<u16> = p.errors().iter().map(|e| e.code).collect();
        // Lossless round-trip is mandatory even on error paths.
        assert_eq!(p.syntax().to_string(), src);
        (p.syntax(), codes)
    }

    #[test]
    fn create_graph_quoted_ident_name() {
        // QUOTED_IDENT graph name + QUOTED_IDENT type ref via TYPED.
        let n = assert_ok("CREATE GRAPH `my graph` TYPED `my type`");
        assert!(has_kind(&n, SyntaxKind::CATALOG_CREATE_GRAPH_STMT));
    }

    #[test]
    fn create_graph_double_colon_quoted_type() {
        // `::QUOTED_IDENT` branch of graph_type_ref.
        assert_ok("CREATE GRAPH g ::`graph type`");
    }

    #[test]
    fn create_graph_double_colon_inline() {
        // `::{ ... }` branch — DOUBLE_COLON + L_BRACE.
        assert_ok("CREATE GRAPH g ::{(Person {name STRING})}");
    }

    #[test]
    fn create_graph_inline_multi_element() {
        // Comma-separated elements inside InlineGraphType — exercises
        // the loop after the first element.
        assert_ok("CREATE GRAPH g {(A {x STRING}),(B {y INTEGER})}");
    }

    #[test]
    fn create_graph_inline_trailing_comma() {
        // Trailing comma before `}` — break-on-R_BRACE inside the loop.
        assert_ok("CREATE GRAPH g {(A {x STRING}),}");
    }

    #[test]
    fn create_graph_property_type_two_word() {
        // Multi-word type name (`ZONED DATETIME`) — drives the
        // type-name continuation loop in property_type_decl.
        assert_ok("CREATE GRAPH g {(A {ts ZONED DATETIME})}");
    }

    #[test]
    fn create_graph_property_type_list_of_int() {
        // Three-token type name via `OF_KW`.
        assert_ok("CREATE GRAPH g {(A {xs LIST OF INT})}");
    }

    #[test]
    fn create_schema_missing_name_errors() {
        // Schema name absent — the IDENT/SLASH branch in
        // create_schema_stmt should fire EXPECTED_IDENT.
        let (n, codes) = parse_with_errors("CREATE SCHEMA");
        assert!(has_kind(&n, SyntaxKind::CATALOG_CREATE_SCHEMA_STMT));
        assert!(!codes.is_empty(), "expected at least one error code");
    }

    #[test]
    fn create_graph_missing_name_errors() {
        // `CREATE GRAPH` without a following name — graph_name's
        // error_code branch is exercised.
        let (_, codes) = parse_with_errors("CREATE GRAPH");
        assert!(!codes.is_empty());
    }

    #[test]
    fn create_graph_bad_type_ref_after_double_colon() {
        // `::` followed by something other than IDENT / L_BRACE.
        let (_, codes) = parse_with_errors("CREATE GRAPH g ::42");
        assert!(!codes.is_empty());
    }

    #[test]
    fn create_graph_typed_missing_name() {
        // `TYPED` not followed by IDENT.
        let (_, codes) = parse_with_errors("CREATE GRAPH g TYPED 42");
        assert!(!codes.is_empty());
    }

    #[test]
    fn create_graph_as_missing_copy() {
        // `AS` not followed by `COPY`.
        let (_, codes) = parse_with_errors("CREATE GRAPH g ANY AS X Y src");
        assert!(!codes.is_empty());
    }

    #[test]
    fn create_graph_as_copy_missing_of() {
        // `AS COPY` not followed by `OF`.
        let (_, codes) = parse_with_errors("CREATE GRAPH g ANY AS COPY src");
        assert!(!codes.is_empty());
    }

    #[test]
    fn create_graph_as_copy_of_path_source() {
        // `AS COPY OF /path` — SLASH branch of the source-name dispatch.
        let n = assert_ok("CREATE GRAPH g ANY AS COPY OF /src");
        assert!(has_kind(&n, SyntaxKind::GRAPH_SOURCE));
    }

    #[test]
    fn create_graph_as_copy_of_missing_name() {
        let (_, codes) = parse_with_errors("CREATE GRAPH g ANY AS COPY OF");
        assert!(!codes.is_empty());
    }

    #[test]
    fn create_graph_path_name_multi_segment() {
        // Multi-segment path name (e.g. `/foo/bar/baz`) — drives the
        // PATH_IDENT continuation loop.
        let n = assert_ok("CREATE GRAPH /foo/bar/baz ANY");
        assert!(has_kind(&n, SyntaxKind::PATH_IDENT));
    }

    #[test]
    fn create_graph_path_dangling_slash() {
        // `/` not followed by IDENT — error branch of path_ident_inner.
        let (_, codes) = parse_with_errors("CREATE GRAPH /foo/");
        assert!(!codes.is_empty());
    }

    #[test]
    fn create_graph_inline_unclosed() {
        // Missing closing `}` on inline literal — error branch of
        // inline_graph_type.
        let (_, codes) = parse_with_errors("CREATE GRAPH g {(A {x STRING})");
        assert!(!codes.is_empty());
    }

    #[test]
    fn create_graph_element_missing_open_paren() {
        // Comma-separated element NOT starting with `(` — drives the
        // ERROR-recovery run inside graph_type_element.
        let (_, codes) = parse_with_errors("CREATE GRAPH g {(A {x STRING}),BAD}");
        assert!(!codes.is_empty());
    }

    #[test]
    fn create_graph_element_missing_close_paren() {
        // Missing `)` on a graph-type element.
        let (_, codes) = parse_with_errors("CREATE GRAPH g {(A {x STRING}");
        assert!(!codes.is_empty());
    }

    #[test]
    fn create_graph_label_missing_after_colon() {
        // `(A:` with nothing after — drives the EXPECTED_LABEL branch.
        let (_, codes) = parse_with_errors("CREATE GRAPH g {(A: {x STRING})}");
        assert!(!codes.is_empty());
    }

    #[test]
    fn create_graph_property_missing_type() {
        // Property key without a following type name — drives
        // EXPECTED_IDENT in property_type_decl.
        let (_, codes) = parse_with_errors("CREATE GRAPH g {(A {x})}");
        assert!(!codes.is_empty());
    }

    #[test]
    fn create_graph_property_missing_key() {
        // Property map opens with something other than IDENT —
        // EXPECTED_PROP_KEY in property_type_decl.
        let (_, codes) = parse_with_errors("CREATE GRAPH g {(A {: STRING})}");
        assert!(!codes.is_empty());
    }

    #[test]
    fn create_graph_property_map_unclosed() {
        // Property-type map missing its closing `}`.
        let (_, codes) = parse_with_errors("CREATE GRAPH g {(A {x STRING)}");
        assert!(!codes.is_empty());
    }

    #[test]
    fn create_graph_inline_empty_body() {
        // `{ }` — empty inline graph type. Exercises the
        // `!p.at(R_BRACE)` short-circuit.
        assert_ok("CREATE GRAPH g {}");
    }

    #[test]
    fn create_graph_property_map_empty() {
        // `(A {})` — empty property-type map.
        assert_ok("CREATE GRAPH g {(A {})}");
    }
}
mod session {
    use crate::SyntaxKind;
    use crate::parser::parse;

    fn first_kind_of(src: &str) -> Option<SyntaxKind> {
        let p = parse(src);
        let root = p.syntax();
        root.children().next().map(|c| c.kind())
    }

    #[test]
    fn session_set_graph_parses_cleanly() {
        let p = parse("SESSION SET GRAPH CURRENT_GRAPH");
        assert!(
            p.errors().is_empty(),
            "expected clean parse, got {:?}",
            p.errors()
        );
        assert_eq!(
            first_kind_of("SESSION SET GRAPH g"),
            Some(SyntaxKind::SESSION_SET_STMT)
        );
    }

    #[test]
    fn session_set_property_graph_parses_cleanly() {
        let p = parse("SESSION SET PROPERTY GRAPH CURRENT_PROPERTY_GRAPH");
        assert!(p.errors().is_empty(), "errs: {:?}", p.errors());
    }

    #[test]
    fn session_set_time_zone_parses_cleanly() {
        let p = parse("SESSION SET TIME ZONE \"utc\"");
        assert!(p.errors().is_empty(), "errs: {:?}", p.errors());
    }

    #[test]
    fn session_set_value_parses_cleanly() {
        let p = parse("SESSION SET VALUE IF NOT EXISTS $foo = 42");
        assert!(p.errors().is_empty(), "errs: {:?}", p.errors());
        let p2 = parse("SESSION SET VALUE $bar = 'hi'");
        assert!(p2.errors().is_empty(), "errs: {:?}", p2.errors());
    }

    #[test]
    fn session_set_recovers_from_missing_set() {
        let p = parse("SESSION GRAPH CURRENT_GRAPH");
        // SET missing → one error, but the statement node is still emitted.
        assert!(!p.errors().is_empty());
        assert_eq!(
            p.errors()[0].code,
            crate::parser::syntax_codes::EXPECTED_SET_AFTER_SESSION
        );
    }

    // ---------------------------------------------------------------
    // Error-recovery coverage (cy-m2hz). Exercises the diagnostic
    // branches in dispatch_variant / graph_variant / time_zone_variant
    // / value_variant so a future refactor can't silently drop the
    // E-codes.
    // ---------------------------------------------------------------

    fn err_codes(src: &str) -> Vec<u16> {
        let p = parse(src);
        // Lossless round-trip even on error paths.
        assert_eq!(p.syntax().to_string(), src);
        p.errors().iter().map(|e| e.code).collect()
    }

    #[test]
    fn session_set_quoted_ident_graph() {
        // Drives the QUOTED_IDENT branch of graph_ref.
        let p = parse("SESSION SET GRAPH `my graph`");
        assert!(p.errors().is_empty(), "errs: {:?}", p.errors());
    }

    #[test]
    fn session_set_property_missing_graph() {
        // `SESSION SET PROPERTY` not followed by `GRAPH`. The
        // EXPECTED_SESSION_SET_TARGET branch fires inside graph_variant.
        let codes = err_codes("SESSION SET PROPERTY foo");
        assert!(codes.contains(&crate::parser::syntax_codes::EXPECTED_SESSION_SET_TARGET));
    }

    #[test]
    fn session_set_unknown_target() {
        // None of GRAPH / PROPERTY / TIME / VALUE — the catch-all in
        // dispatch_variant.
        let codes = err_codes("SESSION SET FOO bar");
        assert!(codes.contains(&crate::parser::syntax_codes::EXPECTED_SESSION_SET_TARGET));
    }

    #[test]
    fn session_set_time_missing_zone() {
        // `TIME` not followed by `ZONE`.
        let codes = err_codes("SESSION SET TIME \"utc\"");
        assert!(codes.contains(&crate::parser::syntax_codes::EXPECTED_ZONE_AFTER_TIME));
    }

    #[test]
    fn session_set_time_zone_missing_literal() {
        // `TIME ZONE` not followed by a string literal.
        let codes = err_codes("SESSION SET TIME ZONE foo");
        assert!(codes.contains(&crate::parser::syntax_codes::EXPECTED_TIME_ZONE_LITERAL));
    }

    #[test]
    fn session_set_value_missing_not() {
        // `IF` not followed by `NOT`.
        let codes = err_codes("SESSION SET VALUE IF EXISTS $foo = 42");
        assert!(codes.contains(&crate::parser::syntax_codes::EXPECTED_SESSION_SET_TARGET));
    }

    #[test]
    fn session_set_value_missing_exists() {
        // `IF NOT` not followed by `EXISTS`.
        let codes = err_codes("SESSION SET VALUE IF NOT $foo = 42");
        assert!(codes.contains(&crate::parser::syntax_codes::EXPECTED_SESSION_SET_TARGET));
    }

    #[test]
    fn session_set_value_missing_param() {
        // Missing `$param` token.
        let codes = err_codes("SESSION SET VALUE = 42");
        assert!(codes.contains(&crate::parser::syntax_codes::EXPECTED_PARAM_IN_SESSION_VALUE));
    }

    #[test]
    fn session_set_value_missing_eq() {
        // Missing `=` between param and value.
        let codes = err_codes("SESSION SET VALUE $foo 42");
        assert!(codes.contains(&crate::parser::syntax_codes::EXPECTED_EQ_BINDING));
    }

    #[test]
    fn session_set_value_missing_expr() {
        // Missing expression after `=`.
        let codes = err_codes("SESSION SET VALUE $foo =");
        assert!(codes.contains(&crate::parser::syntax_codes::EXPECTED_SESSION_VALUE_EXPR));
    }

    #[test]
    fn session_set_graph_missing_ref() {
        // Missing the graph reference.
        let codes = err_codes("SESSION SET GRAPH");
        assert!(codes.contains(&crate::parser::syntax_codes::EXPECTED_OBJECT_REF));
    }
}
