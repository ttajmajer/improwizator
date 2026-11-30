#!/usr/bin/env bash
# Assembles a release archive in dist/ from already built outputs:
#   linux:   target/release/app, target/bundled/*, target/lv2/improwizator.lv2  -> .tar.gz
#   windows: target/bundled/*                                                 -> .zip
#   macos:   target/bundled/* (universal)                                     -> .zip
#   scripts/package-release.sh linux|windows|macos
set -eu
cd "$(dirname "$0")/.."
os=${1:?usage: scripts/package-release.sh linux|windows|macos}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
case $os in
linux) arch=linux-x86_64 ;;
windows) arch=windows-x86_64 ;;
macos) arch=macos-universal ;;
*) echo "unknown os: $os" >&2; exit 1 ;;
esac
name=improwizator-$version-$arch
dir=dist/$name
rm -rf "$dir" && mkdir -p "$dir/plugins"
cp -R target/bundled/Improwizator.vst3 target/bundled/Improwizator.clap "$dir/plugins/"
cp LICENSE COMMERCIAL.md README.md README.pl.md "$dir/"

case $os in
linux)
    install -m755 target/release/app "$dir/improwizator"
    strip "$dir/improwizator" "$dir/plugins/Improwizator.clap" \
        "$dir/plugins/Improwizator.vst3/Contents/x86_64-linux/Improwizator.so"
    cp -R target/lv2/improwizator.lv2 "$dir/plugins/"
    strip "$dir/plugins/improwizator.lv2/improwizator.so"
    cat >"$dir/INSTALL.txt" <<EOF
Improwizator $version for Linux x86_64 (glibc 2.35+: Ubuntu 22.04, Debian 12, Fedora 36 or newer)

App:      ./improwizator          (needs ALSA; see README.md, "Connecting synths")
Plugins (per user, no sudo):
  mkdir -p ~/.vst3 ~/.clap ~/.lv2
  cp -r plugins/Improwizator.vst3 ~/.vst3/
  cp    plugins/Improwizator.clap ~/.clap/
  cp -r plugins/improwizator.lv2  ~/.lv2/
Then rescan plugins in your host. Uninstall: delete those three paths.
The plugins output MIDI only (Pad ch 1, Bass ch 2, Arp ch 3); see README.md, "Plugins".

PL: aplikacja ./improwizator; wtyczki skopiuj jak wyzej do ~/.vst3, ~/.clap, ~/.lv2 (bez sudo),
potem przeskanuj wtyczki w hoscie. Szczegoly: README.pl.md, rozdzial "Wtyczki".
EOF
    ;;
windows)
    cat >"$dir/INSTALL.txt" <<EOF
Improwizator $version plugins for Windows x86_64 (VST3, CLAP). The standalone app is Linux-only for now.

Copy (current user, no administrator rights):
  plugins\\Improwizator.vst3  ->  %LOCALAPPDATA%\\Programs\\Common\\VST3\\
  plugins\\Improwizator.clap  ->  %LOCALAPPDATA%\\Programs\\Common\\CLAP\\
or for all users (administrator):
  plugins\\Improwizator.vst3  ->  C:\\Program Files\\Common Files\\VST3\\
  plugins\\Improwizator.clap  ->  C:\\Program Files\\Common Files\\CLAP\\
Then rescan plugins in your host. Uninstall: delete the copied files.
The plugin outputs MIDI only (Pad ch 1, Bass ch 2, Arp ch 3): put it on a MIDI/instrument track and route
its MIDI output to your synths. See README.md, "Plugins".

PL: skopiuj wtyczki jak wyzej, przeskanuj wtyczki w hoscie. Szczegoly: README.pl.md, rozdzial "Wtyczki".
EOF
    sed -i 's/$/\r/' "$dir/INSTALL.txt"
    ;;
macos)
    cat >"$dir/INSTALL.txt" <<EOF
Improwizator $version plugins for macOS 11+ (universal: Apple Silicon and Intel; VST3, CLAP).
The standalone app is Linux-only for now.

Copy:
  plugins/Improwizator.vst3  ->  ~/Library/Audio/Plug-Ins/VST3/
  plugins/Improwizator.clap  ->  ~/Library/Audio/Plug-Ins/CLAP/
The plugins are not notarized by Apple. After copying, allow them once in Terminal:
  xattr -dr com.apple.quarantine ~/Library/Audio/Plug-Ins/VST3/Improwizator.vst3 ~/Library/Audio/Plug-Ins/CLAP/Improwizator.clap
Then rescan plugins in your host. Uninstall: delete the copied bundles.
The plugin outputs MIDI only (Pad ch 1, Bass ch 2, Arp ch 3); see README.md, "Plugins".

PL: skopiuj wtyczki jak wyzej, zdejmij kwarantanne poleceniem xattr, przeskanuj wtyczki w hoscie.
Szczegoly: README.pl.md, rozdzial "Wtyczki".
EOF
    ;;
esac

cd dist
case $os in
linux) tar czf "$name.tar.gz" "$name" && echo "dist/$name.tar.gz" ;;
windows) 7z a -tzip -bso0 "$name.zip" "$name" && echo "dist/$name.zip" ;;
macos) ditto -c -k --keepParent "$name" "$name.zip" && echo "dist/$name.zip" ;;
esac
