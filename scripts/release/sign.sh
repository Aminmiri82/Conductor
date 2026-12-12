#!/usr/bin/env bash
# Sign only the four known installer types in the final, isolated release job.
# The historical Actions secret contains a base64-encoded Minisign key file.
set -euo pipefail
umask 077
dir=$1
version=$(node -p "require('./package.json').version")
keydir=$(mktemp -d)
trap 'rm -rf "$keydir"' EXIT
printf %s "$TAURI_SIGNING_PRIVATE_KEY" | tr -d '[:space:]' | openssl base64 -d -A > "$keydir/signing.key"
unset TAURI_SIGNING_PRIVATE_KEY
sign() {
  local asset="$dir/Conductor_${version}_$1" platform="$2" comment
  comment=$(printf 'timestamp:%s\tfile:%s\tversion:%s\tplatform:%s' "$(date +%s)" "${asset##*/}" "$version" "$platform")
  printf '\n' | minisign -S -s "$keydir/signing.key" -m "$asset" -t "$comment" -x "$keydir/signature"
  minisign -V -p native/updater.pub -m "$asset" -x "$keydir/signature"
  openssl base64 -A -in "$keydir/signature" > "$asset.sig"
}
sign aarch64.app.tar.gz darwin-aarch64-app
sign x64-setup.exe windows-x86_64-nsis
sign amd64.AppImage linux-x86_64-appimage
sign amd64.deb linux-x86_64-deb
