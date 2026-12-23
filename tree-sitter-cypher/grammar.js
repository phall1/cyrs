/**
 * tree-sitter grammar for openCypher 9 and GQL (ISO/IEC 39075:2024).
 *
 * The parser in `crates/cyrs-syntax` is authoritative; `cargo xtask
 * tree-sitter-parity` checks that everything it is known to accept parses
 * here. This grammar is for editors, so it is looser on purpose: clause
 * order, the words of a type and the pieces of a catalog path are free.
 */

/// <reference types="tree-sitter-cli/dsl" />
// @ts-check

const PREC = {
  or: 1,
  xor: 2,
  and: 3,
  not: 4,
  compare: 5,
  predicate: 6,
  concat: 7,
  add: 8,
  multiply: 9,
  power: 10,
  sign: 11,
  braces: 12, // `n {.name}`, but `USE g { … }`
  object: 13,
  postfix: 14,
};

/** Case-insensitive keyword, shown as `"WORD"` in the tree. */
const kw = (word) => alias(new RegExp(word, "i"), word);

/** Several keywords in a row. */
const kws = (words) => seq(...words.split(" ").map(kw));

/** One of several keywords. */
const oneOf = (words) => choice(...words.split(" ").map(kw));

const sep1 = (rule, separator) => seq(rule, repeat(seq(separator, rule)));
const commaSep1 = (rule) => sep1(rule, ",");
const trailingComma = (rule) => seq(commaSep1(rule), optional(","));
const commaSep = (rule) => optional(commaSep1(rule));

/** The rules in order, each of them optional, but at least one. */
const someOf = (...rules) =>
  choice(
    ...rules.map((rule, i) => seq(rule, ...rules.slice(i + 1).map(optional))),
  );

const graphOrType = seq(
  optional(kw("PROPERTY")),
  kw("GRAPH"),
  optional(prec(1, kw("TYPE"))), // Rather than a graph called `type`.
);

/** Keywords in the place of a name. */
const names = ($, words, name = $.identifier) =>
  choice(...words.split(" ").map((word) => alias(new RegExp(word, "i"), name)));

/** What a statement can begin with, for `n {order: 1}`. */
const CLAUSES =
  "AT BINDING CALL CREATE DELETE DETACH DROP FILTER FINISH FOR GRAPH INSERT LET LIMIT " +
  "MATCH MERGE NODETACH OFFSET OPTIONAL ORDER PROPERTY REMOVE RETURN SELECT SET SKIP " +
  "TABLE UNWIND USE VALUE WHERE WITH";

// tree-sitter's `\p{L}` has only the end points of the large CJK blocks.
const LETTER =
  "\\p{L}\\u3400-\\u4dbf\\u4e00-\\u9fff\\uac00-\\ud7a3\\u{20000}-\\u{323af}";

const PARAMETER_NAME = new RegExp(
  `[${LETTER}\\p{N}_]+|"([^"]|"")*"|\`([^\`]|\`\`)*\``,
  "u",
);

module.exports = grammar({
  name: "cypher",

  word: ($) => $.identifier,

  extras: ($) => [/[\s\x1c-\x1f\u0085\u180e]+/, $.comment],

  conflicts: ($) => [
    // `any(x)` or `any(x IN xs WHERE p)`
    [$._name, $.list_predicate],
    // `exists(n.p)` or `exists((n)-->())`
    [$._name, $.exists_expression],
    // `value {.a}` or `VALUE { RETURN 1 }`
    [$._name, $.subquery_expression],
    // `(a) - [1]` or `(a)-[r]->(b)`
    [$._primary, $.pattern_expression],
    // `FROM g MATCH (a), h MATCH (b)`: the comma is not in the pattern.
    [$.graph_pattern],
    // `FOR x IN xs WITH OFFSET i` or `FOR x IN xs WITH offset AS o`
    [$.for_clause],
  ],

  rules: {
    source_file: ($) =>
      seq(
        repeat(
          choice(
            seq(optional($.statement), ";"),
            seq(
              optional($.statement),
              choice($.session_statement, $.transaction_statement),
            ),
          ),
        ),
        optional($.statement),
      ),

    // --- Programs --------------------------------------------------------

    session_statement: ($) =>
      prec.right(
        seq(
          kw("SESSION"),
          choice(
            kw("CLOSE"),
            seq(
              kw("RESET"),
              optional(
                choice(
                  seq(optional(kw("ALL")), oneOf("PARAMETERS CHARACTERISTICS")),
                  seq(optional(kw("PROPERTY")), kw("GRAPH")),
                  kw("SCHEMA"),
                  kws("TIME ZONE"),
                  seq(optional(kw("PARAMETER")), $.parameter),
                ),
              ),
            ),
            seq(
              kw("SET"),
              choice(
                seq(kw("SCHEMA"), $._object),
                seq(kws("TIME ZONE"), $.string),
                seq(
                  choice($._binding_kind, kw("VALUE")),
                  choice(
                    $._object,
                    prec(
                      1,
                      seq(
                        optional(kws("IF NOT EXISTS")),
                        $.parameter,
                        $._initializer,
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),

    transaction_statement: ($) =>
      choice(
        seq(
          kws("START TRANSACTION"),
          commaSep(seq(kw("READ"), oneOf("ONLY WRITE"))),
        ),
        kw("COMMIT"),
        kw("ROLLBACK"),
      ),

    statement: ($) =>
      prec.right(
        seq(
          optional($.at_schema_clause),
          repeat($.binding_definition),
          $._query,
          repeat(choice($.set_operation, $.next_statement)),
        ),
      ),

    at_schema_clause: ($) => seq(kw("AT"), $._object),

    binding_definition: ($) =>
      seq(
        choice($._binding_kind, kw("VALUE")),
        field("name", $._name),
        $._initializer,
      ),

    // As an operand, `graph(x)` and `table[0]` are a call and an index.
    _binding_kind: ($) =>
      prec(
        -1,
        choice(
          seq(optional(kw("PROPERTY")), kw("GRAPH")),
          seq(optional(kw("BINDING")), kw("TABLE")),
        ),
      ),

    _initializer: ($) =>
      seq(
        optional($._typed),
        "=",
        choice($._expression, $.catalog_path, $.block),
      ),

    _query: ($) => prec.right(repeat1(choice($._clause, $.block))),

    set_operation: ($) =>
      seq(
        oneOf("UNION EXCEPT INTERSECT OTHERWISE"),
        optional(oneOf("ALL DISTINCT")),
        $._query,
      ),

    next_statement: ($) =>
      prec.right(seq(kw("NEXT"), optional($.yield_clause), optional($._query))),

    block: ($) => seq("{", $.statement, "}"),

    // --- Catalog ---------------------------------------------------------

    catalog_statement: ($) =>
      prec.right(
        choice(
          seq(
            kw("CREATE"),
            optional(kws("OR REPLACE")),
            choice(
              seq(kw("SCHEMA"), $._if_not_exists_name),
              seq(
                graphOrType,
                $._if_not_exists_name,
                optional(
                  choice(
                    $._typed,
                    seq(
                      optional($._annotation),
                      choice(
                        $.catalog_path,
                        seq($.identifier, repeat1(seq(".", $._key))),
                      ),
                    ),
                  ),
                ),
                optional($.graph_source),
              ),
            ),
          ),
          seq(
            kw("DROP"),
            choice(kw("SCHEMA"), graphOrType),
            optional(kws("IF EXISTS")),
            $._qualified_name,
          ),
        ),
      ),

    _if_not_exists_name: ($) =>
      seq(optional(kws("IF NOT EXISTS")), $._qualified_name),

    _qualified_name: ($) =>
      prec.right(
        choice($.catalog_path, seq($._identifier, repeat(seq(".", $._key)))),
      ),

    graph_source: ($) =>
      choice(
        seq(kw("LIKE"), $._object),
        seq(optional(kw("AS")), kws("COPY OF"), $._object),
        seq(kw("AS"), $.fields),
      ),

    // A graph, table or schema: a path, or an expression that yields one.
    _object: ($) =>
      prec(
        PREC.object,
        choice(
          $.catalog_path,
          $._primary,
          prec(1, seq(kw("VARIABLE"), $._primary)),
        ),
      ),

    // `/a/b`, `../g`, `HOME_SCHEMA g`, `$$schema/g`, `a.b`.
    catalog_path: ($) =>
      prec.right(
        PREC.object + 1,
        seq(
          choice(
            "/",
            ".",
            $._here,
            $._parent,
            oneOf("HOME_SCHEMA CURRENT_SCHEMA"),
            $.substituted_parameter,
          ),
          repeat(choice("/", $._parent, $._identifier)),
          repeat(seq(".", $._key)),
        ),
      ),

    _here: (_) => alias(/\.\s*\//, "./"),
    _parent: (_) => alias(/\.\.\s*\//, "../"),

    // --- Clauses ---------------------------------------------------------

    _clause: ($) =>
      choice(
        $.catalog_statement,
        $.use_clause,
        $.match_clause,
        $.optional_clause,
        $.call_clause,
        $.let_clause,
        $.for_clause,
        $.unwind_clause,
        $.filter_clause,
        $.with_clause,
        $.return_clause,
        $.select_clause,
        $.finish_clause,
        $.create_clause,
        $.merge_clause,
        $.set_clause,
        $.remove_clause,
        $.delete_clause,
        $.where_clause,
        $._result_clause,
      ),

    use_clause: ($) => seq(kw("USE"), $._object),

    match_clause: ($) =>
      prec.right(seq(kw("MATCH"), $.graph_pattern, optional($.yield_clause))),

    optional_clause: ($) =>
      seq(
        kw("OPTIONAL"),
        choice(
          $.match_clause,
          $.call_clause,
          seq("{", $._matches, "}"),
          seq("(", $._matches, ")"),
        ),
      ),

    _matches: ($) => repeat1(choice($.match_clause, $.optional_clause)),

    call_clause: ($) =>
      prec.right(
        seq(
          kw("CALL"),
          choice(
            seq($.procedure_name, optional($.arguments)),
            seq(optional($.variable_scope), $.block),
          ),
          optional($.yield_clause),
        ),
      ),

    procedure_name: ($) => $._qualified_name,

    variable_scope: ($) => seq("(", commaSep($._name), ")"),

    yield_clause: ($) =>
      prec.right(seq(kw("YIELD"), choice("*", commaSep1($.yield_item)))),

    yield_item: ($) => seq(field("name", $._identifier), optional($._alias)),

    _alias: ($) => seq(kw("AS"), field("alias", $._identifier)),

    let_clause: ($) => prec.right(1, seq(kw("LET"), commaSep1($.let_item))),

    let_item: ($) =>
      prec(
        PREC.predicate + 1, // The `IN` of a `LET … IN … END` ends the item.
        seq(
          choice(
            field("name", $._name),
            seq(kw("VALUE"), field("name", $._name), optional($._typed)),
          ),
          "=",
          field("value", $._expression),
        ),
      ),

    for_clause: ($) =>
      seq(
        kw("FOR"),
        field("name", $._name),
        kw("IN"),
        $._expression,
        optional(
          // `WITH OFFSET i` or `WITH ORDINALITY i`
          seq(kw("WITH"), $.identifier, field("alias", $._name)),
        ),
      ),

    unwind_clause: ($) => seq(kw("UNWIND"), $._expression, $._alias),

    filter_clause: ($) =>
      seq(kw("FILTER"), optional(kw("WHERE")), $._expression),

    where_clause: ($) => seq(kw("WHERE"), $._expression),

    finish_clause: (_) => kw("FINISH"),

    with_clause: ($) => prec.right(seq(kw("WITH"), $._projection)),
    return_clause: ($) => prec.right(seq(kw("RETURN"), $._projection)),
    select_clause: ($) => prec.right(seq(kw("SELECT"), $._projection)),

    _projection: ($) =>
      prec.right(
        seq(
          optional(oneOf("DISTINCT ALL")),
          commaSep1($.projection_item),
          repeat(
            choice(
              $.exclude_clause,
              $.from_clause,
              $.where_clause,
              $.group_by_clause,
              $.having_clause,
              $._result_clause,
            ),
          ),
        ),
      ),

    projection_item: ($) =>
      seq(choice("*", $._expression), optional($._alias), optional($._order)),

    exclude_clause: ($) => seq(kw("EXCLUDE"), commaSep1($._name)),

    from_clause: ($) =>
      seq(
        kw("FROM"),
        commaSep1(
          choice(
            $.block,
            seq($._object, choice($.block, $.match_clause, $.optional_clause)),
          ),
        ),
      ),

    group_by_clause: ($) => seq(kws("GROUP BY"), $._expressions),

    having_clause: ($) => seq(kw("HAVING"), $._expression),

    _result_clause: ($) =>
      choice($.order_by_clause, $.offset_clause, $.limit_clause),

    order_by_clause: ($) => seq(kws("ORDER BY"), commaSep1($.order_item)),

    // Only a `projection_item` may have an alias and only this a direction.
    // Both take both, because parser states that expect `AS` but not `ASC`,
    // which it is a prefix of, would double the states of an expression.
    order_item: ($) =>
      seq($._expression, optional($._alias), optional($._order)),

    _order: (_) =>
      someOf(
        oneOf("ASC ASCENDING DESC DESCENDING"),
        seq(kw("NULLS"), oneOf("FIRST LAST")),
      ),

    offset_clause: ($) => seq(oneOf("OFFSET SKIP"), $._expression),

    limit_clause: ($) => seq(kw("LIMIT"), $._expression),

    create_clause: ($) => seq(oneOf("CREATE INSERT"), commaSep1($.pattern)),

    merge_clause: ($) =>
      prec.right(seq(kw("MERGE"), $.pattern, repeat($.merge_action))),

    merge_action: ($) => seq(kw("ON"), oneOf("CREATE MATCH"), $.set_clause),

    set_clause: ($) => seq(kw("SET"), commaSep1($.set_item)),

    // `n.p = 1`, `n += {}`, `n IS A`; `n:A` is a primary.
    set_item: ($) =>
      seq(
        $._primary,
        optional(
          choice(
            seq(choice("=", alias(/\+\s*=/, "+=")), $._expression),
            $._is_label,
          ),
        ),
      ),

    remove_clause: ($) =>
      seq(kw("REMOVE"), commaSep1(seq($._primary, optional($._is_label)))),

    delete_clause: ($) =>
      seq(optional(oneOf("DETACH NODETACH")), kw("DELETE"), $._expressions),

    // --- Patterns --------------------------------------------------------

    graph_pattern: ($) =>
      seq(
        optional($.match_mode),
        commaSep1($.pattern),
        optional(seq(kw("KEEP"), $.path_prefix)),
        optional(prec(1, $.where_clause)),
      ),

    match_mode: (_) =>
      seq(
        oneOf("REPEATABLE DIFFERENT"),
        oneOf("ELEMENT ELEMENTS EDGE EDGES RELATIONSHIP RELATIONSHIPS"),
        optional(kw("BINDINGS")),
      ),

    pattern: ($) =>
      seq(
        optional(seq(field("name", $._pattern_name), "=")),
        optional($.path_prefix),
        $._path,
      ),

    _pattern_name: ($) =>
      choice(
        $._name,
        names(
          $,
          "ACYCLIC ALLSHORTESTPATHS DIFFERENT REPEATABLE SHORTEST SHORTESTPATH SIMPLE TRAIL WALK",
        ),
      ),

    path_prefix: ($) =>
      prec.right(
        1,
        seq(
          choice(
            $._path_mode,
            kws("ALL SHORTEST"),
            kw("ALL"),
            seq(kw("ANY"), optional(choice(kw("SHORTEST"), $._count))),
            seq(kw("SHORTEST"), optional($._count)),
          ),
          optional($._path_mode),
          optional(oneOf("PATH PATHS")),
          optional(oneOf("GROUP GROUPS")),
        ),
      ),

    _path_mode: (_) => oneOf("WALK TRAIL SIMPLE ACYCLIC"),
    _count: ($) => choice($.integer, $.parameter),

    _path: ($) =>
      choice(
        $.shortest_path,
        sep1(
          repeat1(
            seq(
              choice(
                $.node_pattern,
                $.edge_pattern,
                $.simplified_path,
                $.parenthesized_path,
              ),
              optional($.quantifier),
            ),
          ),
          choice("|", "|+|"),
        ),
      ),

    shortest_path: ($) =>
      seq(oneOf("SHORTESTPATH ALLSHORTESTPATHS"), "(", $._path, ")"),

    parenthesized_path: ($) =>
      seq("(", $.pattern, optional($.where_clause), ")"),

    // `*`, `{2}`, `{1,3}`. One token, or `{` could also open a block.
    quantifier: (_) =>
      choice("*", "+", "?", /\{\s*(\w+\s*(,\s*\w*\s*)?|,\s*\w*\s*)\}/),

    node_pattern: ($) => seq("(", optional($._element), ")"),

    _element: ($) =>
      someOf(
        field("name", $._pattern_name),
        $._label_spec,
        $.hop_range,
        choice($.map, $.parameter),
        $.where_clause,
      ),

    hop_range: ($) =>
      prec.right(
        seq("*", optional($.integer), optional(seq("..", optional($.integer)))),
      ),

    edge_pattern: ($) => choice("-", $._edge),

    // Every edge but `-`, which is a minus in an expression.
    _edge: ($) =>
      choice(
        ...["--", "-->", "<--", "<-->"].map((edge) => token(prec(1, edge))),
        ...["->", "<-", "<->", "~", "~>", "<~"],
        seq(
          choice("-", "<-", "~", "<~"),
          $._edge_detail,
          choice("-", "->", "~", "~>", seq("-", ">")),
        ),
      ),

    // In a `MATCH` these are two edges.
    _spaced_edge: (_) => seq(choice("-", "<-"), choice("-", "->")),

    _edge_detail: ($) => seq("[", optional($._element), "]"),

    simplified_path: ($) =>
      seq(
        choice("-", "<-", "~", "<~"),
        "/",
        $._simplified,
        "/",
        choice("-", "->", "~", "~>"),
      ),

    _simplified: ($) =>
      repeat1(
        choice(
          $._label_name,
          $.quantifier,
          ...["|", "|+|", "&", "!", "<", "<~", "~", "-", ">", "~>", "->"],
          seq("(", $._simplified, ")"),
        ),
      ),

    // --- Labels ----------------------------------------------------------

    _label_spec: ($) => choice(seq(":", $._label), $._is_label),

    _is_label: ($) => seq(kw("IS"), $._label),

    _label: ($) =>
      choice(
        $._label_name,
        "%",
        seq("(", $._label, ")"),
        prec(3, seq("!", $._label)),
        prec.left(2, seq($._label, "&", $._label)),
        prec.left(1, seq($._label, choice("|", ":"), optional(":"), $._label)),
      ),

    _label_name: ($) =>
      choice(
        alias($.identifier, $.label_name),
        alias($.quoted_identifier, $.label_name),
        alias($._double_quoted, $.label_name),
      ),

    // --- Expressions -----------------------------------------------------

    _expression: ($) =>
      choice(
        $.binary_expression,
        $.unary_expression,
        $.is_expression,
        $.type_cast,
        $._primary,
      ),

    binary_expression: ($) =>
      choice(
        ...[
          [PREC.or, kw("OR")],
          [PREC.xor, kw("XOR")],
          [PREC.and, kw("AND")],
          [PREC.compare, $._comparison],
          [
            PREC.predicate,
            choice(
              ...["=~", kw("IN"), kw("CONTAINS")],
              ...[kws("STARTS WITH"), kws("ENDS WITH")],
            ),
          ],
          [PREC.concat, "||"],
          [PREC.add, choice("+", "-")],
          [PREC.multiply, choice("*", "/", "%", kw("DIV"))],
          [PREC.power, "^"],
        ].map(([level, operator]) =>
          prec.left(level, seq($._expression, operator, $._expression)),
        ),
      ),

    _comparison: (_) => choice("=", "<>", "!=", "<", "<=", ">", ">="),

    unary_expression: ($) =>
      choice(
        prec(PREC.not, seq(kw("NOT"), $._expression)),
        prec(PREC.sign, seq(choice("+", "-"), $._expression)),
      ),

    is_expression: ($) =>
      choice(
        prec.left(PREC.predicate, seq($._expression, $._is)),
        // `a = b IS TRUE` tests the comparison.
        prec.left(PREC.compare, seq($._expression, $._is_truth)),
      ),

    _is_truth: (_) =>
      seq(kw("IS"), optional(kw("NOT")), oneOf("TRUE FALSE UNKNOWN")),

    _is: ($) =>
      choice(
        seq(
          kw("IS"),
          optional(kw("NOT")),
          choice(
            oneOf("NULL DIRECTED"),
            seq(choice(kw("TYPED"), "::"), $._type),
            seq(optional(oneOf("NFC NFD NFKC NFKD")), kw("NORMALIZED")),
            seq(kw("LABELED"), $._label),
            seq(oneOf("SOURCE DESTINATION"), kw("OF"), $._primary),
          ),
        ),
        // As in `(n IS Person)-->()`.
        prec(PREC.postfix, $._is_label),
      ),

    type_cast: ($) =>
      prec.left(PREC.predicate, seq($._expression, "::", $._type)),

    _primary: ($) =>
      choice(
        $._name,
        $._literal,
        $.parameter,
        $.substituted_parameter,
        $.parenthesized_expression,
        alias($.unnamed_node, $.node_pattern),
        $.pattern_expression,
        $.list,
        $.list_comprehension,
        $.pattern_comprehension,
        $.list_predicate,
        $.map,
        $.map_projection,
        $.property_expression,
        $.index_expression,
        $.label_expression,
        $.function_call,
        $.case_expression,
        $.let_expression,
        $.exists_expression,
        $.subquery_expression,
        $.object_expression,
      ),

    property_expression: ($) =>
      prec.left(
        PREC.postfix,
        seq(
          choice(seq($._primary, "."), $._integer_dot),
          field("property", $._key),
        ),
      ),

    index_expression: ($) =>
      prec.left(PREC.postfix, seq($._primary, $._brackets)),

    _range: ($) => seq(optional($._expression), "..", optional($._expression)),

    label_expression: ($) =>
      prec.left(PREC.postfix, seq($._primary, ":", $._label)),

    map_projection: ($) =>
      prec.left(PREC.braces, seq($._primary, "{", optional($._projected), "}")),

    _projected: ($) =>
      seq(
        choice(
          $._projected_item,
          seq(names($, CLAUSES, $.property_name), ":", $._expression),
        ),
        repeat(seq(",", $._projected_item)),
        optional(","),
      ),

    _projected_item: ($) =>
      choice("*", seq(".", choice("*", $._key)), $._key, $._entry),

    // `VALUE { … }`, `EXISTS { … }`, `TABLE { … }`
    subquery_expression: ($) =>
      choice(
        prec.left(
          PREC.braces,
          seq($._primary, "{", choice($.statement, $.graph_pattern), "}"),
        ),
        // Even where a name cannot take braces: `USE VALUE { … }.g`.
        prec.dynamic(1, seq(kw("VALUE"), $.block)),
      ),

    // `GRAPH g`, `BINDING TABLE t`
    object_expression: ($) => seq($._binding_kind, $._object),

    function_call: ($) =>
      prec.left(
        PREC.postfix + 1,
        seq(
          field("name", choice($._name, $.property_expression)),
          $.arguments,
          optional(seq(oneOf("DAY YEAR"), kw("TO"), oneOf("MONTH SECOND"))),
        ),
      ),

    arguments: ($) => seq("(", optional($._arguments), ")"),

    _arguments: ($) =>
      seq(optional(oneOf("DISTINCT ALL")), commaSep1($._argument)),

    _argument: ($) =>
      choice(
        "*",
        $._expression,
        // `CAST(x AS INT)`
        seq($._expression, kw("AS"), $._type),
        // `TRIM(LEADING x FROM s)`
        prec(
          -1,
          seq(
            optional($.identifier),
            optional($._expression),
            kw("FROM"),
            $._expression,
          ),
        ),
      ),

    case_expression: ($) => seq(kw("CASE"), $._case, kw("END")),

    _case: ($) => someOf($._expression, repeat1($._when), $._else),

    _when: ($) =>
      seq(kw("WHEN"), commaSep1($._when_operand), kw("THEN"), $._expression),

    _else: ($) => seq(kw("ELSE"), $._expression),

    // A value, or a predicate without its left side.
    _when_operand: ($) =>
      choice(
        $._expression,
        seq($._comparison, $._expression),
        $._is,
        seq(":", $._label),
      ),

    // `LET x = a IN b END`. In `LET x = a OR b IN c END` the last item takes
    // `b IN c`, so there may be no `IN` left.
    let_expression: ($) => seq(choice($.let_clause, $._let_in), kw("END")),

    _let_in: ($) => seq($.let_clause, kw("IN"), $._expression),

    // With braces it is a `subquery_expression`.
    exists_expression: ($) =>
      seq(kw("EXISTS"), "(", choice($.graph_pattern, $._matches), ")"),

    parenthesized_expression: ($) => seq("(", $._condition, ")"),

    _condition: ($) => seq($._expression, optional($.where_clause)),

    unnamed_node: ($) => seq("(", optional($._unnamed_element), ")"),

    _unnamed_element: ($) =>
      seq($._label_spec, optional($.map), optional($.where_clause)),

    // The first node is an expression too: `(a)`, `(a:L)`, `(a {k: 1})`.
    pattern_expression: ($) =>
      prec.right(
        prec.dynamic(
          1,
          seq(
            choice(
              $.parenthesized_expression,
              alias($.unnamed_node, $.node_pattern),
            ),
            repeat1(
              seq(
                choice(
                  alias(choice($._edge, $._spaced_edge), $.edge_pattern),
                  $.simplified_path,
                ),
                $.node_pattern,
              ),
            ),
          ),
        ),
      ),

    // `LIST [a, b]` is an `index_expression`, as `list[0]` is.
    list: ($) => $._brackets,

    // `[x IN xs, 1]` starts like a comprehension.
    _brackets: ($) =>
      seq(
        "[",
        optional(
          choice(
            $._expressions,
            $._range,
            seq($._iteration, ",", $._expressions),
          ),
        ),
        "]",
      ),

    _expressions: ($) => commaSep1($._expression),

    list_comprehension: ($) => seq("[", $._comprehension, "]"),

    _comprehension: ($) => seq($._iteration, optional(seq("|", $._expression))),

    list_predicate: ($) =>
      seq(oneOf("ALL ANY NONE SINGLE"), "(", $._iteration, ")"),

    _iteration: ($) =>
      prec(
        1,
        seq(
          field("name", $._name),
          kw("IN"),
          $._expression,
          optional($.where_clause),
        ),
      ),

    // A path name parses as an equality: `[p = (a)-->(b) | p]`.
    pattern_comprehension: ($) => seq("[", $._pattern_projection, "]"),

    _pattern_projection: ($) => seq($._condition, "|", $._expression),

    map: ($) => seq("{", optional($._entries), "}"),

    _entries: ($) => trailingComma($._entry),

    _entry: ($) => seq($._key, ":", $._expression),

    // --- Types -----------------------------------------------------------

    _typed: ($) => seq(optional($._annotation), $._type),

    _annotation: (_) => choice("::", kw("TYPED")),

    _type: ($) => prec.right(sep1(choice($.type, $.element_type), "|")),

    // `INT`, `SIGNED BIG INTEGER`, `LIST<INT NOT NULL>`, `DECIMAL(5, 2) LIST[3]`
    type: ($) =>
      prec.right(
        seq(
          choice($._type_word, $.fields, kw("NULL")),
          repeat(
            choice(
              $._type_word,
              $._type_suffix,
              seq(
                "(",
                choice(commaSep1($.integer), repeat1($._type_name)),
                ")",
              ),
            ),
          ),
        ),
      ),

    _type_word: ($) =>
      prec.right(
        choice(
          $._type_name,
          alias(/WITH\s+TIME\s+ZONE/i, $.type_name),
          seq(
            alias(choice(/LIST/i, /ARRAY/i, /ANY/i, /VALUE/i), $.type_name),
            optional(seq("<", $._type, ">")),
          ),
        ),
      ),

    _type_name: ($) =>
      choice(
        alias($.identifier, $.type_name),
        alias($.quoted_identifier, $.type_name),
      ),

    _type_suffix: ($) =>
      choice($.fields, kws("NOT NULL"), seq("[", $.integer, "]")),

    fields: ($) =>
      seq("{", optional(trailingComma(choice($.field, $.element_type))), "}"),

    field: ($) => seq($._key, $._typed),

    // `NODE TYPE t :A&B => {k INT}`, `(a :A)-[:R {k INT}]->(b)`,
    // `EDGE r CONNECTING (a TO b)`
    element_type: ($) =>
      prec.right(
        seq(
          choice(
            oneOf("NODE VERTEX EDGE RELATIONSHIP DIRECTED UNDIRECTED"),
            $._endpoint,
          ),
          optional($._element_type_parts),
        ),
      ),

    _element_type_parts: ($) =>
      prec.right(
        repeat1(
          choice(
            $._identifier,
            seq(choice(":", "&", kw("IS")), $._label_name),
            "=>",
            $._type_suffix,
            seq(kw("AS"), $._identifier),
            $._endpoint,
            ...["-", "->", "<-", "~"],
            seq("[", optional($._element_type_parts), "]"),
          ),
        ),
      ),

    _endpoint: ($) => seq("(", optional($._element_type_parts), ")"),

    // --- Names and literals ----------------------------------------------

    // The keywords that can begin an expression. Elsewhere the lexer returns
    // an identifier where no keyword fits.
    _name: ($) =>
      choice(
        $.identifier,
        $.quoted_identifier,
        names(
          $,
          "ANY BINDING CURRENT_SCHEMA EXISTS GRAPH HOME_SCHEMA LET NONE PROPERTY SINGLE TABLE VALUE VARIABLE",
        ),
      ),

    // GQL also reads `"…"` as a name.
    _identifier: ($) =>
      choice($._name, alias($._double_quoted, $.quoted_identifier)),

    // Reserved words are fine as keys.
    _key: ($) =>
      choice(
        alias($.identifier, $.property_name),
        alias($.quoted_identifier, $.property_name),
        alias($._double_quoted, $.property_name),
      ),

    _literal: ($) =>
      choice(
        $.integer,
        $.float,
        $.string,
        $.byte_string,
        $.temporal,
        alias(choice(/TRUE/i, /FALSE/i), $.boolean),
        alias(/NULL/i, $.null),
      ),

    // `DATE '…'`, `DURATION '…'`
    temporal: ($) => prec(1, seq(alias($.identifier, $.type_name), $.string)),

    integer: (_) => /\d[\d_]*|0[xob][\da-f_]+/i,

    float: ($) =>
      choice(
        /(\d[\d_]*)?\.\d[\d_]*(e[+-]?\d[\d_]*)?[mfd]?/i,
        /\d[\d_]*\.?(e[+-]?\d[\d_]*[mfd]?|[mfd])/i,
        $._integer_dot,
      ),

    // `1.` is a number, but `1..2` is a range and `1.k` a property.
    _integer_dot: ($) => prec(PREC.postfix + 1, seq($.integer, ".")),

    // After `@` a backslash is an ordinary character.
    string: ($) =>
      choice($._double_quoted, /'([^'\\]|\\(.|\n)|'')*'|@'([^']|'')*'/),

    _double_quoted: (_) => /"([^"\\]|\\(.|\n)|"")*"|@"([^"]|"")*"/,

    byte_string: (_) => /x'[\da-f ]*'/i,

    parameter: (_) => token(seq("$", PARAMETER_NAME)),

    substituted_parameter: (_) => token(seq("$$", PARAMETER_NAME)),

    identifier: (_) =>
      new RegExp(`[${LETTER}_\\u203f\\u2040\\u2054][${LETTER}\\p{N}_]*`, "u"),

    quoted_identifier: (_) => /@?`([^`]|``)*`/,

    // `--` begins a comment in GQL and is an edge in Cypher. Where an edge
    // can follow, it is a comment only if text other than a node follows on
    // the line, as in `Lexer::at_cypher_edge`.
    comment: (_) =>
      token(
        choice(
          /\/\/[^\r\n]*/,
          /\/\*[^*]*\*+([^/*][^*]*\*+)*\//,
          /--[^\r\n]*/,
          prec(2, /--([ \t]+[^({\s]|[^>({\s])[^\r\n]*/),
        ),
      ),
  },
});
