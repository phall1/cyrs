# cyrs-tck

Conformance tests for [cyrs](https://github.com/phall1/cyrs), and the tools
they need: a reader of TCK scenarios, a generator of sentences from the ISO
grammar, and an evaluator that runs plans on a small graph in memory. Not
published.

| Test | Corpus | Requires |
| --- | --- | --- |
| `opencypher` | [the openCypher TCK](./tck/full) | valid queries get a plan in both dialects, invalid ones an error, and plans give the expected results |
| `gql` | sentences of [the ISO grammar](./tck/opengql-grammar) | all productions, and random sentences, are accepted |
| `golden` | [`tests/golden/gql.txt`](./tests/golden/gql.txt) | GQL queries give the recorded results |
| `corpora` | the rest of [`tck/`](./tck) | the verdict written next to each query |

There is no list of failures to tolerate. What the numbers mean is in
[docs/coverage.md](../../docs/coverage.md).

If you write an executor for plans, [`src/eval`](./src/eval) shows what each
operator has to do.
