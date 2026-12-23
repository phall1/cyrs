# Coverage

Everything here is a test in [`cyrs-tck`](../crates/cyrs-tck) that fails if it
stops being true. There are no lists of tolerated failures.

## GQL

ISO publishes no test suite for ISO/IEC 39075:2024. The OpenGQL project
publishes its grammar, and we test against that:

- **Every production.** 2,093 sentences are generated from the grammar so that
  each alternative of all 574 productions occurs in every context. All parse.
  Each gets a plan or an error that explains why it has none, such as an
  undefined variable.
- **Random sentences.** 200,000 random derivations per test run parse, and a
  sample goes through every layer. A nightly run takes 100 million, and a fuzz
  target explores more.
- **Ambiguity.** `TABLE`, `VALUE`, `TYPE` and most other words of GQL are also
  names, and what one is can depend on text far behind it. The parser takes the
  likely reading, and another one if that leads to an error.
- **Reserved words** are exactly those of the grammar.
- **Results.** Queries for what GQL adds, such as path modes, group variables
  and set operators, are run on a small graph and their results compared.
- The 14 samples of OpenGQL and 140 hand-written scenarios.

## openCypher 9

All 3,897 scenarios of the openCypher TCK, version 2024.3:

- Valid queries are accepted and get a plan, in both dialects.
- Invalid queries are rejected. One cannot be: it is wrong only because of
  parameters that arrive with the request.
- The plans of all scenarios are run, and give exactly the rows and changes
  that the TCK expects. In GQL, two give others: see `XOR` below.

## What this does not say

- A database is conformant only if it runs the plans as documented. cyrs does
  not run queries.
- The grammar has rules in prose that no generator can check. We implement
  those we know of.
- `CHAR` and `BINARY` without a length have length 1, as in SQL. The grammar of
  GQL does not say, and we have not seen the prose.
- GQL and openCypher contradict each other about `a OR b XOR c` without
  parentheses. The dialect decides: `(a OR b) XOR c` in GQL, and
  `a OR (b XOR c)` in openCypher. In GQL there is a warning too.
- Errors are not compared in detail: a query that must fail has to fail, not
  with a particular code.
