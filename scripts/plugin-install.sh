#!/usr/bin/env bash
# Builds the Improwizator plugins (release) and installs them for the current user, no sudo:
#   LV2  -> ${LV2_DIR:-~/.lv2}/improwizator.lv2/
#   VST3 -> ${VST3_DIR:-~/.vst3}/<name>.vst3   (whatever scripts/bundle-vst3.sh produces)
#   CLAP -> ${CLAP_DIR:-~/.clap}/<name>.clap
# Safe to run again: each bundle is replaced as a whole.
#   scripts/plugin-install.sh
set -euo pipefail
cd "$(dirname "$0")/.."

LV2_DIR=${LV2_DIR:-$HOME/.lv2}
VST3_DIR=${VST3_DIR:-$HOME/.vst3}
CLAP_DIR=${CLAP_DIR:-$HOME/.clap}

# Replaces $2/<basename of $1> with a copy of $1, never leaving a half-written bundle behind.
install_bundle() {
    local src=$1 dest_dir=$2
    local name tmp
    name=$(basename "$src")
    mkdir -p "$dest_dir"
    tmp=$(mktemp -d "$dest_dir/.install.XXXXXX")
    cp -r "$src" "$tmp/$name"
    rm -rf "${dest_dir:?}/$name"
    mv "$tmp/$name" "$dest_dir/$name"
    rmdir "$tmp"
    echo "installed: $dest_dir/$name"
}

target=$(cargo metadata --format-version 1 --no-deps | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')

crates/lv2/bundle.sh --release "$target/lv2"
install_bundle "$target/lv2/improwizator.lv2" "$LV2_DIR"

vst3_out=$(scripts/bundle-vst3.sh)
vst3_bundles=$(printf '%s\n' "$vst3_out" | grep '\.vst3$' || true)
if [ -z "$vst3_bundles" ]; then
    echo "plugin-install: scripts/bundle-vst3.sh produced no .vst3 bundle" >&2
    exit 1
fi
while IFS= read -r bundle; do
    install_bundle "$bundle" "$VST3_DIR"
done <<< "$vst3_bundles"

while IFS= read -r clap; do
    [ -n "$clap" ] && install_bundle "$clap" "$CLAP_DIR"
done <<< "$(printf '%s\n' "$vst3_out" | grep '\.clap$' || true)"
