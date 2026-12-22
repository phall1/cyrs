#!/usr/bin/env bash
# Fuzz every target at once (spec §17.4), one process each.
#
#   fuzz.sh <seconds>
#
# With 0 seconds, only replays the corpus: deterministic, so it can block.
# New inputs land in fuzz/corpus/, crashes in fuzz/artifacts/.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
seconds=$1
# cargo-fuzz defaults to musl on Linux, where ASan cannot link the static libc.
triple=$(rustc -vV | sed -n 's/^host: //p')
cargo fuzz build --target "$triple"

export ASAN_OPTIONS=detect_odr_violation=0
declare -A pids
logs=$(mktemp -d)
for target in $(cargo fuzz list); do
  mkdir -p "fuzz/artifacts/$target"
  args=("fuzz/corpus/$target" "-artifact_prefix=fuzz/artifacts/$target/")
  # fuzz_structured_parse reads an RNG seed, not text, so it has no dictionary.
  [[ -f fuzz/dicts/$target.dict ]] && args+=("-dict=fuzz/dicts/$target.dict")
  if ((seconds)); then args+=("-max_total_time=$seconds"); else args+=(-runs=0); fi
  "fuzz/target/$triple/release/$target" "${args[@]}" &>"$logs/$target" &
  pids[$target]=$!
done

failed=0
for target in "${!pids[@]}"; do
  if wait "${pids[$target]}"; then
    echo "ok    $target: $(grep -E '^(Done|#[0-9]+)' "$logs/$target" | tail -1)"
  else
    echo "::error::$target crashed"
    tail -60 "$logs/$target"
    failed=1
  fi
done
exit $failed
