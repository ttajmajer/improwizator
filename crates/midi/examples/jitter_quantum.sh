#!/usr/bin/env bash
# Quantum sweep for jitter_probe.
# Usage: jitter_quantum.sh "1024 512 256 128 64" [extra jitter_probe args...]
# Forces the PipeWire quantum for each value and ALWAYS restores clock.force-quantum 0 on exit.
set -u
quanta=${1:-"1024 512 256 128 64"}
shift || true
probe="$(dirname "$0")/../../../target/release/examples/jitter_probe"

restore() {
  pw-metadata -n settings 0 clock.force-quantum 0 >/dev/null
  echo "restored: $(pw-metadata -n settings 0 clock.force-quantum | grep -o "force-quantum' value:'[0-9]*'")"
}
trap restore EXIT INT TERM

for q in $quanta; do
  pw-metadata -n settings 0 clock.force-quantum "$q" >/dev/null
  sleep 1
  for send in midir queue; do
    echo "--- quantum $q, uptime: $(uptime)"
    "$probe" --send "$send" --recv pw --label "q$q" "$@"
  done
done
