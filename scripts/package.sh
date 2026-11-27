#!/usr/bin/env bash
# Packs release binaries for one target into dist/.
# usage: scripts/package.sh <target-triple>
set -euo pipefail

target="${1:?usage: scripts/package.sh <target-triple>}"
root="$(cd "$(dirname "$0")/.." && pwd)"
version="$(cargo metadata --no-deps --format-version 1 --manifest-path "$root/Cargo.toml" |
  python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"] == "monochrome"))')"
bin="$root/target/$target/release"
name="monochrome-$version-$target"
stage="$root/dist/$name"
icon="$root/crates/ui/assets/app/monochrome.png"

rm -rf "$stage"
mkdir -p "$stage"
cp "$root/LICENSE" "$root/README.md" "$root/CHANGELOG.md" "$stage/"

case "$target" in
*-apple-darwin)
  app="$stage/Monochrome.app"
  mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
  cp "$bin/monochrome" "$app/Contents/MacOS/monochrome"
  cp "$bin/mono-sync" "$stage/mono-sync"
  iconset="$(mktemp -d)/monochrome.iconset"
  mkdir -p "$iconset"
  for size in 16 32 64 128 256; do
    sips -z "$size" "$size" "$icon" --out "$iconset/icon_${size}x${size}.png" >/dev/null
  done
  for size in 16 32 64 128; do
    cp "$iconset/icon_$((size * 2))x$((size * 2)).png" "$iconset/icon_${size}x${size}@2x.png"
  done
  iconutil -c icns "$iconset" -o "$app/Contents/Resources/monochrome.icns"
  cat >"$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Monochrome</string>
  <key>CFBundleDisplayName</key><string>Monochrome</string>
  <key>CFBundleIdentifier</key><string>io.github.igortarasuk.monochrome</string>
  <key>CFBundleExecutable</key><string>monochrome</string>
  <key>CFBundleIconFile</key><string>monochrome</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
</dict>
</plist>
PLIST
  codesign --force --deep --sign - "$app"
  ;;
*-linux-*)
  cp "$bin/monochrome" "$bin/mono-sync" "$stage/"
  strip --strip-debug "$stage/monochrome" "$stage/mono-sync"
  cp "$icon" "$stage/monochrome.png"
  cat >"$stage/monochrome.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Monochrome
Comment=Workspace for Claude Code agents and git repositories
Exec=monochrome %F
Icon=monochrome
Terminal=false
Categories=Development;
DESKTOP
  ;;
*)
  echo "unsupported target: $target" >&2
  exit 1
  ;;
esac

cd "$root/dist"
tar -czf "$name.tar.gz" "$name"
shasum -a 256 "$name.tar.gz" >"$name.tar.gz.sha256"
rm -rf "$stage"
echo "$root/dist/$name.tar.gz"
