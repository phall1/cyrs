# Benchmarks (spec 0001 §17.10)

| Bench | Question | Run by |
|---|---|---|
| `frontend` | What does each layer cost, for one query, a 10,000-line file and an editor? | every change |
| `scaling` | Is every layer linear in the length of its input? | every night |
| `soak` | Does a long session stop growing? | every week, for four hours |

```sh
cargo bench --manifest-path benches/Cargo.toml --bench frontend
CY_SOAK_HOURS=24 cargo bench --manifest-path benches/Cargo.toml --bench soak
```

`scaling` and `soak` fail by themselves. `frontend` only measures;
`.github/scripts/bench-compare.sh <revision> frontend` compares it with
another revision. It builds and runs both on one machine, because two hosted
runners differ by more than the 10% it looks for, and fails when the whole
confidence interval is past 10% twice in a row. There are no budgets in
milliseconds: they would measure the runner.
