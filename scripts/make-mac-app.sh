#!/bin/sh
# Build Silverwing.app on a Mac. The icon is taken from your own ROM, so no
# game art comes with the project. Run: sh scripts/make-mac-app.sh
set -eu
cd "$(dirname "$0")/.."

rom=$(find . -maxdepth 1 -iname '*.nds' | head -n 1)
if [ -z "$rom" ]; then
    echo "Put your .nds file in $(pwd) first." >&2
    exit 1
fi
if ! command -v cargo >/dev/null && [ -f "$HOME/.cargo/env" ]; then
    . "$HOME/.cargo/env"
fi
if ! command -v cargo >/dev/null; then
    echo "Install Rust first: https://rust-lang.org/tools/install" >&2
    exit 1
fi

cargo build --release -p silverwing -p ds-tool

app=Silverwing.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/silverwing "$app/Contents/MacOS/silverwing"

icons=target/silverwing.iconset
target/release/ds-tool icon "$rom" "$icons"
iconutil -c icns "$icons" -o "$app/Contents/Resources/silverwing.icns"

cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Silverwing</string>
    <key>CFBundleIdentifier</key><string>com.silverwing.app</string>
    <key>CFBundleExecutable</key><string>silverwing</string>
    <key>CFBundleIconFile</key><string>silverwing</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>0.1.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

echo "Made $(pwd)/$app. Double click it to play."
echo "Keep it in this folder, next to your ROM. You can drag it to the Dock."
