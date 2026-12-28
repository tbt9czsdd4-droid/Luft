#!/usr/bin/env bash
# nested.sh <command...>: runs it in a nested, invisible KWin with its own D-Bus session and config; always stops it.
set -euo pipefail
scratch=$(cd "$(dirname "$0")/../.." && pwd)/target/ui/tmp; mkdir -p "$scratch"
dir=$(mktemp -d -p "$scratch"); mkdir -p "$dir/config" "$dir/run" "$dir/cache"; chmod 700 "$dir/run"
cat > "$dir/bus.conf" <<X
<busconfig><type>session</type><listen>unix:dir=$dir/run</listen><policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
X
cat > "$dir/inner.sh" <<'X'
#!/usr/bin/env bash
set -euo pipefail
kwin_wayland --virtual --width "${NESTED_WIDTH:-1600}" --height "${NESTED_HEIGHT:-1000}" --socket luft-nested --no-lockscreen > "$DIR/kwin.log" 2>&1 & k=$!
echo $k > "$DIR/kwin.pid"
trap 'kill $k 2>/dev/null || true; wait $k 2>/dev/null || true' EXIT
for _ in $(seq 50); do [ -S "$XDG_RUNTIME_DIR/luft-nested" ] && break; sleep 0.1; done
[ -S "$XDG_RUNTIME_DIR/luft-nested" ] || { echo "KWin did not start"; tail -5 "$DIR/kwin.log"; exit 1; }
WAYLAND_DISPLAY=luft-nested "$@"
X
chmod +x "$dir/inner.sh"
env -u DISPLAY -u WAYLAND_DISPLAY -u DBUS_SESSION_BUS_ADDRESS DIR="$dir" XDG_CONFIG_HOME="$dir/config" XDG_CACHE_HOME="$dir/cache" XDG_RUNTIME_DIR="$dir/run" \
  dbus-run-session --config-file="$dir/bus.conf" -- "$dir/inner.sh" "$@" && r=0 || r=$?
p=$(cat "$dir/kwin.pid"); if kill -0 "$p" 2>/dev/null; then echo "KWin $p STILL RUNS"; else echo "nested KWin $p is gone"; fi
exit $r
