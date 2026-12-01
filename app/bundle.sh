#!/bin/sh
# Compile l'app et l'installe dans ~/Applications/Jow Menus.app
set -e
cd "$(dirname "$0")"
cargo build --release
APP="$HOME/Applications/Jow Menus.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS"
cp target/release/jow-menus "$APP/Contents/MacOS/jow-menus"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Jow Menus</string>
  <key>CFBundleDisplayName</key><string>Jow Menus</string>
  <key>CFBundleIdentifier</key><string>local.jow-menus</string>
  <key>CFBundleExecutable</key><string>jow-menus</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
codesign --force --sign - "$APP"
echo "Installée : $APP"
