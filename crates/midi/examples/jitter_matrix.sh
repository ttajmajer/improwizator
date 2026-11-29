#!/usr/bin/env bash
# Sender/receiver/load/RT matrix for jitter_probe.
# Usage: jitter_matrix.sh [extra jitter_probe args...]   (PipeWire quantum is left as it is)
set -u
probe="$(dirname "$0")/../../../target/release/examples/jitter_probe"

run() {
  echo "--- uptime: $(uptime)"
  "$probe" "$@"
}

for recv in kernel alsa pw; do
  run --recv "$recv" --send midir --label "$recv idle midir" "$@"
  run --recv "$recv" --send queue --label "$recv idle queue" "$@"
  run --recv "$recv" --send midir --load 16 --label "$recv load16 midir" "$@"
  run --recv "$recv" --send midir --load 16 --rt fifo:10 --label "$recv load16 midir fifo" "$@"
  run --recv "$recv" --send midir --load 16 --rt rtkit:10 --label "$recv load16 midir rtkit" "$@"
  run --recv "$recv" --send queue --load 16 --label "$recv load16 queue" "$@"
  run --recv "$recv" --send queue --load 16 --rt rtkit:10 --label "$recv load16 queue rtkit" "$@"
done
