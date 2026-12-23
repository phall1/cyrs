//! Diagnostic code registry (spec 0001 §10.2).
//!
//! Codes are **stable**. Once assigned, a code's meaning cannot change.
//! New checks get new codes; removed checks leave their code retired,
//! never reused. CI (§17.2 / §17.6) enforces uniqueness.
//!
//! Code ranges:
//!
//! | Range           | Meaning                                  |
//! | --------------- | ---------------------------------------- |
//! | `E0001..=E0999` | Syntax (lexer + parser)                  |
//! | `E1000..=E1999` | Name resolution                          |
//! | `E2000..=E2999` | Semantic — schema-free                   |
//! | `E3000..=E3999` | Semantic — schema-aware                  |
//! | `E4000..=E4499` | Dialect / compatibility                  |
//! | `E4500..=E4999` | **Reserved — embedder-owned** (see below)|
//! | `E5000..=E5999` | Type system                              |
//! | `W6000..=W6999` | Style / lint warnings                    |
//! | `W7000..=W7999` | Performance warnings                     |
//! | `N8000..=N8999` | Informational notes                      |
//!
//! # Embedder-owned reserved range (`E4500..=E4999`)
//!
//! The `E4500..=E4999` block is **permanently reserved for external
//! embedders** (hosts that embed cyrs as a query-language front-end).
//! Such hosts routinely need to reject queries for reasons cyrs cannot
//! diagnose — concerns of their own storage model (label not registered,
//! a `MERGE` key not backed by a constraint, label-set arithmetic that
//! the host cannot support, etc.). Those rejections need diagnostic
//! codes, but they are not cyrs's to mint.
//!
//! This is a **stable policy**: cyrs's own [`DiagCode`] enum will never
//! mint a code whose numeric discriminant falls in `4500..=4999`. cyrs's
//! native dialect / compatibility codes are confined to `E4000..=E4499`.
//! An embedder may therefore allocate `E4500..=E4999` for its own
//! diagnostics with no risk that a future cyrs release collides with it.
//!
//! The guarantee is mechanically enforced: `tests/registry.rs` asserts
//! that no entry of [`DiagCode::ALL`] lands in the reserved range, so
//! adding a native code there fails CI. The reservation is policy +
//! test only — cyrs does not itself define an `E45xx` variant, since
//! the codes in that range belong to the embedder, not to cyrs.

use core::fmt;

/// Declares [`DiagCode`] from the one list of codes below.
macro_rules! codes {
    ($($(#[$doc:meta])* $code:ident = $number:literal,)*) => {
        /// Stable diagnostic code. Rendered as `E0001` / `W6011`.
        ///
        /// # Reserved range
        ///
        /// The numeric range `4500..=4999` (`E4500..=E4999`) is **reserved for
        /// external embedders** and will never be assigned a native cyrs
        /// variant — see the [module docs](self) for the full policy. cyrs's
        /// own dialect / compatibility codes live in `E4000..=E4499`.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
        #[allow(non_camel_case_types)]
        pub enum DiagCode {
            $($(#[$doc])* $code = $number,)*
        }

        impl DiagCode {
            /// Every registered code, in numeric order.
            pub const ALL: &'static [DiagCode] = &[$(Self::$code),*];

            /// The stable wire form: `E0001`, `W6011`.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$code => stringify!($code),)*
                }
            }
        }
    };
}

codes! {
    // --- syntax ---

    /// Generic / unclassified syntax error.
    E0001 = 1,
    /// Unexpected token encountered.
    E0002 = 2,
    /// Unclosed string literal (missing closing quote).
    E0004 = 4,
    /// Unclosed block comment (missing `*/`).
    E0005 = 5,
    /// Invalid numeric literal (bad digits or suffix).
    E0006 = 6,
    /// Expected a statement (clause keyword) but found something else.
    E0007 = 7,
    /// Expected `;` or end of input after statement.
    E0008 = 8,
    /// Expected `(` to start a node pattern.
    E0009 = 9,
    /// Expected a node pattern after a relationship pattern.
    E0010 = 10,
    /// Expected `)` to close a node pattern.
    E0011 = 11,
    /// Expected `-` or `->` to close a relationship pattern.
    E0014 = 14,
    /// Expected `]` to close a relationship detail block.
    E0015 = 15,
    /// Expected a label name after `:`.
    E0016 = 16,
    /// Expected a relationship type name after `:`.
    E0017 = 17,
    /// Expected `}` to close a property map.
    E0018 = 18,
    /// Expected a property key identifier.
    E0019 = 19,
    /// Expected `:` separating a property key from its value.
    E0020 = 20,
    /// Expected an expression for a property value.
    E0021 = 21,
    /// Expected an identifier.
    E0022 = 22,
    /// Too deeply nested.
    E0023 = 23,
    /// Expected an operand after a unary operator.
    E0024 = 24,
    /// Expected `NULL` after `IS` (or `IS NOT`).
    E0025 = 25,
    /// Expected a right-hand side operand for a binary expression.
    E0026 = 26,
    /// Expected an expression inside parentheses.
    E0027 = 27,
    /// Expected `)` to close a parenthesised expression.
    E0028 = 28,
    /// Expected `WITH` after `STARTS` (i.e. `STARTS WITH`).
    E0029 = 29,
    /// Expected `WITH` after `ENDS` (i.e. `ENDS WITH`).
    E0030 = 30,
    /// Expected a property key name after `.`.
    E0031 = 31,
    /// Expected an index expression inside `[…]`.
    E0032 = 32,
    /// Expected `]` to close a subscript / index expression.
    E0033 = 33,
    /// Expected `)` to close a function call argument list.
    E0034 = 34,
    /// Expected a function call argument expression.
    E0035 = 35,
    /// Expected an expression in a `RETURN` item.
    E0036 = 36,
    /// Expected an identifier after `AS` (alias).
    E0037 = 37,
    /// Expected `BY` after `ORDER` (i.e. `ORDER BY`).
    E0038 = 38,
    /// Expected an expression in an `ORDER BY` item.
    E0039 = 39,
    /// Expected an expression after `SKIP`.
    E0040 = 40,
    /// Expected an expression after `LIMIT`.
    E0041 = 41,
    /// Expected `MATCH` or `CALL` after `OPTIONAL`.
    E0042 = 42,
    /// Expected an expression after `WHERE`.
    E0043 = 43,
    /// Expected a clause keyword (`MATCH`, `WITH`, `RETURN`, …).
    E0045 = 45,
    /// Invalid escape sequence in a string literal.
    E0046 = 46,
    /// Expected an expression in a list literal.
    E0047 = 47,
    /// Expected `]` to close a list literal.
    E0048 = 48,
    /// Expected a key in a map literal.
    E0049 = 49,
    /// Expected `:` in a map literal entry.
    E0050 = 50,
    /// Expected an expression for a map literal value.
    E0051 = 51,
    /// Expected `}` to close a map literal.
    E0052 = 52,
    /// Expected an expression after `UNWIND`.
    E0053 = 53,
    /// Expected `AS` after an `UNWIND` expression.
    E0054 = 54,
    /// Expected a pattern after `CREATE`.
    E0055 = 55,
    /// Expected a pattern after `MERGE`.
    E0056 = 56,
    /// Expected a SET item (property assignment or label add).
    E0057 = 57,
    /// Expected a REMOVE item (property access or label).
    E0058 = 58,
    /// Expected an expression after `DELETE`.
    E0059 = 59,
    /// Expected `DELETE` after `DETACH`.
    E0060 = 60,
    /// Expected `CREATE` or `MATCH` after `ON` in a MERGE action.
    E0061 = 61,
    /// Expected `]` to close an index or a slice.
    E0064 = 64,
    /// Expected `IN` between the list-predicate binder and its source expression.
    E0066 = 66,
    /// Expected `)` to close a list-predicate expression.
    E0067 = 67,
    /// Expected `|` or `]` in list comprehension.
    E0069 = 69,
    /// Expected `THEN` in a `CASE` arm.
    E0070 = 70,
    /// Expected `END` to close a `CASE` expression.
    E0071 = 71,
    /// Expected `)` to close `EXISTS(…)`.
    E0072 = 72,
    /// Expected a procedure name after `CALL`.
    E0073 = 73,
    /// Expected `)` to close a `CALL` argument list.
    E0074 = 74,
    /// Expected a column name in `YIELD`.
    E0075 = 75,
    /// Expected `)` to close `shortestPath` / `allShortestPaths`.
    E0077 = 77,
    /// Expected `}` to close a map projection.
    E0078 = 78,
    /// Expected a property name or `*` after `.` in a map projection.
    E0079 = 79,
    /// Expected `:` in a map projection.
    E0080 = 80,
    /// Expected expression for map projection literal value.
    E0081 = 81,
    /// Expected an item in map projection: `.name`, `key: expr`, `.*`, or `*`.
    E0082 = 82,
    /// Expected a pattern after `INSERT`.
    E0083 = 83,
    /// Expected an expression after `FILTER`.
    E0084 = 84,
    /// Expected a name after `EXCLUDE`.
    E0086 = 86,
    /// Expected a type after `IS TYPED`.
    E0088 = 88,
    /// Expected a type after `::`.
    E0089 = 89,
    /// Expected `ELEMENTS` after `REPEATABLE` (or `EDGES` after `DIFFERENT`) in a
    /// `MATCH` path-mode prefix (GQL §10.6.3).
    E0090 = 90,
    /// Expected `SET` after `SESSION` (GQL §14.15).
    E0091 = 91,
    /// Expected `GRAPH`, `PROPERTY`, `TIME`, or `VALUE` after `SESSION SET` (GQL
    /// §14.15).
    E0092 = 92,
    /// Expected `ZONE` after `SESSION SET TIME`.
    E0094 = 94,
    /// Expected string literal time-zone after `SESSION SET TIME ZONE`.
    E0095 = 95,
    /// Expected `$param` in `SESSION SET VALUE`.
    E0096 = 96,
    /// Expected expression after `=` in `SESSION SET VALUE`.
    E0098 = 98,
    /// Expected `BY` after `GROUP` in a `RETURN ... GROUP BY` trailer (GQL
    /// §14.13.3).
    E0099 = 99,
    /// Expected expression in `GROUP BY`.
    E0100 = 100,
    /// Expected a label expression after `!` in a label negation (GQL §16.4).
    E0101 = 101,
    /// Expected `)` to close a parenthesised label expression (GQL §16.4).
    E0102 = 102,
    /// Expected a label expression — a label name, `%`, `!`, or `(` (GQL §16.4).
    E0103 = 103,
    /// Expected `FIRST` or `LAST` after `NULLS` in a sort specification's
    /// `nullOrdering` trailer (GQL §14.13.6).
    E0104 = 104,
    /// Expected expression after `OFFSET` (GQL §14.13.7).
    E0105 = 105,
    /// Expected `|` before the projection of a pattern comprehension `[(a)-->(b)
    /// WHERE p | e]` (openCypher 9 `PatternComprehension`).
    E0106 = 106,
    /// Expected `}` to close a block.
    E0107 = 107,
    /// Expected a `{ … }` block.
    E0108 = 108,
    /// Expected a graph, schema or type name.
    E0109 = 109,
    /// Expected `=` in a variable definition.
    E0110 = 110,
    /// Expected `IN` in `FOR`.
    E0111 = 111,
    /// Expected a graph pattern or query after `SELECT … FROM`.
    E0112 = 112,
    /// Expected a path pattern.
    E0113 = 113,
    /// Expected a quantifier bound.
    E0114 = 114,
    /// Expected a simplified path element.
    E0115 = 115,
    /// Expected a type.
    E0116 = 116,
    /// Expected a predicate after `IS`.
    E0117 = 117,
    /// Expected a session command.
    E0118 = 118,
    /// Expected `TRANSACTION`.
    E0119 = 119,
    /// Expected what to create or drop.
    E0120 = 120,

    // --- name resolution ---

    /// Unresolved variable reference.
    E1001 = 1001,
    /// A variable hides an outer one. A warning, and only on request.
    E1002 = 1002,
    /// A name is introduced twice where it must be new (`CREATE (n)` over a bound
    /// `n`, `UNWIND … AS x` over a visible `x`).
    E1006 = 1006,
    /// Two result columns share a name.
    E1007 = 1007,
    /// An expression carried through `WITH` or a subquery needs `AS name`.
    E1008 = 1008,
    /// A graph type names a node type that it does not define.
    E1009 = 1009,

    // --- semantics, no schema needed ---

    /// A node, relationship or path in arithmetic.
    E2007 = 2007,
    /// A variable of the wrong kind in a pattern, such as a path where a node is
    /// expected.
    E2008 = 2008,
    /// Arithmetic with something that is not a number.
    E2009 = 2009,
    /// String-operator operand has a non-string type.
    E2010 = 2010,
    /// Boolean-operator operand has a non-boolean type.
    E2011 = 2011,
    /// `IN` list element type mismatch.
    E2012 = 2012,
    /// `IN` right-hand operand is not a list.
    E2013 = 2013,
    /// One relationship variable is used for two relationships of a pattern.
    E2014 = 2014,
    /// `RETURN *` or `WITH *` with no variables in scope.
    E2015 = 2015,
    /// The arms of `UNION`, `EXCEPT`, `INTERSECT` or `OTHERWISE` return different
    /// columns.
    E2016 = 2016,
    /// `UNION` and `UNION ALL` (or other set operators) mixed without a block.
    E2017 = 2017,
    /// A clause where the language does not allow it.
    E2018 = 2018,
    /// A query that neither returns a result nor changes anything.
    E2019 = 2019,
    /// A numeric literal that does not fit its type.
    E2020 = 2020,
    /// An aggregate function where rows are not grouped (`WHERE count(*) > 1`).
    E2021 = 2021,
    /// An aggregate function inside another.
    E2022 = 2022,
    /// An expression mixes aggregates with values that are not grouping keys.
    E2023 = 2023,
    /// A pattern that can be matched but not created.
    E2024 = 2024,
    /// `SKIP`, `LIMIT` and similar need a value that does not depend on the row.
    E2025 = 2025,
    /// A negative number where a count is needed.
    E2026 = 2026,
    /// A construct whose parts are valid but whose combination is not.
    E2027 = 2027,
    /// A value of the wrong kind for its use (`DELETE 1`, `LIMIT 1.5`,
    /// `[1].name`).
    E2028 = 2028,

    // --- semantics against a schema ---

    /// Unknown node label.
    E3001 = 3001,
    /// Unknown relationship type.
    E3002 = 3002,
    /// A property that the schema does not declare for the labels or the type.
    E3003 = 3003,
    /// Property type mismatch.
    E3004 = 3004,
    /// Unknown function name.
    E3006 = 3006,
    /// Function or procedure arity mismatch.
    E3007 = 3007,
    /// Unknown procedure name.
    E3008 = 3008,
    /// The properties of a `MERGE` are not a key of the schema, so it may match
    /// several elements.
    E3009 = 3009,
    /// A schema file uses a type whose values are not checked.
    E3010 = 3010,
    /// A relationship pattern connects labels that its type does not connect.
    E3012 = 3012,
    /// `YIELD` names a column that the procedure does not return.
    E3013 = 3013,

    // --- dialects (E4500–E4999 belongs to embedders) ---

    /// `!` in a label expression, which openCypher does not have.
    E4010 = 4010,
    /// A function of the APOC library.
    E4016 = 4016,
    /// A session command, which openCypher does not have.
    E4020 = 4020,
    /// `CREATE GRAPH` and the like, which openCypher does not have.
    E4021 = 4021,
    /// Labels that the schema says no node can have together.
    E4023 = 4023,
    /// GQL syntax that openCypher does not have.
    E4024 = 4024,
    /// `a OR b XOR c`, which GQL and openCypher group differently. A warning; we
    /// follow openCypher.
    E4025 = 4025,

    // --- types ---

    /// Two types that cannot be the same.
    E5003 = 5003,
    /// Indexing or slicing applied to a non-list expression.
    E5010 = 5010,
    /// List-predicate iterable is not a list.
    E5011 = 5011,
    /// Built-in function argument kind mismatch.
    E5012 = 5012,

    // --- style ---

    /// No relationship type of the schema uses this label.
    W6010 = 6010,
    /// A variable of a pattern is never used.
    W6011 = 6011,
    /// A `MATCH` repeats an earlier one.
    W6012 = 6012,
    /// A pattern without labels, although there is a schema.
    W6013 = 6013,
    /// Two `MATCH` clauses share no variable, so every row of one meets every row
    /// of the other.
    W6014 = 6014,
    /// `RETURN *` returns very many variables.
    W6015 = 6015,
    /// A condition on what `OPTIONAL MATCH` found, which removes the rows without
    /// a match. Put it into the `MATCH`.
    W6016 = 6016,


}

impl DiagCode {
    /// Severity letter derived from the numeric range (spec §10.2).
    ///
    /// `0..=5999` → `'E'`, `6000..=7999` → `'W'`, `8000..=8999` → `'N'`.
    /// Panics if the discriminant falls outside any registered range —
    /// the [`ALL`](Self::ALL) invariants enforced by `tests/registry.rs`
    /// make this unreachable at runtime.
    #[must_use]
    pub const fn severity_char(self) -> char {
        match self as u32 {
            0..=5999 => 'E',
            6000..=7999 => 'W',
            8000..=8999 => 'N',
            _ => panic!("DiagCode discriminant outside any registered range"),
        }
    }

    /// Recover the typed [`DiagCode`] for a numeric discriminant.
    ///
    /// Returns `None` for any value not registered in [`DiagCode::ALL`]
    /// (including retired codes). Embedders that map cyrs errors to
    /// their own typed errors should prefer this over matching on raw
    /// `u16` values from [`cyrs_syntax::SyntaxError::code`] — names
    /// survive renumbering, magic numbers do not (cy-emb3).
    ///
    /// # Examples
    ///
    /// ```
    /// use cyrs_diag::DiagCode;
    /// assert_eq!(DiagCode::try_from_u16(9), Some(DiagCode::E0009));
    /// assert_eq!(DiagCode::try_from_u16(6011), Some(DiagCode::W6011));
    /// assert_eq!(DiagCode::try_from_u16(9999), None);
    /// ```
    #[must_use]
    pub fn try_from_u16(numeric: u16) -> Option<DiagCode> {
        let at = Self::ALL
            .binary_search_by_key(&numeric, |c| *c as u16)
            .ok()?;
        Some(Self::ALL[at])
    }

    /// Recover the typed [`DiagCode`] for a numeric discriminant, or
    /// fall back to [`DiagCode::E0001`] for unknown values.
    ///
    /// Convenience for diagnostic-rendering paths that must always
    /// produce a code (e.g. [`from`](From::from) impl on
    /// [`cyrs_syntax::SyntaxError`]). Prefer
    /// [`try_from_u16`](Self::try_from_u16) when the embedder needs to
    /// distinguish "unknown code" from "registered E0001" (cy-emb3).
    #[must_use]
    pub fn from_u16_or_e0001(numeric: u16) -> DiagCode {
        Self::try_from_u16(numeric).unwrap_or(Self::E0001)
    }
}

impl fmt::Display for DiagCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Lift a [`cyrs_syntax::SyntaxError`] to its typed [`DiagCode`].
///
/// `cyrs-syntax` carries diagnostic codes as `u16` to avoid a
/// reverse dependency on `cyrs-diag` (spec §3 crate graph).
/// Embedders that already depend on `cyrs-diag` for rendering can
/// recover the typed enum without re-implementing the lookup table:
///
/// ```no_run
/// use cyrs_diag::DiagCode;
/// use cyrs_syntax::parse;
///
/// let parse = parse("MATCH");
/// // First syntax error from a deliberately broken query.
/// let err = parse.errors().first().expect("at least one error");
/// let code: DiagCode = DiagCode::from(err);
/// // Match on a stable name — survives any future renumbering.
/// match code {
///     DiagCode::E0001 | DiagCode::E0007 | DiagCode::E0045 => { /* generic / clause-level */ }
///     _ => { /* other syntax codes */ }
/// }
/// ```
///
/// Unknown numeric codes fall back to [`DiagCode::E0001`] — see
/// [`DiagCode::try_from_u16`] for a fallible alternative (cy-emb3).
impl From<&cyrs_syntax::SyntaxError> for DiagCode {
    fn from(err: &cyrs_syntax::SyntaxError) -> Self {
        Self::from_u16_or_e0001(err.code)
    }
}
