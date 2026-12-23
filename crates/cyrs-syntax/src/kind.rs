//! `SyntaxKind`: every token and node kind in the CST.
//!
//! Raw values are pinned. Partitions: trivia 0-15, names and literals 16-47,
//! punctuation 48-127, keywords 128-319, nodes 320-767, sentinels 768+.
//!
//! The enum and its decoder come from one list, so they cannot drift. The
//! keyword table below is the only place a keyword's spelling appears.

#![allow(non_camel_case_types)]
#![allow(missing_docs)]

macro_rules! syntax_kinds {
    ($($name:ident = $raw:literal,)*) => {
        /// Token and node kinds. See the module docs for the partitions.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr(u16)]
        #[non_exhaustive]
        pub enum SyntaxKind { $($name = $raw,)* }

        impl SyntaxKind {
            /// Decode a raw kind; `None` for values that are not assigned.
            #[inline]
            #[must_use]
            pub const fn from_u16(raw: u16) -> Option<Self> {
                // Asked for every node and token visited: a table beats a `match`.
                static TABLE: [Option<SyntaxKind>; 1024] = {
                    let mut table = [None; 1024];
                    $(table[$raw] = Some(SyntaxKind::$name);)*
                    table
                };
                if raw < 1024 { TABLE[raw as usize] } else { None }
            }

            #[cfg(test)]
            const ALL: &'static [Self] = &[$(Self::$name,)*];
        }
    };
}

syntax_kinds! {
    // Trivia
    WHITESPACE = 0,
    LINE_COMMENT = 1,
    BLOCK_COMMENT = 2,

    // Names and literals
    IDENT = 16,
    QUOTED_IDENT = 17,
    INT_LITERAL = 18,
    FLOAT_LITERAL = 19,
    STRING_LITERAL = 20,
    PARAM = 21,
    SUBST_PARAM = 24,
    BYTE_STRING_LITERAL = 25,

    // Punctuation
    L_PAREN = 48,
    R_PAREN = 49,
    L_BRACK = 50,
    R_BRACK = 51,
    L_BRACE = 52,
    R_BRACE = 53,
    COMMA = 54,
    SEMI = 55,
    COLON = 56,
    DOUBLE_COLON = 57,
    DOT = 58,
    DOT_DOT = 59,
    PIPE = 60,
    STAR = 61,
    PLUS = 62,
    MINUS = 63,
    SLASH = 64,
    PERCENT = 65,
    CARET = 66,
    EQ = 67,
    NEQ = 68,
    BANG_EQ = 69,
    LT = 70,
    LE = 71,
    GT = 72,
    GE = 73,
    ARROW_R = 74,
    ARROW_L = 75,
    REGEX_EQ = 76,
    DOLLAR = 77,
    BANG = 78,
    AMP = 79,
    TILDE = 80,
    QUESTION = 81,
    CONCAT = 82,
    MULTISET_ALT = 83,
    FAT_ARROW = 84,

    // Keywords
    MATCH_KW = 128,
    OPTIONAL_KW = 129,
    WHERE_KW = 130,
    WITH_KW = 131,
    RETURN_KW = 132,
    CREATE_KW = 133,
    MERGE_KW = 134,
    DELETE_KW = 135,
    DETACH_KW = 136,
    SET_KW = 137,
    REMOVE_KW = 138,
    UNWIND_KW = 139,
    CALL_KW = 140,
    YIELD_KW = 141,
    ON_KW = 142,
    AS_KW = 143,
    AND_KW = 144,
    OR_KW = 145,
    XOR_KW = 146,
    NOT_KW = 147,
    IN_KW = 148,
    IS_KW = 149,
    NULL_KW = 150,
    TRUE_KW = 151,
    FALSE_KW = 152,
    CASE_KW = 153,
    WHEN_KW = 154,
    THEN_KW = 155,
    ELSE_KW = 156,
    END_KW = 157,
    ORDER_KW = 158,
    BY_KW = 159,
    ASC_KW = 160,
    ASCENDING_KW = 161,
    DESC_KW = 162,
    DESCENDING_KW = 163,
    SKIP_KW = 164,
    LIMIT_KW = 165,
    DISTINCT_KW = 166,
    UNION_KW = 167,
    ALL_KW = 168,
    STARTS_KW = 169,
    ENDS_KW = 170,
    CONTAINS_KW = 171,
    DIV_KW = 172,
    MOD_KW = 173,
    COUNT_KW = 174,
    EXISTS_KW = 175,
    SHORTESTPATH_KW = 176,
    ALLSHORTESTPATHS_KW = 177,
    ANY_KW = 178,
    NONE_KW = 179,
    SINGLE_KW = 180,
    INSERT_KW = 181,
    FILTER_KW = 182,
    EXCLUDE_KW = 183,
    SHORTEST_KW = 184,
    TYPED_KW = 185,
    REPEATABLE_KW = 186,
    ELEMENTS_KW = 187,
    DIFFERENT_KW = 188,
    EDGES_KW = 189,
    GRAPH_KW = 190,
    SCHEMA_KW = 191,
    COPY_KW = 192,
    OF_KW = 193,
    NEXT_KW = 194,
    SESSION_KW = 195,
    ZONE_KW = 196,
    GROUP_KW = 197,
    OFFSET_KW = 198,
    NULLS_KW = 199,
    FIRST_KW = 200,
    LAST_KW = 201,
    UNKNOWN_KW = 202,
    BINDING_KW = 203,
    BINDINGS_KW = 204,
    TABLE_KW = 205,
    PROPERTY_KW = 206,
    ORDINALITY_KW = 207,
    TYPE_KW = 208,
    TRANSACTION_KW = 209,
    READ_KW = 210,
    WRITE_KW = 211,
    ONLY_KW = 212,
    KEEP_KW = 213,
    WALK_KW = 214,
    TRAIL_KW = 215,
    SIMPLE_KW = 216,
    ACYCLIC_KW = 217,
    GROUPS_KW = 218,
    EDGE_KW = 219,
    RELATIONSHIP_KW = 220,
    RELATIONSHIPS_KW = 221,
    ELEMENT_KW = 222,
    NODE_KW = 223,
    VERTEX_KW = 224,
    DIRECTED_KW = 225,
    UNDIRECTED_KW = 226,
    CONNECTING_KW = 227,
    TO_KW = 228,
    LABEL_KW = 229,
    LABELS_KW = 230,
    LABELED_KW = 231,
    SOURCE_KW = 232,
    DESTINATION_KW = 233,
    NORMALIZED_KW = 234,
    NFC_KW = 235,
    NFD_KW = 236,
    NFKC_KW = 237,
    NFKD_KW = 238,
    WITHOUT_KW = 239,
    SELECT_KW = 240,
    FROM_KW = 241,
    HAVING_KW = 242,
    LET_KW = 243,
    FOR_KW = 244,
    USE_KW = 245,
    FINISH_KW = 246,
    DROP_KW = 247,
    EXCEPT_KW = 248,
    INTERSECT_KW = 249,
    OTHERWISE_KW = 250,
    NODETACH_KW = 251,
    VALUE_KW = 252,
    AT_KW = 253,
    HOME_SCHEMA_KW = 254,
    CURRENT_SCHEMA_KW = 255,
    HOME_GRAPH_KW = 256,
    HOME_PROPERTY_GRAPH_KW = 257,
    CURRENT_GRAPH_KW = 258,
    CURRENT_PROPERTY_GRAPH_KW = 259,
    VARIABLE_KW = 260,
    IF_KW = 261,
    REPLACE_KW = 262,
    LIKE_KW = 263,
    START_KW = 264,
    COMMIT_KW = 265,
    ROLLBACK_KW = 266,
    RESET_KW = 267,
    CLOSE_KW = 268,
    PARAMETER_KW = 269,
    PARAMETERS_KW = 270,
    CHARACTERISTICS_KW = 271,
    TIME_KW = 272,
    PATH_KW = 273,
    PATHS_KW = 274,
    IMPLIES_KW = 275,
    LIST_KW = 276,
    ARRAY_KW = 277,
    RECORD_KW = 278,
    CAST_KW = 279,
    LEADING_KW = 280,
    TRAILING_KW = 281,
    BOTH_KW = 282,
    TRIM_KW = 283,
    DATE_KW = 284,
    DATETIME_KW = 285,
    TIMESTAMP_KW = 286,
    DURATION_KW = 287,
    DURATION_BETWEEN_KW = 288,
    DAY_KW = 289,
    YEAR_KW = 290,
    MONTH_KW = 291,
    SECOND_KW = 292,
    LOCAL_KW = 293,
    ZONED_KW = 294,
    PRECISION_KW = 295,
    SMALL_KW = 296,
    BIG_KW = 297,
    SIGNED_KW = 298,
    UNSIGNED_KW = 299,
    NOTHING_KW = 300,
    INTEGER_KW = 301,
    DOUBLE_KW = 302,

    // Nodes
    SOURCE_FILE = 320,
    STATEMENT = 321,
    MATCH_CLAUSE = 322,
    OPTIONAL_MATCH_CLAUSE = 323,
    WHERE_CLAUSE = 324,
    WITH_CLAUSE = 325,
    RETURN_CLAUSE = 326,
    CREATE_CLAUSE = 327,
    MERGE_CLAUSE = 328,
    SET_CLAUSE = 329,
    REMOVE_CLAUSE = 330,
    DELETE_CLAUSE = 331,
    UNWIND_CLAUSE = 332,
    CALL_CLAUSE = 333,
    UNION_TAIL = 334,
    MERGE_ACTION = 335,
    RETURN_BODY = 336,
    RETURN_ITEMS = 337,
    RETURN_ITEM = 338,
    ORDER_BY = 339,
    ORDER_ITEM = 340,
    SKIP_SUBCLAUSE = 341,
    LIMIT_SUBCLAUSE = 342,
    PATTERN = 343,
    PATTERN_PART = 344,
    NAMED_PATTERN_PART = 345,
    NODE_PATTERN = 346,
    REL_PATTERN = 347,
    REL_DETAIL = 348,
    REL_LENGTH = 349,
    LABEL_EXPR = 350,
    REL_TYPE_EXPR = 351,
    PROPERTY_MAP = 352,
    SET_ITEM = 353,
    REMOVE_ITEM = 354,
    YIELD_SUBCLAUSE = 355,
    YIELD_ITEM = 356,
    PROCEDURE_NAME = 357,
    BINARY_EXPR = 358,
    UNARY_EXPR = 359,
    POSTFIX_EXPR = 360,
    LITERAL_EXPR = 361,
    VAR_EXPR = 362,
    PROP_ACCESS_EXPR = 363,
    SUBSCRIPT_EXPR = 364,
    LIST_LITERAL = 365,
    MAP_LITERAL = 366,
    MAP_PROJECTION = 367,
    MAP_PROJECTION_ITEM = 368,
    CASE_EXPR = 369,
    CASE_WHEN_ARM = 370,
    CASE_ELSE_ARM = 371,
    FUNCTION_CALL = 372,
    CALL_ARGS = 373,
    PAREN_EXPR = 374,
    LIST_COMPREHENSION = 375,
    PATTERN_COMPREHENSION = 376,
    PATTERN_PREDICATE = 377,
    PARAM_EXPR = 378,
    IS_NULL_EXPR = 379,
    IN_EXPR = 380,
    REGEX_MATCH_EXPR = 381,
    STRING_OP_EXPR = 382,
    NAME = 383,
    ARG_LIST = 384,
    INDEX_EXPR = 385,
    SLICE_EXPR = 386,
    LIST_PREDICATE_EXPR = 387,
    SHORTEST_PATH_PATTERN = 388,
    INSERT_CLAUSE = 389,
    FILTER_CLAUSE = 390,
    OPTIONAL_CALL_CLAUSE = 391,
    RETURN_EXCLUDE = 392,
    PATH_SELECTOR = 393,
    IS_TYPED_EXPR = 394,
    TYPE_CAST_EXPR = 395,
    TYPE_NAME = 396,
    PATH_MODE = 397,
    TYPED_TEMPORAL_LITERAL = 398,
    CATALOG_CREATE_GRAPH_STMT = 399,
    CATALOG_CREATE_SCHEMA_STMT = 400,
    GRAPH_NAME = 401,
    PATH_IDENT = 402,
    GRAPH_TYPE_REF = 403,
    INLINE_GRAPH_TYPE = 404,
    GRAPH_TYPE_ELEMENT = 405,
    PROPERTY_TYPE_MAP = 406,
    PROPERTY_TYPE_DECL = 407,
    GRAPH_SOURCE = 408,
    SESSION_SET_STMT = 409,
    SESSION_SET_GRAPH_VARIANT = 410,
    SESSION_SET_TIME_ZONE_VARIANT = 411,
    SESSION_SET_VALUE_VARIANT = 412,
    EXISTS_SUBQUERY_EXPR = 413,
    GROUP_BY = 414,
    LABEL_NEGATION_EXPR = 415,
    LABEL_CONJUNCTION_EXPR = 416,
    LABEL_DISJUNCTION_EXPR = 417,
    LABEL_WILDCARD_EXPR = 418,
    LABEL_PAREN_EXPR = 419,
    NULL_ORDERING = 420,
    TRUTH_VALUE_PREDICATE = 421,
    CATALOG_DROP_STMT = 422,
    CATALOG_CREATE_GRAPH_TYPE_STMT = 423,
    CATALOG_REF = 424,
    NEXT_TAIL = 425,
    PROCEDURE_BLOCK = 426,
    AT_SCHEMA_CLAUSE = 427,
    BINDING_DEF = 428,
    USE_CLAUSE = 429,
    LET_CLAUSE = 430,
    LET_ITEM = 431,
    FOR_CLAUSE = 432,
    FINISH_CLAUSE = 433,
    PAGE_CLAUSE = 434,
    SELECT_CLAUSE = 435,
    SELECT_SOURCE = 436,
    HAVING_CLAUSE = 437,
    SCOPE_CLAUSE = 438,
    INLINE_CALL_CLAUSE = 439,
    OPTIONAL_BLOCK = 440,
    KEEP_CLAUSE = 441,
    PAREN_PATH = 442,
    PATH_ALTERNATION = 443,
    PATH_TERM = 444,
    SIMPLIFIED_PATH = 445,
    SIMPLIFIED_ALTERNATION = 446,
    SIMPLIFIED_CONCAT = 447,
    SIMPLIFIED_CONJUNCTION = 448,
    SIMPLIFIED_QUANTIFIED = 449,
    SIMPLIFIED_DIRECTED = 450,
    SIMPLIFIED_NEGATION = 451,
    SIMPLIFIED_PAREN = 452,
    LET_EXPR = 453,
    CAST_EXPR = 454,
    VALUE_QUERY_EXPR = 455,
    PATH_CONSTRUCTOR = 456,
    GRAPH_EXPR = 457,
    TABLE_EXPR = 458,
    LABEL_PREDICATE = 459,
    DIRECTED_PREDICATE = 460,
    ENDPOINT_PREDICATE = 461,
    NORMALIZED_PREDICATE = 462,
    WHEN_OPERAND = 463,
    DURATION_QUALIFIER = 465,
    LIST_TYPE = 466,
    UNION_TYPE = 467,
    RECORD_TYPE = 468,
    NODE_TYPE = 469,
    EDGE_TYPE = 470,
    GRAPH_TYPE = 471,
    TABLE_TYPE = 472,
    TYPE_FILLER = 473,
    ENDPOINT_PAIR = 474,
    SESSION_SET_SCHEMA_VARIANT = 475,
    SESSION_SET_TABLE_VARIANT = 476,
    SESSION_RESET_STMT = 477,
    SESSION_CLOSE_STMT = 478,
    START_TRANSACTION_STMT = 479,
    COMMIT_STMT = 480,
    ROLLBACK_STMT = 481,

    // Sentinels
    ERROR = 768,
    EOF = 769,
}

impl SyntaxKind {
    /// Whitespace and comments.
    #[must_use]
    pub const fn is_trivia(self) -> bool {
        (self as u16) <= Self::BLOCK_COMMENT as u16
    }

    /// Keyword tokens. A word used as a name is [`SyntaxKind::IDENT`], even
    /// if it is spelled like a keyword.
    #[must_use]
    pub const fn is_keyword(self) -> bool {
        let k = self as u16;
        k >= Self::MATCH_KW as u16 && k < Self::SOURCE_FILE as u16
    }

    /// Punctuation tokens.
    #[must_use]
    pub const fn is_punct(self) -> bool {
        let k = self as u16;
        k >= Self::L_PAREN as u16 && k < Self::MATCH_KW as u16
    }

    /// Literal tokens, parameters included.
    #[must_use]
    pub const fn is_literal(self) -> bool {
        let k = self as u16;
        k >= Self::INT_LITERAL as u16 && k <= Self::BYTE_STRING_LITERAL as u16
    }

    /// Interior nodes.
    #[must_use]
    pub const fn is_node(self) -> bool {
        let k = self as u16;
        k >= Self::SOURCE_FILE as u16 && k < Self::ERROR as u16
    }

    /// Tokens of any class.
    #[must_use]
    pub const fn is_token(self) -> bool {
        (self as u16) < Self::SOURCE_FILE as u16
    }
}

/// How a keyword interacts with names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeywordClass {
    /// Reserved in both Cypher and GQL: always lexed as a keyword.
    Reserved,
    /// Reserved in GQL only. Usable as a name, so Cypher queries that use
    /// `count`, `value` or `filter` as identifiers keep working.
    Gql,
    /// Reserved in neither language.
    Soft,
}

use KeywordClass::{Gql, Reserved, Soft};

/// Every keyword: spelling, kind, class.
pub const KEYWORDS: &[(&str, SyntaxKind, KeywordClass)] = &[
    ("MATCH", SyntaxKind::MATCH_KW, Reserved),
    ("OPTIONAL", SyntaxKind::OPTIONAL_KW, Reserved),
    ("WHERE", SyntaxKind::WHERE_KW, Reserved),
    ("WITH", SyntaxKind::WITH_KW, Reserved),
    ("RETURN", SyntaxKind::RETURN_KW, Reserved),
    ("CREATE", SyntaxKind::CREATE_KW, Reserved),
    ("MERGE", SyntaxKind::MERGE_KW, Soft),
    ("DELETE", SyntaxKind::DELETE_KW, Reserved),
    ("DETACH", SyntaxKind::DETACH_KW, Reserved),
    ("SET", SyntaxKind::SET_KW, Reserved),
    ("REMOVE", SyntaxKind::REMOVE_KW, Reserved),
    ("UNWIND", SyntaxKind::UNWIND_KW, Soft),
    ("CALL", SyntaxKind::CALL_KW, Reserved),
    ("YIELD", SyntaxKind::YIELD_KW, Reserved),
    ("ON", SyntaxKind::ON_KW, Gql),
    ("AS", SyntaxKind::AS_KW, Reserved),
    ("AND", SyntaxKind::AND_KW, Reserved),
    ("OR", SyntaxKind::OR_KW, Reserved),
    ("XOR", SyntaxKind::XOR_KW, Reserved),
    ("NOT", SyntaxKind::NOT_KW, Reserved),
    ("IN", SyntaxKind::IN_KW, Reserved),
    ("IS", SyntaxKind::IS_KW, Reserved),
    ("NULL", SyntaxKind::NULL_KW, Reserved),
    ("TRUE", SyntaxKind::TRUE_KW, Reserved),
    ("FALSE", SyntaxKind::FALSE_KW, Reserved),
    ("CASE", SyntaxKind::CASE_KW, Reserved),
    ("WHEN", SyntaxKind::WHEN_KW, Reserved),
    ("THEN", SyntaxKind::THEN_KW, Reserved),
    ("ELSE", SyntaxKind::ELSE_KW, Reserved),
    ("END", SyntaxKind::END_KW, Reserved),
    ("ORDER", SyntaxKind::ORDER_KW, Reserved),
    ("BY", SyntaxKind::BY_KW, Reserved),
    ("ASC", SyntaxKind::ASC_KW, Reserved),
    ("ASCENDING", SyntaxKind::ASCENDING_KW, Reserved),
    ("DESC", SyntaxKind::DESC_KW, Reserved),
    ("DESCENDING", SyntaxKind::DESCENDING_KW, Reserved),
    ("SKIP", SyntaxKind::SKIP_KW, Reserved),
    ("LIMIT", SyntaxKind::LIMIT_KW, Reserved),
    ("DISTINCT", SyntaxKind::DISTINCT_KW, Reserved),
    ("UNION", SyntaxKind::UNION_KW, Reserved),
    ("ALL", SyntaxKind::ALL_KW, Reserved),
    ("STARTS", SyntaxKind::STARTS_KW, Soft),
    ("ENDS", SyntaxKind::ENDS_KW, Soft),
    ("CONTAINS", SyntaxKind::CONTAINS_KW, Soft),
    ("DIV", SyntaxKind::DIV_KW, Soft),
    ("MOD", SyntaxKind::MOD_KW, Gql),
    ("COUNT", SyntaxKind::COUNT_KW, Gql),
    ("EXISTS", SyntaxKind::EXISTS_KW, Gql),
    ("SHORTESTPATH", SyntaxKind::SHORTESTPATH_KW, Soft),
    ("ALLSHORTESTPATHS", SyntaxKind::ALLSHORTESTPATHS_KW, Soft),
    ("ANY", SyntaxKind::ANY_KW, Gql),
    ("NONE", SyntaxKind::NONE_KW, Soft),
    ("SINGLE", SyntaxKind::SINGLE_KW, Soft),
    ("INSERT", SyntaxKind::INSERT_KW, Gql),
    ("FILTER", SyntaxKind::FILTER_KW, Gql),
    ("EXCLUDE", SyntaxKind::EXCLUDE_KW, Soft),
    ("SHORTEST", SyntaxKind::SHORTEST_KW, Soft),
    ("TYPED", SyntaxKind::TYPED_KW, Gql),
    ("REPEATABLE", SyntaxKind::REPEATABLE_KW, Soft),
    ("ELEMENTS", SyntaxKind::ELEMENTS_KW, Soft),
    ("DIFFERENT", SyntaxKind::DIFFERENT_KW, Soft),
    ("EDGES", SyntaxKind::EDGES_KW, Soft),
    ("GRAPH", SyntaxKind::GRAPH_KW, Soft),
    ("SCHEMA", SyntaxKind::SCHEMA_KW, Gql),
    ("COPY", SyntaxKind::COPY_KW, Gql),
    ("OF", SyntaxKind::OF_KW, Gql),
    ("NEXT", SyntaxKind::NEXT_KW, Gql),
    ("SESSION", SyntaxKind::SESSION_KW, Gql),
    ("ZONE", SyntaxKind::ZONE_KW, Soft),
    ("GROUP", SyntaxKind::GROUP_KW, Gql),
    ("OFFSET", SyntaxKind::OFFSET_KW, Gql),
    ("NULLS", SyntaxKind::NULLS_KW, Gql),
    ("FIRST", SyntaxKind::FIRST_KW, Soft),
    ("LAST", SyntaxKind::LAST_KW, Soft),
    ("UNKNOWN", SyntaxKind::UNKNOWN_KW, Gql),
    ("BINDING", SyntaxKind::BINDING_KW, Soft),
    ("BINDINGS", SyntaxKind::BINDINGS_KW, Soft),
    ("TABLE", SyntaxKind::TABLE_KW, Soft),
    ("PROPERTY", SyntaxKind::PROPERTY_KW, Soft),
    ("ORDINALITY", SyntaxKind::ORDINALITY_KW, Soft),
    ("TYPE", SyntaxKind::TYPE_KW, Soft),
    ("TRANSACTION", SyntaxKind::TRANSACTION_KW, Soft),
    ("READ", SyntaxKind::READ_KW, Soft),
    ("WRITE", SyntaxKind::WRITE_KW, Soft),
    ("ONLY", SyntaxKind::ONLY_KW, Soft),
    ("KEEP", SyntaxKind::KEEP_KW, Soft),
    ("WALK", SyntaxKind::WALK_KW, Soft),
    ("TRAIL", SyntaxKind::TRAIL_KW, Soft),
    ("SIMPLE", SyntaxKind::SIMPLE_KW, Soft),
    ("ACYCLIC", SyntaxKind::ACYCLIC_KW, Soft),
    ("GROUPS", SyntaxKind::GROUPS_KW, Soft),
    ("EDGE", SyntaxKind::EDGE_KW, Soft),
    ("RELATIONSHIP", SyntaxKind::RELATIONSHIP_KW, Soft),
    ("RELATIONSHIPS", SyntaxKind::RELATIONSHIPS_KW, Soft),
    ("ELEMENT", SyntaxKind::ELEMENT_KW, Soft),
    ("NODE", SyntaxKind::NODE_KW, Soft),
    ("VERTEX", SyntaxKind::VERTEX_KW, Soft),
    ("DIRECTED", SyntaxKind::DIRECTED_KW, Soft),
    ("UNDIRECTED", SyntaxKind::UNDIRECTED_KW, Soft),
    ("CONNECTING", SyntaxKind::CONNECTING_KW, Soft),
    ("TO", SyntaxKind::TO_KW, Soft),
    ("LABEL", SyntaxKind::LABEL_KW, Soft),
    ("LABELS", SyntaxKind::LABELS_KW, Soft),
    ("LABELED", SyntaxKind::LABELED_KW, Soft),
    ("SOURCE", SyntaxKind::SOURCE_KW, Soft),
    ("DESTINATION", SyntaxKind::DESTINATION_KW, Soft),
    ("NORMALIZED", SyntaxKind::NORMALIZED_KW, Soft),
    ("NFC", SyntaxKind::NFC_KW, Soft),
    ("NFD", SyntaxKind::NFD_KW, Soft),
    ("NFKC", SyntaxKind::NFKC_KW, Soft),
    ("NFKD", SyntaxKind::NFKD_KW, Soft),
    ("WITHOUT", SyntaxKind::WITHOUT_KW, Soft),
    ("SELECT", SyntaxKind::SELECT_KW, Gql),
    ("FROM", SyntaxKind::FROM_KW, Gql),
    ("HAVING", SyntaxKind::HAVING_KW, Gql),
    ("LET", SyntaxKind::LET_KW, Gql),
    ("FOR", SyntaxKind::FOR_KW, Gql),
    ("USE", SyntaxKind::USE_KW, Gql),
    ("FINISH", SyntaxKind::FINISH_KW, Gql),
    ("DROP", SyntaxKind::DROP_KW, Gql),
    ("EXCEPT", SyntaxKind::EXCEPT_KW, Gql),
    ("INTERSECT", SyntaxKind::INTERSECT_KW, Gql),
    ("OTHERWISE", SyntaxKind::OTHERWISE_KW, Gql),
    ("NODETACH", SyntaxKind::NODETACH_KW, Gql),
    ("VALUE", SyntaxKind::VALUE_KW, Gql),
    ("AT", SyntaxKind::AT_KW, Gql),
    ("HOME_SCHEMA", SyntaxKind::HOME_SCHEMA_KW, Gql),
    ("CURRENT_SCHEMA", SyntaxKind::CURRENT_SCHEMA_KW, Gql),
    ("HOME_GRAPH", SyntaxKind::HOME_GRAPH_KW, Gql),
    (
        "HOME_PROPERTY_GRAPH",
        SyntaxKind::HOME_PROPERTY_GRAPH_KW,
        Gql,
    ),
    ("CURRENT_GRAPH", SyntaxKind::CURRENT_GRAPH_KW, Gql),
    (
        "CURRENT_PROPERTY_GRAPH",
        SyntaxKind::CURRENT_PROPERTY_GRAPH_KW,
        Gql,
    ),
    ("VARIABLE", SyntaxKind::VARIABLE_KW, Gql),
    ("IF", SyntaxKind::IF_KW, Gql),
    ("REPLACE", SyntaxKind::REPLACE_KW, Gql),
    ("LIKE", SyntaxKind::LIKE_KW, Gql),
    ("START", SyntaxKind::START_KW, Gql),
    ("COMMIT", SyntaxKind::COMMIT_KW, Gql),
    ("ROLLBACK", SyntaxKind::ROLLBACK_KW, Gql),
    ("RESET", SyntaxKind::RESET_KW, Gql),
    ("CLOSE", SyntaxKind::CLOSE_KW, Gql),
    ("PARAMETER", SyntaxKind::PARAMETER_KW, Gql),
    ("PARAMETERS", SyntaxKind::PARAMETERS_KW, Gql),
    ("CHARACTERISTICS", SyntaxKind::CHARACTERISTICS_KW, Gql),
    ("TIME", SyntaxKind::TIME_KW, Gql),
    ("PATH", SyntaxKind::PATH_KW, Gql),
    ("PATHS", SyntaxKind::PATHS_KW, Gql),
    ("IMPLIES", SyntaxKind::IMPLIES_KW, Gql),
    ("LIST", SyntaxKind::LIST_KW, Gql),
    ("ARRAY", SyntaxKind::ARRAY_KW, Gql),
    ("RECORD", SyntaxKind::RECORD_KW, Gql),
    ("CAST", SyntaxKind::CAST_KW, Gql),
    ("LEADING", SyntaxKind::LEADING_KW, Gql),
    ("TRAILING", SyntaxKind::TRAILING_KW, Gql),
    ("BOTH", SyntaxKind::BOTH_KW, Gql),
    ("TRIM", SyntaxKind::TRIM_KW, Gql),
    ("DATE", SyntaxKind::DATE_KW, Gql),
    ("DATETIME", SyntaxKind::DATETIME_KW, Gql),
    ("TIMESTAMP", SyntaxKind::TIMESTAMP_KW, Gql),
    ("DURATION", SyntaxKind::DURATION_KW, Gql),
    ("DURATION_BETWEEN", SyntaxKind::DURATION_BETWEEN_KW, Gql),
    ("DAY", SyntaxKind::DAY_KW, Gql),
    ("YEAR", SyntaxKind::YEAR_KW, Gql),
    ("MONTH", SyntaxKind::MONTH_KW, Gql),
    ("SECOND", SyntaxKind::SECOND_KW, Gql),
    ("LOCAL", SyntaxKind::LOCAL_KW, Gql),
    ("ZONED", SyntaxKind::ZONED_KW, Gql),
    ("PRECISION", SyntaxKind::PRECISION_KW, Gql),
    ("SMALL", SyntaxKind::SMALL_KW, Gql),
    ("BIG", SyntaxKind::BIG_KW, Gql),
    ("SIGNED", SyntaxKind::SIGNED_KW, Gql),
    ("UNSIGNED", SyntaxKind::UNSIGNED_KW, Gql),
    ("NOTHING", SyntaxKind::NOTHING_KW, Gql),
    ("INTEGER", SyntaxKind::INTEGER_KW, Gql),
    ("DOUBLE", SyntaxKind::DOUBLE_KW, Gql),
];

const SLOTS: usize = 1024;
const LONGEST_KEYWORD: usize = 22;
const EMPTY: u16 = u16::MAX;

/// Open-addressed hash table from uppercased spelling to `KEYWORDS` index.
static KEYWORD_TABLE: [u16; SLOTS] = {
    let mut table = [EMPTY; SLOTS];
    let mut i = 0;
    while i < KEYWORDS.len() {
        let word = KEYWORDS[i].0.as_bytes();
        assert!(word.len() <= LONGEST_KEYWORD);
        let mut slot = keyword_hash(word);
        while table[slot] != EMPTY {
            slot = (slot + 1) % SLOTS;
        }
        #[allow(clippy::cast_possible_truncation)]
        {
            table[slot] = i as u16;
        }
        i += 1;
    }
    table
};

/// FNV-1a over ASCII-uppercased bytes.
const fn keyword_hash(word: &[u8]) -> usize {
    let mut hash: u32 = 0x811c_9dc5;
    let mut i = 0;
    while i < word.len() {
        hash = (hash ^ word[i].to_ascii_uppercase() as u32).wrapping_mul(0x0100_0193);
        i += 1;
    }
    ((hash ^ (hash >> 15)) as usize) % SLOTS
}

/// Words that GQL reserves without this grammar giving them a meaning: names
/// of functions and types, and those kept for later editions. Sorted.
const RESERVED_NAMES: &str = "\
ABS ABSTRACT ACOS AGGREGATE AGGREGATES ALL_DIFFERENT ALTER ASIN ATAN AVG \
BIGINT BINARY BOOL BOOLEAN BTRIM BYTES BYTE_LENGTH CARDINALITY CATALOG \
CEIL CEILING CHAR CHARACTER_LENGTH CHAR_LENGTH CLEAR CLONE COALESCE \
COLLECT_LIST CONSTRAINT COS COSH COT CURRENT_DATE CURRENT_ROLE \
CURRENT_TIME CURRENT_TIMESTAMP CURRENT_USER DATA DEC DECIMAL DEGREES \
DIRECTORY DRYRUN ELEMENT_ID EXACT EXISTING EXP FLOAT FLOAT128 FLOAT16 \
FLOAT256 FLOAT32 FLOAT64 FLOOR FUNCTION GQLSTATUS GRANT HOUR INFINITY \
INSTANT INT INT128 INT16 INT256 INT32 INT64 INT8 INTEGER128 INTEGER16 \
INTEGER256 INTEGER32 INTEGER64 INTEGER8 INTERVAL LEFT LN LOCAL_DATETIME \
LOCAL_TIME LOCAL_TIMESTAMP LOG LOG10 LOWER LTRIM MAX MIN MINUTE NORMALIZE \
NULLIF NUMBER NUMERIC OCTET_LENGTH OPEN PARTITION PATH_LENGTH \
PERCENTILE_CONT PERCENTILE_DISC POWER PROCEDURE PRODUCT PROJECT \
PROPERTY_EXISTS QUERY RADIANS REAL RECORDS REFERENCE RENAME REVOKE RIGHT \
RTRIM SAME SESSION_USER SIN SINH SIZE SMALLINT SQRT STDDEV_POP STDDEV_SAMP \
STRING SUBSTRING SUM SYSTEM_USER TAN TANH TEMPORAL UBIGINT UINT UINT128 \
UINT16 UINT256 UINT32 UINT64 UINT8 UNIQUE UNIT UPPER USMALLINT VALUES \
VARBINARY VARCHAR ZONED_DATETIME ZONED_TIME";

/// Whether GQL reserves a word, so that a name must be quoted (GQL §21.3).
#[must_use]
pub fn is_gql_reserved(word: &str) -> bool {
    match keyword(word) {
        Some((_, class)) => class != Soft,
        None => RESERVED_NAMES
            .split(' ')
            .any(|name| name.eq_ignore_ascii_case(word)),
    }
}

/// Look a word up case-insensitively.
#[must_use]
pub fn keyword(word: &str) -> Option<(SyntaxKind, KeywordClass)> {
    if word.len() > LONGEST_KEYWORD {
        return None;
    }
    let mut slot = keyword_hash(word.as_bytes());
    while KEYWORD_TABLE[slot] != EMPTY {
        let (text, kind, class) = KEYWORDS[KEYWORD_TABLE[slot] as usize];
        if text.eq_ignore_ascii_case(word) {
            return Some((kind, class));
        }
        slot = (slot + 1) % SLOTS;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{KEYWORDS, SyntaxKind, keyword};

    #[test]
    fn every_kind_round_trips() {
        for &kind in SyntaxKind::ALL {
            assert_eq!(SyntaxKind::from_u16(kind as u16), Some(kind));
        }
        assert_eq!(SyntaxKind::from_u16(u16::MAX), None);
    }

    #[test]
    fn partitions_are_disjoint() {
        for &kind in SyntaxKind::ALL {
            let classes = [
                kind.is_trivia(),
                kind.is_keyword(),
                kind.is_punct(),
                kind.is_literal(),
                kind.is_node(),
            ];
            assert!(classes.iter().filter(|c| **c).count() <= 1, "{kind:?}");
            assert_eq!(
                kind.is_token(),
                !kind.is_node() && (kind as u16) < SyntaxKind::ERROR as u16
            );
        }
    }

    #[test]
    fn keywords_match_case_insensitively() {
        for &(text, kind, class) in KEYWORDS {
            assert_eq!(keyword(text), Some((kind, class)));
            assert_eq!(keyword(&text.to_lowercase()), Some((kind, class)));
        }
        assert_eq!(keyword("matching"), None);
    }
}
