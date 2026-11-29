#!/bin/sh
# Build the Improwizator LV2 plugin and assemble the bundle (no installation).
#   crates/lv2/bundle.sh [--release] [OUT_DIR]
# The bundle is OUT_DIR/improwizator.lv2 (default: target/lv2); the Turtle files are generated
# from the parameter table by the gen-ttl binary.
# Try it: LV2_PATH="<OUT_DIR>" jalv -n urn:improwizator:plugin
set -eu

here=$(cd "$(dirname "$0")" && pwd)
caller=$(pwd)
profile=debug
flag=
if [ "${1:-}" = "--release" ]; then
    profile=release
    flag=--release
    shift
fi

cd "$here"
cargo build -p impro-lv2 $flag
target=$(cargo metadata --format-version 1 --no-deps | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
out=${1:-$target/lv2}
case $out in /*) ;; *) out=$caller/$out ;; esac
bundle=$out/improwizator.lv2
mkdir -p "$bundle"
"$target/$profile/gen-ttl" "$bundle"
cp "$target/$profile/libimpro_lv2.so" "$bundle/improwizator.so"
echo "bundle: $bundle (use LV2_PATH=$out)"
