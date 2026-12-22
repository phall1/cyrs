# Bench baselines (spec §17.10)

`nightly.json` is a historical record: MacBook timings of the at-scale
benches from when they landed (cy-y6a). CI does not read it. Comparing a
hosted runner with a MacBook kept the nightly job permanently red, so
`.github/scripts/bench-compare.sh` now measures the old and the new
revision on the same machine. Budgets that are absolute by design live in
`../large_file.budget.toml` and in the benches themselves.

## `incremental_24h.json` (cy-wcv, spec §11.6 / §17.10)

Separate file because the 24h soak is not a criterion-timed bench; the
values captured there are memory-vs-wall-clock, not time-per-iter.

- `baseline_rss_mib` / `steady_rss_mib` — RSS at the first and last
  sample of each mode.
- `tail_slope_kib_per_hr` — OLS slope of the trailing
  `min(8 h, post-warmup)` window.  The slope gate fires when the
  absolute value reaches 100 KiB/hr; see `benches/README.md` for the
  full methodology.

The baseline shipped with cy-wcv is **provisional**: it was captured
during bead landing via a ~10 min smoke (`CY_SOAK_HOURS=0.1667`) to
confirm the bench wiring builds and produces a sensible trace.  Real
runner-representative numbers will land after the first weekly
`soak` job of `weekly.yml`.
