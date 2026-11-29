#!/usr/bin/env bash
# Test rig: N Helm instances for Improwizator. See docs/test-rig.md.
#   test-rig.sh up | down | status | connect
# Backends (RIG_BACKEND):
#   jalv        (auto, when JACK from PipeWire is present) Helm as an LV2 plugin in jalv.gtk3/jalv, each instance
#               has its own MIDI port -> fully separated streams. Requires pipewire-jack (pw-jack).
#   standalone  (auto, when pipewire-jack is absent) helm-synth; all instances listen to Midi Through
#               (does NOT separate streams).
# Variables (defaults):
#   RIG_PORTS="improwizator-pad:pad improwizator-bass:bass improwizator-arp:arp"   ALSA-seq "client:port" sources
#                                 (instance i <- i-th port; each value is "client:port" from aconnect -l)
#   RIG_NAMES="helm-pad helm-bass helm-arp"   JACK client names of the instances (jalv -n)
#   RIG_DISPLAY=${DISPLAY:-:0}    window display
#   RIG_JALV=auto                 jalv.gtk3 if available (and DISPLAY works), otherwise jalv
#   RIG_URI=http://tytel.org/helm LV2 plugin URI
#   RIG_THROUGH=14:0              Midi Through port (standalone backend)
#   RIG_HELM=helm-synth           synth command (standalone backend)
set -u
RIG_PORTS=${RIG_PORTS:-"improwizator-pad:pad improwizator-bass:bass improwizator-arp:arp"}
RIG_NAMES=${RIG_NAMES:-"helm-pad helm-bass helm-arp"}
RIG_URI=${RIG_URI:-http://tytel.org/helm}
RIG_JALV=${RIG_JALV:-auto}
RIG_BACKEND=${RIG_BACKEND:-auto}
RIG_DISPLAY=${RIG_DISPLAY:-${DISPLAY:-:0}}
RIG_THROUGH=${RIG_THROUGH:-14:0}
RIG_HELM=${RIG_HELM:-helm-synth}
STATE=${XDG_RUNTIME_DIR:+$XDG_RUNTIME_DIR/impro-rig}
STATE=${STATE:-/tmp/impro-rig}
PIDS=$STATE/pids        # "idx pid"
CONNS=$STATE/conns      # "src dst" (created by us)
read -ra PORTS <<<"$RIG_PORTS"
read -ra NAMES <<<"$RIG_NAMES"
N=${RIG_N:-${#PORTS[@]}}

RIG_DISPLAY=${RIG_DISPLAY:-${DISPLAY:-:0}}
RIG_THROUGH=${RIG_THROUGH:-14:0}
RIG_HELM=${RIG_HELM:-helm-synth}
STATE=${XDG_RUNTIME_DIR:+$XDG_RUNTIME_DIR/impro-rig}
STATE=${STATE:-/tmp/impro-rig}
PIDS=$STATE/pids        # "idx pid"
CONNS=$STATE/conns      # "typ src dst" (created by us; type: seq|pw)
BACKEND_FILE=$STATE/backend
N=${RIG_N:-${#PORTS[@]}}
HAVE_SEQ=1

seq_ports() { # -> "cid:port<TAB>pid<TAB>client_name<TAB>port_name"
  aconnect -l | awk '
    /^client / { match($0,/client [0-9]+/); cid=substr($0,RSTART+7,RLENGTH-7)
                 cname=$0; sub(/^client [0-9]+: \x27/,"",cname); sub(/\x27 .*/,"",cname)
                 pid="-"; if (match($0,/pid=[0-9]+/)) pid=substr($0,RSTART+4,RLENGTH-4); next }
    /^ +[0-9]+ \x27/ { p=$1; pn=$0; sub(/^ +[0-9]+ \x27/,"",pn); sub(/\x27 *$/,"",pn); gsub(/ +$/,"",pn)
                 print cid ":" p "\t" pid "\t" cname "\t" pn }'
}
src_addr() { # "client:port" -> ALSA-seq "cid:port"
  local c=${1%%:*} n=${1#*:}
  seq_ports | awk -F'\t' -v c="$c" -v n="$n" '$3==c && $4==n{print $1; exit}'
}
pw_src_port() { # "client:port" -> full name of the MIDI output port in PipeWire (Midi-Bridge)
  local c=${1%%:*} n=${1#*:}
  pw-link -o 2>/dev/null | grep '^Midi-Bridge:' | grep -F -- "$c" | grep -F -- "$n" | head -1
}
pw_dst_port() { # jalv client name -> the instance's MIDI input port
  pw-link -i 2>/dev/null | grep -F -- "$1:" | grep -i -E 'midi|events' | head -1
}
alive() { # pid -> is it our process (jalv/helm)
  [ -r "/proc/$1/cmdline" ] && tr '\0' ' ' <"/proc/$1/cmdline" | grep -q -E "jalv|$RIG_HELM"
}
backend() {
  if [ -f "$BACKEND_FILE" ]; then cat "$BACKEND_FILE"; return; fi
  case "$RIG_BACKEND" in
    jalv|standalone) echo "$RIG_BACKEND"; return ;;
  esac
  if command -v jalv >/dev/null && { command -v pw-jack >/dev/null || jack_is_pipewire; }; then echo jalv
  else echo standalone; fi
}
jack_is_pipewire() { # does plain libjack.so.0 come from pipewire-jack? (alternative to pw-jack)
  ldconfig -p 2>/dev/null | awk '/libjack\.so\.0 /{print $NF}' | xargs -r readlink -f | grep -q pipewire
}
jalv_bin() {
  if [ "$RIG_JALV" != auto ]; then echo "$RIG_JALV"; return; fi
  if command -v jalv.gtk3 >/dev/null && DISPLAY=$RIG_DISPLAY xset q >/dev/null 2>&1; then echo jalv.gtk3
  elif command -v jalv.gtk3 >/dev/null && [ -z "$(command -v xset)" ]; then echo jalv.gtk3
  else echo jalv; fi
}
launch_cmd() { # idx -> command (as an array in LAUNCH)
  local i=$1 name=${NAMES[$(($1-1))]:-helm-$1}
  if [ "$(backend)" = jalv ]; then
    LAUNCH=()
    command -v pw-jack >/dev/null && LAUNCH+=(pw-jack)
    LAUNCH+=("$(jalv_bin)" -n "$name" -x "$RIG_URI")
  else LAUNCH=("$RIG_HELM"); fi
}

cmd_up() {
  mkdir -p "$STATE"; touch "$PIDS" "$CONNS"
  local be; be=$(backend); echo "$be" >"$BACKEND_FILE"
  if [ "$be" = jalv ]; then
    command -v jalv >/dev/null || { echo "jalv not found in PATH" >&2; rm -rf "$STATE"; exit 1; }
    if ! command -v pw-jack >/dev/null && ! jack_is_pipewire; then
      echo "pipewire-jack (pw-jack) is missing: jalv has no JACK server. Install pipewire-jack or use RIG_BACKEND=standalone" >&2
      rm -rf "$STATE"; exit 1
    fi
  else command -v "$RIG_HELM" >/dev/null || { echo "$RIG_HELM not found in PATH" >&2; rm -rf "$STATE"; exit 1; }; fi
  for ((i=1;i<=N;i++)); do
    old=$(awk -v i="$i" '$1==i{print $2}' "$PIDS")
    if [ -n "$old" ] && alive "$old"; then echo "instance $i is already running (pid $old)"; continue; fi
    sed -i "/^$i /d" "$PIDS"
    launch_cmd "$i"
    DISPLAY=$RIG_DISPLAY setsid nohup "${LAUNCH[@]}" >"$STATE/helm$i.log" 2>&1 </dev/null &
    pid=$!; echo "$i $pid" >>"$PIDS"
    if [ "$be" = jalv ]; then
      for _ in $(seq 40); do [ -n "$(pw_dst_port "${NAMES[$((i-1))]:-helm-$i}")" ] && break
        kill -0 "$pid" 2>/dev/null || break; sleep 0.25; done
      if kill -0 "$pid" 2>/dev/null; then echo "instance $i (${NAMES[$((i-1))]:-helm-$i}): pid $pid, MIDI port: $(pw_dst_port "${NAMES[$((i-1))]:-helm-$i}")"
      else echo "instance $i failed to start, see $STATE/helm$i.log" >&2; tail -3 "$STATE/helm$i.log" >&2; fi
    else
      sleep 1; echo "instance $i: pid $pid (standalone)"
    fi
  done
}

kill_pids() {
  [ -f "$PIDS" ] || return 0
  while read -r i pid; do alive "$pid" && kill -TERM "$pid" 2>/dev/null; done <"$PIDS"
  for _ in $(seq 20); do
    left=0; while read -r i pid; do alive "$pid" && left=1; done <"$PIDS"
    [ $left = 0 ] && break; sleep 0.25
  done
  while read -r i pid; do alive "$pid" && { echo "SIGKILL $pid"; kill -KILL "$pid"; }; done <"$PIDS"
}

cmd_down() {
  [ -f "$CONNS" ] && while read -r t s d; do
    [ -z "$s" ] && continue
    if [ "$t" = seq ]; then aconnect -d "$s" "$d" 2>/dev/null; else pw-link -d "$s" "$d" 2>/dev/null; fi
  done <"$CONNS"
  kill_pids
  rm -rf "$STATE"; echo "rig stopped"
}

link_audio() { # jalv instance name -> default audio output (speakers)
  local name=$1 sink o1 o2 fl fr
  sink=$(pactl get-default-sink 2>/dev/null)
  [ -z "$sink" ] && { echo "no default audio output (pactl get-default-sink)" >&2; return; }
  for ch in 1:FL 2:FR; do
    o1="$name:lv2_audio_out_${ch%%:*}"; o2="$sink:playback_${ch##*:}"
    if pw-link "$o1" "$o2" 2>/dev/null; then echo "$o1 -> $o2"; echo "pw $o1 $o2" >>"$CONNS"
    elif pw-link -l 2>/dev/null | grep -A1 -F "$o1" | grep -qF "$o2"; then :
    else echo "pw-link '$o1' -> '$o2' failed" >&2; fi
  done
}

cmd_connect() {
  [ -f "$PIDS" ] || { echo "rig is not running (run up first)" >&2; exit 1; }
  touch "$CONNS"; local be; be=$(backend)
  if [ "$be" = jalv ]; then
    for ((i=1;i<=N;i++)); do link_audio "${NAMES[$((i-1))]:-helm-$i}"; done
  fi
  for ((i=1;i<=N;i++)); do
    spec=${PORTS[$((i-1))]:-}; [ -z "$spec" ] && continue
    if [ "$be" = jalv ]; then
      local name=${NAMES[$((i-1))]:-helm-$i} s d
      s=$(pw_src_port "$spec"); d=$(pw_dst_port "$name")
      [ -z "$s" ] && { echo "source '$spec' does not exist in PipeWire (skipping instance $i)"; continue; }
      [ -z "$d" ] && { echo "instance $i ($name) has no MIDI port (skipping)"; continue; }
      if pw-link "$s" "$d" 2>/dev/null; then echo "$s -> $d"; echo "pw $s $d" >>"$CONNS"
      else echo "pw-link '$s' -> '$d' failed" >&2; fi
    else
      src=$(src_addr "$spec")
      [ -z "$src" ] && { echo "port '$spec' does not exist (skipping instance $i)"; continue; }
      if aconnect "$src" "$RIG_THROUGH" 2>/dev/null; then
        echo "$src -> $RIG_THROUGH (Midi Through; instance $i will also receive other ports!)"
        echo "seq $src $RIG_THROUGH" >>"$CONNS"
      fi
    fi
  done
}

cmd_status() {
  echo "== backend: $(backend)   instances ($STATE)"
  if [ -f "$PIDS" ]; then
    while read -r i pid; do
      if alive "$pid"; then echo "  #$i pid $pid ${NAMES[$((i-1))]:-} source: ${PORTS[$((i-1))]:-?}"
      else echo "  #$i pid $pid DEAD"; fi
    done <"$PIDS"
  else echo "  (none)"; fi
  echo "== our connections"; sed 's/^/  /' "$CONNS" 2>/dev/null
  echo "== ALSA-seq (aconnect -l)"; aconnect -l | sed 's/^/  /'
  echo "== PipeWire: helm/improwizator ports (pw-link -o / -i)"
  { pw-link -o; pw-link -i; } 2>/dev/null | grep -i -E 'helm|improwizator' | sed 's/^/  /' || true
}

case "${1:-}" in
  up) cmd_up ;; down) cmd_down ;; status) cmd_status ;; connect) cmd_connect ;;
  *) echo "usage: $0 up|down|status|connect" >&2; exit 2 ;;
esac
