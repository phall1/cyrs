# Spec 0006: one pipeline for all of GQL

**Status:** proposed. The code follows it; the specs it amends are otherwise
in force.
**Amends:** 0001, 0002, 0004, 0005.

## 1. Why

GQL as a whole did not fit the first design. A third of the grammar was
covered, each construct was implemented six times (lexer, parser, ungrammar,
AST, HIR, plan), and some that parsed were dropped silently on the way to the
plan. This spec keeps the goals of 0001 and replaces the parts that stood in
their way.

## 2. Language

1. **Scope.** All of ISO/IEC 39075:2024 is in scope, with all of openCypher 9.
   That includes what 0001 §9.3, §19 and §20 deferred: subqueries in `EXISTS`,
   `VALUE` and `CALL`, sessions, transactions and the catalog.
2. **Dialects** (0001 §9). There is one grammar. `GqlAligned` accepts all of
   it. `OpenCypherV9` lists the kinds of nodes it allows and rejects the rest,
   so that a new construct is rejected until somebody decides otherwise. There
   is no `Neo4jCurrent` mode (0005 §4): it would accept what `GqlAligned`
   accepts.
3. **Precedence.** `IS NULL`, `IN`, `STARTS WITH` and the like bind tighter
   than comparisons, and `^` is left-associative, as the TCK has it.
   `IS TRUE`, `IS FALSE` and `IS UNKNOWN` test a whole comparison.
4. **Contradictions.** `a OR b XOR c` is `a OR (b XOR c)` in openCypher and
   `(a OR b) XOR c` in GQL. This is the one thing whose meaning depends on the
   dialect; lowering decides it, and `GqlAligned` warns (`E4025`).
   **Ambiguity.** Where a word or bracket has two readings, the parser takes
   the likely one. If the text up to the next `;` then has an error, it tries
   the other readings from the error backwards, and keeps what gets rid of all
   errors. The work for this is bounded.
5. **Limits.** Nesting deeper than 128 is an error (`E0023`), and so are chains
   of more than about 500 operators, except of `AND`, `OR` and `XOR`, which may be
   thousands long. Every layer may recurse within these limits.
6. **Honesty.** What parses gets a plan or an error (0005 §3).

## 3. Layers

1. **No AST** (0001 §5). `cyrs-ast`, `cypher.ungrammar` and the generator are
   gone. `cyrs-hir` reads the tree.
2. **The tree** (0001 §4). White space and comments are never inside a node at
   its edge. Files are parsed as a whole: parsing is faster than the splicing
   was. The table of recovery sets and its budget (0001 §4.3) are replaced by
   golden files and by the property that an error is reported near where it is.
3. **The program** (0001 §6). A program has all its variables, scopes and
   references in one place, and clauses keep the form in which GQL states them.
4. **Checks** (0001 §7). `cyrs-schema` has the one table of functions. A type
   that is wrong only for some values, such as `1 STARTS WITH 'a'`, is a
   warning (`E2010`, `E2012`), since such a query runs.
5. **Plans** (0001 §12). One list of operators per statement replaces the read
   and write trees. Subqueries are operators inside of operators. The version
   of plans as JSON is 2.
6. **Codes** (0001 §10). 35 codes without a use are retired, among them
   `E3011` (0002 §9), which reported the correct pattern
   `(:Person)-[:KNOWS]->(:Person)`.
7. **`SchemaProvider`** (0001 §8) lost `StandardLibrary`, `schema_digest`,
   `inverse_of` and the function categories, which nothing used. A schema file
   with `inverse_of` does not load (0002).

## 4. Tools

1. **Formatter** (0001 §13). It does not format text with syntax errors, and
   has no option for trailing commas, which are not part of the language.
2. **Agent** (0001 §15). Protocol version 2. `complete`, `hover` and `rewrite`
   work; nothing is `deferred`.
3. **Command line** (0001 §16). `--dialect` and `--schema` win over the
   manifest.
4. **C** (0004 §5) and **WebAssembly** (0004 §4) pass agent requests and
   responses as strings, so that they have every operation and one contract.
   Python (0004 §6) is a thin module over the same.
5. **Meta-crate** (0001 §17.15). `cyrs-lang` has no features to select layers;
   depend on the layer. It adds `cyrs::analyze` (0005 §2).

## 5. Tests

1. **Conformance** (0001 §17.5) has no baselines to compare with. All of the
   openCypher TCK and every production of the ISO grammar must pass, and plans
   are run to compare results.
2. **Golden files** (0001 §17.6) are text files of many cases each, in place of
   `insta` snapshots and the compiletest layout.
3. **Fuzzing** (0001 §17.4) has two targets that go through all layers, in
   place of seven for one each. On pull requests the corpus must pass; new
   finds of the short exploration are reported and do not block.
4. **Benchmarks** (0001 §17.10). Fixed budgets in milliseconds depend on the
   machine. In their place, time must grow linearly with the input, and
   pull requests are compared with their base on the same machine.
5. **Miri** (0001 §17.12) runs without the aliasing model, which `rowan`
   violates.
6. Release builds unwind. With `panic = "abort"` a panic would have ended the
   process that hosts the C or Python interface.

## 6. Open

- Dates, times and byte strings are parsed, typed and planned, but no test runs
  such plans.
- `Miri` without exceptions needs a fix in `rowan`.
