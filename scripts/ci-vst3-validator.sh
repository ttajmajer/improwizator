#!/usr/bin/env bash
# Builds the Steinberg VST3 validator (SDK tag $VST3SDK_TAG) in target/vst3sdk and runs it on a bundle.
#   scripts/ci-vst3-validator.sh <path/to/Plugin.vst3>
set -eu
bundle=${1:?usage: scripts/ci-vst3-validator.sh <bundle.vst3>}
tag=${VST3SDK_TAG:-v3.8.1_build_84}
root=target/vst3sdk
if [ ! -d "$root/src" ]; then
    git clone -q --depth 1 --branch "$tag" --recurse-submodules --shallow-submodules \
        https://github.com/steinbergmedia/vst3sdk.git "$root/src"
fi
cmake -S "$root/src" -B "$root/build" -DCMAKE_BUILD_TYPE=Release -DSMTG_ENABLE_VSTGUI_SUPPORT=OFF >/dev/null
cmake --build "$root/build" --config Release --target validator -j 4 >/dev/null
validator=$(find "$root/build/bin" -type f \( -name validator -o -name validator.exe \) | head -1)
log=$(mktemp)
"$validator" -e "$bundle" | tee "$log" | tail -5
grep -q ' 0 tests failed' "$log"
