#!/usr/bin/env bash
# Makes "dist/Silka Studio.app" for this Mac, with the players inside, so that
# Preview and Build work without a download.
#
#   scripts/build-runtimes.sh      once, or when crates/runtime changed
#   scripts/build-studio-app.sh
#
# The application gets an ad hoc signature: it opens on this Mac, but another
# Mac warns about it until it is signed with a Developer ID.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
cd "$REPO"
[ "$(uname -s)" = Darwin ] || { echo "error: this script needs a Mac" >&2; exit 1; }
[ -f runtimes/SHA256SUMS ] || { echo "error: run scripts/build-runtimes.sh first" >&2; exit 1; }
(cd runtimes && shasum -a 256 --check --quiet SHA256SUMS)

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
export MACOSX_DEPLOYMENT_TARGET=11.0
cargo build --release -p silka-studio

BUILT="$(mktemp -d "${TMPDIR:-/tmp}/silka-studio-app.XXXXXX")/Silka Studio.app"
mkdir -p "$BUILT/Contents/MacOS" "$BUILT/Contents/Resources"
cp "${CARGO_TARGET_DIR:-target}/release/silka-studio" "$BUILT/Contents/MacOS/silka-studio"
cp -R runtimes "$BUILT/Contents/Resources/runtimes"
cp packaging/icons/AppIcon.icns "$BUILT/Contents/Resources/AppIcon.icns"
cp LICENSE-MIT LICENSE-APACHE "$BUILT/Contents/Resources/"
cat > "$BUILT/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Silka Studio</string>
  <key>CFBundleDisplayName</key><string>Silka Studio</string>
  <key>CFBundleIdentifier</key><string>dev.silka.studio</string>
  <key>CFBundleExecutable</key><string>silka-studio</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
codesign --force --deep --sign - "$BUILT"
codesign --verify --deep --strict "$BUILT"

# The new one is complete before the old one moves out of the way. The old one
# is kept, because it may still be running.
mkdir -p dist
if [ -e "dist/Silka Studio.app" ]; then
  mv "dist/Silka Studio.app" "$(dirname "$BUILT")/previous.app"
fi
mv "$BUILT" "dist/Silka Studio.app"
echo "dist/Silka Studio.app"
