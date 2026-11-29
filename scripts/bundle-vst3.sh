#!/usr/bin/env bash
# Builds the impro-vst3 plugin (release) and assembles the VST3 and CLAP bundles in target/bundled (no installation into ~/.vst3).
#   scripts/bundle-vst3.sh [cargo-features, e.g. stereo-out]
# VST3 bundle layout (Linux x86_64): Improwizator.vst3/Contents/x86_64-linux/Improwizator.so
set -eu
cd "$(dirname "$0")/.."
NAME=Improwizator
FEATURES=${1:-}
cargo build -p impro-vst3 --release ${FEATURES:+--features "$FEATURES"}
OUT=target/bundled
rm -rf "$OUT/$NAME.vst3" "$OUT/$NAME.clap"
mkdir -p "$OUT/$NAME.vst3/Contents/x86_64-linux"
cp target/release/libimpro_vst3.so "$OUT/$NAME.vst3/Contents/x86_64-linux/$NAME.so"
cp target/release/libimpro_vst3.so "$OUT/$NAME.clap"
echo "$OUT/$NAME.vst3"
echo "$OUT/$NAME.clap"
