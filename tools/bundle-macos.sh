#!/usr/bin/env bash
# Build Thumpp.app, the stand-alone amp as a macOS app bundle, so it opens
# from Finder and the Dock and macOS asks for permission to use your audio
# interface's input (it can't hear your bass without it).
#
#   tools/bundle-macos.sh              -> target/bundle/Thumpp.app
#   tools/bundle-macos.sh --install    also copy it to ~/Applications
set -euo pipefail
cd "$(dirname "$0")/.."
[ "$(uname -s)" = Darwin ] || { echo "macOS only" >&2; exit 1; }

INSTALL=0
for a in "$@"; do
  case "$a" in
    --install) INSTALL=1 ;;
    *) echo "unknown option: $a" >&2; exit 2 ;;
  esac
done

cargo build --release --bin thumpp
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

APP=target/bundle/Thumpp.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/thumpp "$APP/Contents/MacOS/Thumpp"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleDevelopmentRegion</key><string>English</string>
  <key>CFBundleExecutable</key><string>Thumpp</string>
  <key>CFBundleIdentifier</key><string>audio.thumpp.bass-amp.app</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>Thumpp</string>
  <key>CFBundleDisplayName</key><string>Thumpp</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>Thumpp plays your bass through its amp, so it needs your audio interface's input.</string>
</dict></plist>
PLIST
printf 'APPL????' > "$APP/Contents/PkgInfo"
# ad-hoc signature so a local build opens
codesign --force --sign - "$APP" >/dev/null 2>&1 || true
echo "built $APP"

if [ "$INSTALL" = 1 ]; then
  mkdir -p "$HOME/Applications"
  rm -rf "$HOME/Applications/Thumpp.app"
  cp -R "$APP" "$HOME/Applications/"
  echo "installed ~/Applications/Thumpp.app"
fi
