#!/usr/bin/env bash
# Package the release executable into a disk image and an update archive.
set -euo pipefail
binary=${1:-native/target/release/conductor}
out=${2:-native/target/packages}
version=$(node -p "require('./package.json').version")
base="Conductor_${version}_aarch64"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
app="$stage/Conductor.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$out"
install -m 755 "$binary" "$app/Contents/MacOS/conductor"
cp native/icons/release/icon.icns "$app/Contents/Resources/"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Conductor</string>
  <key>CFBundleDisplayName</key><string>Conductor</string>
  <key>CFBundleIdentifier</key><string>com.yaramiri.conductor</string>
  <key>CFBundleExecutable</key><string>conductor</string>
  <key>CFBundleIconFile</key><string>icon.icns</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
COPYFILE_DISABLE=1 tar -czf "$out/$base.app.tar.gz" -C "$stage" Conductor.app
ln -s /Applications "$stage/Applications"
hdiutil create -quiet -ov -volname Conductor -srcfolder "$stage" -format UDZO "$out/$base.dmg"
