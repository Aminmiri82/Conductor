#!/usr/bin/env bash
set -euo pipefail
binary=${1:-native/target/release/conductor}
out=${2:-native/target/packages}
version=$(node -p "require('./package.json').version")
base="Conductor_${version}_amd64"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
app="$stage/Conductor.AppDir"
mkdir -p "$out" "$app/usr/bin" "$app/usr/share/applications"
install -m 755 "$binary" "$app/usr/bin/conductor"
install -Dm644 native/icons/release/128x128.png "$app/usr/share/icons/hicolor/128x128/apps/conductor.png"
cat > "$app/usr/share/applications/conductor.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Conductor
Comment=Desktop API client
Icon=conductor
Exec=conductor
Categories=Development;Network;
Terminal=false
DESKTOP
mkdir "$app/DEBIAN"
cat > "$app/DEBIAN/control" <<CONTROL
Package: conductor
Version: $version
Architecture: amd64
Maintainer: Yara Miri <noreply@github.com>
Depends: libc6 (>= 2.35), libgcc-s1, libstdc++6, libfontconfig1, libxkbcommon0, libxkbcommon-x11-0, libxcb1, libx11-xcb1, libwayland-client0, libvulkan1
Recommends: policykit-1
Description: A lightweight, fast desktop API client
CONTROL
dpkg-deb --root-owner-group --build "$app" "$out/$base.deb"
rm "$app/DEBIAN/control"
rmdir "$app/DEBIAN"
ln -s usr/bin/conductor "$app/AppRun"
ln -s usr/share/icons/hicolor/128x128/apps/conductor.png "$app/conductor.png"
ln -s usr/share/applications/conductor.desktop "$app/conductor.desktop"

# Pin the runtime too. Without --runtime-file appimagetool fetches a moving build.
curl -fLsS --retry 3 https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage -o "$stage/appimagetool"
curl -fLsS --retry 3 https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64 -o "$stage/runtime"
echo "ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0  $stage/appimagetool" | sha256sum --check
echo "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d  $stage/runtime" | sha256sum --check
chmod +x "$stage/appimagetool"
ARCH=x86_64 "$stage/appimagetool" --appimage-extract-and-run --runtime-file "$stage/runtime" "$app" "$out/$base.AppImage"
