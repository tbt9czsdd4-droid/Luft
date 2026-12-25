#!/usr/bin/env bash
# run.sh [commit]: speed of stepping through long games and of new engine lines, in both layouts, without a display.
# Measures a copy of the working tree or of a commit, in target/ui/bench. The build is optimised, but not as slowly as a
# release (thin LTO), so compare the times only with those of other runs of this script.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); root=$(cd "$here/../../.." && pwd); work=$root/target/ui/bench; tree=$work/tree; mkdir -p "$tree"
# Always the same folder, so that builds do not pile up; -m gives every file a new time, so that Cargo sees each change.
if [ $# -gt 0 ]; then git -C "$root" archive "$1" | tar -xm -C "$tree"
else git -C "$root" ls-files -z | (cd "$root" && tar --null -T - -c) | tar -xm -C "$tree"; fi
tests=$tree/crates/app/src/tests; cp "$here/flow_bench.rs" "$here/lines_bench.rs" "$tests/"
grep -qx "mod windows;" "$tests/mod.rs"; sed -i "s/^mod windows;$/mod windows;\nmod flow_bench;\nmod lines_bench;/" "$tests/mod.rs"
printf '\npub(super) fn bench_game() -> String { evaluated_game(20) }\n' >> "$tests/windows.rs"
cd "$tree"; export LUFT_ASSETS_DIR=$tree/assets CARGO_TARGET_DIR=$work/target CARGO_PROFILE_RELEASE_LTO=thin CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
cargo test --release -p luft --bin luft --no-run 2> "$work/build.log" || { tail -40 "$work/build.log"; exit 1; }
for b in flow_bench lines_bench; do cargo test -q --release -p luft --bin luft -- --ignored --nocapture --test-threads=1 "$b" 2>&1 | grep -E "nibbler=|^test result|panicked"; done
