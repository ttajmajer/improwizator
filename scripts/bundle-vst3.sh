#!/usr/bin/env bash
# Builds the impro-vst3 plugin (release) and assembles the VST3 and CLAP bundles in target/bundled
# (no installation). Works on Linux, Windows (Git Bash / MSYS) and macOS.
#   scripts/bundle-vst3.sh [cargo-features, e.g. stereo-out]
# On macOS, UNIVERSAL=1 builds an x86_64 + arm64 universal binary (both rustup targets needed).
# Layouts:
#   Linux    Improwizator.vst3/Contents/x86_64-linux/Improwizator.so    Improwizator.clap (file)
#   Windows  Improwizator.vst3/Contents/x86_64-win/Improwizator.vst3    Improwizator.clap (file)
#   macOS    Improwizator.vst3/Contents/MacOS/Improwizator (+Info.plist) Improwizator.clap (bundle)
set -eu
cd "$(dirname "$0")/.."
NAME=Improwizator
FEATURES=${1:-}
OUT=target/bundled
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

build() { cargo build -p impro-vst3 --release ${FEATURES:+--features "$FEATURES"} "$@"; }

mac_bundle() { # mac_bundle <dir> <binary> <id suffix>
    mkdir -p "$1/Contents/MacOS"
    cp "$2" "$1/Contents/MacOS/$NAME"
    printf 'BNDL????' >"$1/Contents/PkgInfo"
    cat >"$1/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>English</string>
  <key>CFBundleExecutable</key><string>$NAME</string>
  <key>CFBundleIdentifier</key><string>org.improwizator.$3</string>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundlePackageType</key><string>BNDL</string>
  <key>CFBundleSignature</key><string>????</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
</dict>
</plist>
EOF
    # Ad-hoc signature: required for any code to load on Apple Silicon. Not notarized.
    codesign --force --sign - "$1"
}

rm -rf "$OUT/$NAME.vst3" "$OUT/$NAME.clap"
mkdir -p "$OUT"
case "$(uname -s)" in
Linux)
    build
    mkdir -p "$OUT/$NAME.vst3/Contents/x86_64-linux"
    cp target/release/libimpro_vst3.so "$OUT/$NAME.vst3/Contents/x86_64-linux/$NAME.so"
    cp target/release/libimpro_vst3.so "$OUT/$NAME.clap"
    ;;
MINGW* | MSYS* | CYGWIN*)
    build
    mkdir -p "$OUT/$NAME.vst3/Contents/x86_64-win"
    cp target/release/impro_vst3.dll "$OUT/$NAME.vst3/Contents/x86_64-win/$NAME.vst3"
    cp target/release/impro_vst3.dll "$OUT/$NAME.clap"
    ;;
Darwin)
    if [ "${UNIVERSAL:-0}" = 1 ]; then
        build --target x86_64-apple-darwin
        build --target aarch64-apple-darwin
        lib=target/libimpro_vst3-universal.dylib
        lipo -create -output "$lib" \
            target/x86_64-apple-darwin/release/libimpro_vst3.dylib \
            target/aarch64-apple-darwin/release/libimpro_vst3.dylib
    else
        build
        lib=target/release/libimpro_vst3.dylib
    fi
    mac_bundle "$OUT/$NAME.vst3" "$lib" vst3
    mac_bundle "$OUT/$NAME.clap" "$lib" clap
    ;;
*)
    echo "bundle-vst3: unsupported OS $(uname -s)" >&2
    exit 1
    ;;
esac
echo "$OUT/$NAME.vst3"
echo "$OUT/$NAME.clap"
