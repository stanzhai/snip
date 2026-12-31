#!/usr/bin/env bash
# Bundles the release binary as Snip.app, which Finder opens directly, without a terminal window
# (a bare executable double-clicked in Finder is run by Terminal, which stays open).
#
#   scripts/bundle-macos.sh                # target/release/snip  →  target/release/Snip.app
#   scripts/bundle-macos.sh path/to/snip out/
#
# The ffmpeg and ffprobe on PATH are copied into the bundle's Resources, where the app looks for
# them before PATH, and the repository's icon.png (if any) becomes the app's icon. Run from the
# repository root. Open the result with `open target/release/Snip.app`.
set -euo pipefail

bin="${1:-target/release/snip}"
out="${2:-target/release}"
app="$out/Snip.app"
version="${SNIP_VERSION:-0.0.0-dev}"
root_dir="$(cd "$(dirname "$0")/.." && pwd)"
contents="$app/Contents"

[[ -x "$bin" ]] || { echo "no executable at $bin (build with: cargo build --release -p snip)" >&2; exit 1; }
rm -rf "$app"
mkdir -p "$contents/MacOS" "$contents/Resources"
cp "$bin" "$contents/MacOS/snip"

# SNIP_BUNDLE_NO_FF=1 leaves Resources alone (the release workflow puts its own FFmpeg build there).
for tool in ffmpeg ffprobe; do
  if [[ "${SNIP_BUNDLE_NO_FF:-}" == 1 ]]; then
    break
  elif path="$(command -v "$tool" 2>/dev/null)"; then
    cp "$path" "$contents/Resources/$tool"
  else
    echo "note: $tool not on PATH; the app will need it (Settings → Custom FFmpeg directory)" >&2
  fi
done

# The app icon: the repository's icon.png (1024 px) as an .icns, when there is one.
icon_key=""
if [[ -f "$root_dir/icon.png" ]]; then
  root="$(mktemp -d)"
  iconset="$root/snip.iconset"
  mkdir -p "$iconset"
  for size in 16 32 128 256 512; do
    sips -z "$size" "$size" "$root_dir/icon.png" --out "$iconset/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -z "$double" "$double" "$root_dir/icon.png" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
  done
  iconutil -c icns "$iconset" -o "$contents/Resources/snip.icns"
  rm -rf "$root"
  icon_key="  <key>CFBundleIconFile</key><string>snip</string>"
fi

cat > "$contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleExecutable</key><string>snip</string>
  <key>CFBundleIdentifier</key><string>app.snip.lossless</string>
$icon_key
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>Snip</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict>
</plist>
EOF

# An arm64 Mac refuses to run an app whose signature does not cover what is in it; moving
# FFmpeg in below invalidates the executable's own ad-hoc signature, so sign the whole bundle.
if command -v codesign >/dev/null; then codesign --force --deep --sign - "$app"; fi

echo "$app"
