#!/bin/bash
# Regenerate assets/icon.png and assets/icon.icns from assets/icon.svg.
set -euo pipefail
cd "$(dirname "$0")/../assets"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
set="$tmp/icon.iconset"
mkdir "$set"
sips -s format png icon.svg --out "$tmp/icon.png" > /dev/null
for size in 16 32 128 256 512; do
  sips -z $size $size "$tmp/icon.png" --out "$set/icon_${size}x${size}.png" > /dev/null
  sips -z $((size * 2)) $((size * 2)) "$tmp/icon.png" --out "$set/icon_${size}x${size}@2x.png" > /dev/null
done
iconutil -c icns "$set" -o icon.icns
cp "$set/icon_512x512.png" icon.png
