#!/usr/bin/env bash
# build.sh <tag>: builds the working tree as a dev build that the scripts here can drive, as target/ui/bin/luft-dev-<tag>.
# Without the debug information, which makes up most of the 650 MB of a dev build.
set -euo pipefail
tag=${1:?usage: build.sh <tag>, for example current, before, or after}
root=$(cd "$(dirname "$0")/../.." && pwd); mkdir -p "$root/target/ui/bin"
cargo build --manifest-path "$root/Cargo.toml" -p luft --features dev-mcp
strip --strip-debug -o "$root/target/ui/bin/luft-dev-$tag" "$root/target/debug/luft"
ls -lh "$root/target/ui/bin/luft-dev-$tag"
