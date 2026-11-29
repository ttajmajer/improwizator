#!/usr/bin/env bash
# Starts everything needed for listening: the Improwizator app + 3 Helm instances (jalv): helm-pad gets
# improwizator-pad:pad (channel 1), helm-bass gets improwizator-bass:bass (channel 2), helm-arp gets
# improwizator-arp:arp (channel 3); MIDI and audio connected.
# Closing the app window (or Ctrl+C in this terminal) tears the rig down. See docs/test-rig.md.
#   scripts/demo.sh [helm_instance_count=3]
# The app no longer has an improwizator:out port, so the script waits for all three ports (pad, bass and arp).
set -u
cd "$(dirname "$0")/.."
export DISPLAY=${DISPLAY:-:0}
export RIG_BACKEND=${RIG_BACKEND:-jalv}
export RIG_PORTS=${RIG_PORTS:-"improwizator-pad:pad improwizator-bass:bass improwizator-arp:arp"}
export RIG_NAMES=${RIG_NAMES:-"helm-pad helm-bass helm-arp"}
export RIG_N=${1:-3}
PORT_PAD=improwizator-pad:pad
PORT_BASS=improwizator-bass:bass
PORT_ARP=improwizator-arp:arp
APP=target/release/app
LOG=${XDG_RUNTIME_DIR:-/tmp}/improwizator-app.log
APP_PID=""

die() { echo "ERROR: $*" >&2; exit 1; }
systemctl --user is-active --quiet pipewire || die "pipewire is not running (systemctl --user start pipewire)"
systemctl --user is-active --quiet wireplumber || die "wireplumber is not running (systemctl --user start wireplumber)"
pgrep -x app >/dev/null && die "the app is already running (close the Improwizator window)"

cleanup() {
  trap - EXIT INT TERM
  echo "cleaning up..."
  if [ -n "$APP_PID" ] && kill -0 "$APP_PID" 2>/dev/null; then
    win=$(xdotool search --pid "$APP_PID" 2>/dev/null | head -1)
    [ -n "$win" ] && xdotool windowquit "$win" 2>/dev/null || kill -TERM "$APP_PID" 2>/dev/null
    for _ in $(seq 20); do kill -0 "$APP_PID" 2>/dev/null || break; sleep 0.25; done
    kill -0 "$APP_PID" 2>/dev/null && kill -KILL "$APP_PID"
  fi
  scripts/test-rig.sh down
}
trap cleanup EXIT INT TERM

echo "building the app (release)..."
cargo build --release -p app 2>&1 | tail -1 || die "build failed"
[ -x "$APP" ] || die "missing $APP"

echo "starting Improwizator..."
setsid nohup "$APP" >"$LOG" 2>&1 </dev/null &
APP_PID=$!
ports_up() { # are all three app ports visible in PipeWire
  local out; out=$(pw-link -o 2>/dev/null)
  grep -q -F "$PORT_PAD" <<<"$out" && grep -q -F "$PORT_BASS" <<<"$out" && grep -q -F "$PORT_ARP" <<<"$out"
}
for _ in $(seq 60); do
  ports_up && break
  kill -0 "$APP_PID" 2>/dev/null || { tail -5 "$LOG" >&2; die "the app exited (log: $LOG)"; }
  sleep 0.25
done
ports_up || die "ports $PORT_PAD, $PORT_BASS and $PORT_ARP did not appear (pw-link -o)"

echo "starting Helm ($RIG_N instances)..."
scripts/test-rig.sh up || die "the rig failed to start"
scripts/test-rig.sh connect

echo
echo "Ready: click START in the Improwizator window (pad: helm-pad, bass: helm-bass, arp: helm-arp). Closing the window ends the session and cleans everything up."
wait "$APP_PID" 2>/dev/null
