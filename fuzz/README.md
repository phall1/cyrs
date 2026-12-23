# Fuzzing (spec 0001 §17.4)

| Target | Input | Reaches |
|---|---|---|
| `text` | any text | error recovery, broken and half-typed queries |
| `sentences` | bytes that choose productions of the ISO grammar | deep, valid structure |

Both run the whole front end through `cyrs_tck::pipeline`, as the tests do.
Whatever the input: nothing panics, the tree is lossless, every diagnostic
points into the text, there is a plan or an error that says why not, and
formatting keeps the meaning and the comments and is stable.

```sh
cargo xtask fuzz text                 # five minutes
.github/scripts/fuzz.sh 0             # replay both corpora, as CI does
```

Every change replays the corpora, which can fail it, and explores for 90
seconds, which cannot. Each night explores for 40 minutes, starting from what
earlier nights found; any crash there is a blocking bug.

## A crash

1. The input is in `fuzz/artifacts/<target>/`; the message says what broke.
   Reproduce it with `cargo +nightly fuzz run <target> <file>`, and shrink it
   with `cargo +nightly fuzz tmin <target> <file>`.
2. Fix it, with the shrunk query as a case in the golden files of the crate at
   fault.
3. Keep it as `fuzz/corpus/<target>/seed_<what>`. Files not named `seed…` are
   finds of the fuzzer, which git ignores.

`dicts/text.dict` lists the words the fuzzer splices in. Add new keywords when
you like; it finds many of them by itself.
