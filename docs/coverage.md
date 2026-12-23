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
  sample goes through every layer. A fuzz target explores more.
- **Reserved words** are exactly those of the grammar.
- **Results.** Queries for what GQL adds, such as path modes, group variables
  and set operators, are run on a small graph and their results compared.
- The 14 samples of OpenGQL and 140 hand-written scenarios.

## openCypher 9

All 3,897 scenarios of the openCypher TCK, version 2024.3:

- Valid queries are accepted and get a plan, in both dialects.
- Invalid queries are rejected. One cannot be: it is wrong only because of
  parameters that arrive with the request.
- The plans of 2,828 scenarios are run, and give exactly the rows and changes
  that the TCK expects. The rest use dates and times, which the evaluator in
  the tests does not have.

## What this does not say

- A database is conformant only if it runs the plans as documented. cyrs does
  not run queries.
- The grammar has rules in prose that no generator can check. We implement
  those we know of.
- Where GQL and openCypher contradict each other, we follow openCypher and warn.
  We know of one case, `a OR b XOR c` without parentheses.
- The grammar is ambiguous in places. In a few sentences per million, all with
  variables named like keywords (`TABLE`, `GRAPH`, `VALUE`), the parser
  chooses a reading in which the rest does not fit, and reports an error.
  Quoting the name helps.
- Errors are not compared in detail: a query that must fail has to fail, not
  with a particular code.
