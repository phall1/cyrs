# The ISO grammar

| | |
| --- | --- |
| Upstream | <https://github.com/opengql/grammar> |
| Commit | `16ea71bd320ad07fd2c46a3066afbaef7d226922` |
| File | `GQL.g4`, unchanged |
| Fetched | 2026-05-19 |
| License | Apache-2.0 |

`cyrs_tck::reference` reads the file when the tests run and derives sentences
from it, without ANTLR. To update, replace the file and the commit above, and
run `cargo test -p cyrs-tck --test gql`: it names each production that is not
accepted.
