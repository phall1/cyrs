#!/usr/bin/env bash
# Benchmark regression gate (spec §17.10).
#
#   bench-compare.sh <base-rev> <bench>...
#
# Builds and measures both revisions here, on one machine: numbers from two
# different runners differ by more than the 10% this gate looks for. A bench
# fails when its whole confidence interval is past 10%, twice in a row.
# Budgets inside a bench (p95, RSS, ops/s) fail it directly.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
# An all-zero or unknown revision (new branch, rewritten history, manual run).
base=$(git rev-parse --verify --quiet "${1:-none}^{commit}") || base=$(git rev-parse HEAD^)
shift
benches=("${@/#/--bench=}")

work=$(mktemp -d)
git worktree add --quiet --detach "$work/base" "$base"
trap 'git worktree remove --force "$work/base"' EXIT
export CARGO_TARGET_DIR=$PWD/benches/target CRITERION_HOME=$work/criterion

measure() { # <checkout> <criterion args>...
  local manifest=$1/benches/Cargo.toml
  shift
  cargo bench --manifest-path "$manifest" --no-fail-fast "${benches[@]}" -- \
    --warm-up-time 1 --measurement-time 3 "$@"
}

for attempt in 1 2; do
  # The base revision's own budget failures are not this change's fault.
  measure "$work/base" --save-baseline base || echo "::warning::base $base did not run cleanly"
  measure . --baseline-lenient base

  report=$(find "$CRITERION_HOME" -path '*/change/estimates.json' -exec jq -r '
    .mean as $m | (input_filename | split("/")[-3]) as $name
    | [if $m.confidence_interval.lower_bound > 0.10 then "SLOWER" else "ok" end,
       $name, "\($m.point_estimate * 1000 | round / 10)%"] | @tsv' {} \; | sort -k2)
  printf 'attempt %s, against %s:\n%s\n' "$attempt" "$base" "$report" |
    tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
  [[ -n $report ]] || echo "::warning::nothing to compare against"
  grep -q SLOWER <<<"$report" || exit 0
done
echo "::error::more than 10% slower than $base"
exit 1
