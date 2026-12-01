#!/bin/sh
# Compile l'app et l'installe dans ~/Applications/Jow Menus.app
set -e
cd "$(dirname "$0")"
cargo build --release
APP="$HOME/Applications/Jow Menus.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/jow-menus "$APP/Contents/MacOS/jow-menus"

# Icône : celle de l'app Jow sur l'App Store, téléchargée au besoin (icon/, hors du dépôt :
# c'est le logo de Jow), mise à la forme macOS. Sans réseau, l'app s'installe sans icône.
icon() {
  mkdir -p icon
  if [ ! -s icon/jow.png ]; then
    art=$(curl -fsS "https://itunes.apple.com/lookup?id=1301257625&country=fr" \
      | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["results"][0]["artworkUrl512"])') || return 1
    curl -fsS "$(echo "$art" | sed 's|512x512bb\.[a-z]*$|1024x1024bb.png|')" -o icon/jow.png || return 1
  fi
  swift tools/macos_icon.swift icon/jow.png icon/macos.png || return 1
  rm -rf icon/AppIcon.iconset && mkdir icon/AppIcon.iconset
  for s in 16 32 128 256 512; do
    sips -z $s $s icon/macos.png --out "icon/AppIcon.iconset/icon_${s}x${s}.png" >/dev/null
    sips -z $((s * 2)) $((s * 2)) icon/macos.png --out "icon/AppIcon.iconset/icon_${s}x${s}@2x.png" >/dev/null
  done
  iconutil -c icns icon/AppIcon.iconset -o "$APP/Contents/Resources/AppIcon.icns"
}
icon || echo "Icône non installée (pas de réseau ?), l'app reste utilisable."
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Jow Menus</string>
  <key>CFBundleDisplayName</key><string>Jow Menus</string>
  <key>CFBundleIdentifier</key><string>local.jow-menus</string>
  <key>CFBundleExecutable</key><string>jow-menus</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
codesign --force --sign - "$APP"
echo "Installée : $APP"
