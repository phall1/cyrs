# Diagnostics

Every message has a code that keeps its meaning for ever: codes of removed
checks are not used again. `E4500` to `E4999` are for embedders and never
assigned here. A code says what the finding is about, not how bad it is: some
`E` codes are reported as warnings.

Everything is checked at once and reported in source order. The schema codes
need a [schema](./specs/0002-schema-file-format.md). Lints are off unless you
ask for them, with `cypher check --lints`, the `lints` option of the language
server, or [`[project.lint]`](./specs/0003-project-manifest.md) in a manifest.

This page is generated from [`codes.rs`](../crates/cyrs-diag/src/codes.rs) by
`BLESS=1 cargo test -p cyrs-diag --test docs`.

## Syntax

| Code | Meaning |
| --- | --- |
| `E0001` | Generic / unclassified syntax error. |
| `E0002` | Unexpected token encountered. |
| `E0004` | Unclosed string literal (missing closing quote). |
| `E0005` | Unclosed block comment (missing `*/`). |
| `E0006` | Invalid numeric literal (bad digits or suffix). |
| `E0007` | Expected a statement (clause keyword) but found something else. |
| `E0008` | Expected `;` or end of input after statement. |
| `E0009` | Expected `(` to start a node pattern. |
| `E0010` | Expected a node pattern after a relationship pattern. |
| `E0011` | Expected `)` to close a node pattern. |
| `E0014` | Expected `-` or `->` to close a relationship pattern. |
| `E0015` | Expected `]` to close a relationship detail block. |
| `E0016` | Expected a label name after `:`. |
| `E0017` | Expected a relationship type name after `:`. |
| `E0018` | Expected `}` to close a property map. |
| `E0019` | Expected a property key identifier. |
| `E0020` | Expected `:` separating a property key from its value. |
| `E0021` | Expected an expression for a property value. |
| `E0022` | Expected an identifier. |
| `E0023` | Too deeply nested. |
| `E0024` | Expected an operand after a unary operator. |
| `E0025` | Expected `NULL` after `IS` (or `IS NOT`). |
| `E0026` | Expected a right-hand side operand for a binary expression. |
| `E0027` | Expected an expression inside parentheses. |
| `E0028` | Expected `)` to close a parenthesised expression. |
| `E0029` | Expected `WITH` after `STARTS` (i.e. `STARTS WITH`). |
| `E0030` | Expected `WITH` after `ENDS` (i.e. `ENDS WITH`). |
| `E0031` | Expected a property key name after `.`. |
| `E0032` | Expected an index expression inside `[…]`. |
| `E0033` | Expected `]` to close a subscript / index expression. |
| `E0034` | Expected `)` to close a function call argument list. |
| `E0035` | Expected a function call argument expression. |
| `E0036` | Expected an expression in a `RETURN` item. |
| `E0037` | Expected an identifier after `AS` (alias). |
| `E0038` | Expected `BY` after `ORDER` (i.e. `ORDER BY`). |
| `E0039` | Expected an expression in an `ORDER BY` item. |
| `E0040` | Expected an expression after `SKIP`. |
| `E0041` | Expected an expression after `LIMIT`. |
| `E0042` | Expected `MATCH` or `CALL` after `OPTIONAL`. |
| `E0043` | Expected an expression after `WHERE`. |
| `E0045` | Expected a clause keyword (`MATCH`, `WITH`, `RETURN`, …). |
| `E0046` | Invalid escape sequence in a string literal. |
| `E0047` | Expected an expression in a list literal. |
| `E0048` | Expected `]` to close a list literal. |
| `E0049` | Expected a key in a map literal. |
| `E0050` | Expected `:` in a map literal entry. |
| `E0051` | Expected an expression for a map literal value. |
| `E0052` | Expected `}` to close a map literal. |
| `E0053` | Expected an expression after `UNWIND`. |
| `E0054` | Expected `AS` after an `UNWIND` expression. |
| `E0055` | Expected a pattern after `CREATE`. |
| `E0056` | Expected a pattern after `MERGE`. |
| `E0057` | Expected a SET item (property assignment or label add). |
| `E0058` | Expected a REMOVE item (property access or label). |
| `E0059` | Expected an expression after `DELETE`. |
| `E0060` | Expected `DELETE` after `DETACH`. |
| `E0061` | Expected `CREATE` or `MATCH` after `ON` in a MERGE action. |
| `E0064` | Expected `]` to close an index or a slice. |
| `E0066` | Expected `IN` between the list-predicate binder and its source expression. |
| `E0067` | Expected `)` to close a list-predicate expression. |
| `E0069` | Expected `\|` or `]` in list comprehension. |
| `E0070` | Expected `THEN` in a `CASE` arm. |
| `E0071` | Expected `END` to close a `CASE` expression. |
| `E0072` | Expected `)` to close `EXISTS(…)`. |
| `E0073` | Expected a procedure name after `CALL`. |
| `E0074` | Expected `)` to close a `CALL` argument list. |
| `E0075` | Expected a column name in `YIELD`. |
| `E0077` | Expected `)` to close `shortestPath` / `allShortestPaths`. |
| `E0078` | Expected `}` to close a map projection. |
| `E0079` | Expected a property name or `*` after `.` in a map projection. |
| `E0080` | Expected `:` in a map projection. |
| `E0081` | Expected expression for map projection literal value. |
| `E0082` | Expected an item in map projection: `.name`, `key: expr`, `.*`, or `*`. |
| `E0083` | Expected a pattern after `INSERT`. |
| `E0084` | Expected an expression after `FILTER`. |
| `E0086` | Expected a name after `EXCLUDE`. |
| `E0088` | Expected a type after `IS TYPED`. |
| `E0089` | Expected a type after `::`. |
| `E0090` | Expected `ELEMENTS` after `REPEATABLE` (or `EDGES` after `DIFFERENT`) in a `MATCH` path-mode prefix (GQL §10.6.3). |
| `E0091` | Expected `SET` after `SESSION` (GQL §14.15). |
| `E0092` | Expected `GRAPH`, `PROPERTY`, `TIME`, or `VALUE` after `SESSION SET` (GQL §14.15). |
| `E0094` | Expected `ZONE` after `SESSION SET TIME`. |
| `E0095` | Expected string literal time-zone after `SESSION SET TIME ZONE`. |
| `E0096` | Expected `$param` in `SESSION SET VALUE`. |
| `E0098` | Expected expression after `=` in `SESSION SET VALUE`. |
| `E0099` | Expected `BY` after `GROUP` in a `RETURN ... GROUP BY` trailer (GQL §14.13.3). |
| `E0100` | Expected expression in `GROUP BY`. |
| `E0101` | Expected a label expression after `!` in a label negation (GQL §16.4). |
| `E0102` | Expected `)` to close a parenthesised label expression (GQL §16.4). |
| `E0103` | Expected a label expression — a label name, `%`, `!`, or `(` (GQL §16.4). |
| `E0104` | Expected `FIRST` or `LAST` after `NULLS` in a sort specification's `nullOrdering` trailer (GQL §14.13.6). |
| `E0105` | Expected expression after `OFFSET` (GQL §14.13.7). |
| `E0106` | Expected `\|` before the projection of a pattern comprehension `[(a)-->(b) WHERE p \| e]` (openCypher 9 `PatternComprehension`). |
| `E0107` | Expected `}` to close a block. |
| `E0108` | Expected a `{ … }` block. |
| `E0109` | Expected a graph, schema or type name. |
| `E0110` | Expected `=` in a variable definition. |
| `E0111` | Expected `IN` in `FOR`. |
| `E0112` | Expected a graph pattern or query after `SELECT … FROM`. |
| `E0113` | Expected a path pattern. |
| `E0114` | Expected a quantifier bound. |
| `E0115` | Expected a simplified path element. |
| `E0116` | Expected a type. |
| `E0117` | Expected a predicate after `IS`. |
| `E0118` | Expected a session command. |
| `E0119` | Expected `TRANSACTION`. |
| `E0120` | Expected what to create or drop. |

## Names

| Code | Meaning |
| --- | --- |
| `E1001` | Unresolved variable reference. |
| `E1002` | A variable hides an outer one. A warning, and only on request. |
| `E1006` | A name is introduced twice where it must be new (`CREATE (n)` over a bound `n`, `UNWIND … AS x` over a visible `x`). |
| `E1007` | Two result columns share a name. |
| `E1008` | An expression carried through `WITH` or a subquery needs `AS name`. |
| `E1009` | A graph type names a node type that it does not define. |

## Meaning

| Code | Meaning |
| --- | --- |
| `E2007` | A node, relationship or path in arithmetic. |
| `E2008` | A variable of the wrong kind in a pattern, such as a path where a node is expected. |
| `E2009` | Arithmetic with something that is not a number. |
| `E2010` | String-operator operand has a non-string type. |
| `E2011` | Boolean-operator operand has a non-boolean type. |
| `E2012` | `IN` list element type mismatch. |
| `E2013` | `IN` right-hand operand is not a list. |
| `E2014` | One relationship variable is used for two relationships of a pattern. |
| `E2015` | `RETURN *` or `WITH *` with no variables in scope. |
| `E2016` | The arms of `UNION`, `EXCEPT`, `INTERSECT` or `OTHERWISE` return different columns. |
| `E2017` | `UNION` and `UNION ALL` (or other set operators) mixed without a block. |
| `E2018` | A clause where the language does not allow it. |
| `E2019` | A query that neither returns a result nor changes anything. |
| `E2020` | A numeric literal that does not fit its type. |
| `E2021` | An aggregate function where rows are not grouped (`WHERE count(*) > 1`). |
| `E2022` | An aggregate function inside another. |
| `E2023` | An expression mixes aggregates with values that are not grouping keys. |
| `E2024` | A pattern that can be matched but not created. |
| `E2025` | `SKIP`, `LIMIT` and similar need a value that does not depend on the row. |
| `E2026` | A negative number where a count is needed. |
| `E2027` | A construct whose parts are valid but whose combination is not. |
| `E2028` | A value of the wrong kind for its use (`DELETE 1`, `LIMIT 1.5`, `[1].name`). |

## Schema

| Code | Meaning |
| --- | --- |
| `E3001` | Unknown node label. |
| `E3002` | Unknown relationship type. |
| `E3003` | A property that the schema does not declare for the labels or the type. |
| `E3004` | Property type mismatch. |
| `E3006` | Unknown function name. |
| `E3007` | Function or procedure arity mismatch. |
| `E3008` | Unknown procedure name. |
| `E3009` | The properties of a `MERGE` are not a key of the schema, so it may match several elements. |
| `E3010` | A schema file uses a type whose values are not checked. |
| `E3012` | A relationship pattern connects labels that its type does not connect. |
| `E3013` | `YIELD` names a column that the procedure does not return. |

## Dialect

| Code | Meaning |
| --- | --- |
| `E4010` | `!` in a label expression, which openCypher does not have. |
| `E4016` | A function of the APOC library. |
| `E4020` | A session command, which openCypher does not have. |
| `E4021` | `CREATE GRAPH` and the like, which openCypher does not have. |
| `E4023` | Labels that the schema says no node can have together. |
| `E4024` | GQL syntax that openCypher does not have. |
| `E4025` | `a OR b XOR c`, which GQL and openCypher group differently. A warning; we follow openCypher. |

## Types

| Code | Meaning |
| --- | --- |
| `E5003` | Two types that cannot be the same. |
| `E5010` | Indexing or slicing applied to a non-list expression. |
| `E5011` | List-predicate iterable is not a list. |
| `E5012` | Built-in function argument kind mismatch. |

## Lints

| Code | Meaning |
| --- | --- |
| `W6010` | No relationship type of the schema uses this label. |
| `W6011` | A variable of a pattern is never used. |
| `W6012` | A `MATCH` repeats an earlier one. |
| `W6013` | A pattern without labels, although there is a schema. |
| `W6014` | Two `MATCH` clauses share no variable, so every row of one meets every row of the other. |
| `W6015` | `RETURN *` returns very many variables. |
| `W6016` | A condition on what `OPTIONAL MATCH` found, which removes the rows without a match. Put it into the `MATCH`. |
