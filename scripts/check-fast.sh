#!/usr/bin/env bash
# The same checks as check.sh, but side by side: formatting, then Clippy, doc tests, and every test binary at once.
# Always tests the assets of this folder, not those of an installed copy. Full output: target/check-logs.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd); out=$root/target/check-logs; mkdir -p "$out"; cd "$root"
export LUFT_ASSETS_DIR=$root/assets
cargo fmt --all -- --check && echo "fmt ok"
pids=(); names=()
cargo test --workspace --no-run --message-format=json 2>"$out/build.log" | python3 -c '
import sys,json,os
for l in sys.stdin:
    d=json.loads(l)
    if d.get("reason")=="compiler-artifact" and d["profile"]["test"] and d.get("executable"): print(os.path.dirname(d["manifest_path"]),d["executable"])
    if d.get("reason")=="compiler-message" and d["message"]["level"]=="error": print(d["message"]["rendered"],file=sys.stderr)' > "$out/list"
(cargo clippy --workspace --all-targets -- -D warnings) > "$out/clippy.log" 2>&1 & pids+=($!); names+=(clippy)
(cargo test --workspace --doc) > "$out/doc.log" 2>&1 & pids+=($!); names+=(doc)
while read -r dir exe; do n=$(basename "$exe"); (cd "$dir" && exec "$exe") > "$out/$n.log" 2>&1 & pids+=($!); names+=("$n"); done < "$out/list"
bad=0; for i in "${!pids[@]}"; do wait "${pids[$i]}" || { bad=1; echo "FAILED ${names[$i]}"; grep -E "panicked|FAILED|^error" -A6 "$out/${names[$i]}.log" | head -60; }; done
while read -r _ exe; do cat "$out/$(basename "$exe").log"; done < "$out/list" | awk '/^test result/{p+=$4;f+=$6;i+=$8} END{print p" passed, "f" failed, "i" ignored"}'
[ "$bad" = 0 ] && echo "ALL OK"
