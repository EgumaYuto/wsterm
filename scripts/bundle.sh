#!/bin/bash
# Build dist/cabostty.app and a zip of it.
# TARGETS: space-separated Rust targets, merged into one universal binary.
set -euo pipefail
cd "$(dirname "$0")/.."

export MACOSX_DEPLOYMENT_TARGET=11.0
read -ra targets <<< "${TARGETS:-$(rustc -vV | sed -n 's/^host: //p')}"
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
app=dist/cabostty.app

binaries=()
for target in "${targets[@]}"; do
  cargo build --release --locked --target "$target" --target-dir target
  binaries+=("target/$target/release/cabostty")
done

rm -rf "$app"
rm -f dist/cabostty-*.zip
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp assets/icon.icns "$app/Contents/Resources/icon.icns"

licenses="$app/Contents/Resources/licenses"
mkdir "$licenses"
cp LICENSE "$licenses/cabostty.txt"
cp "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html" "$licenses/rust-standard-library.html"
scripts/licenses.py "$licenses/libraries.txt" "${targets[@]}"

lipo -create "${binaries[@]}" -output "$app/Contents/MacOS/cabostty"

# Programs run inside the terminal ask for permissions in the app's name,
# so the usage descriptions are needed even though cabostty itself uses none.
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>io.github.cabostty</string>
  <key>CFBundleName</key><string>cabostty</string>
  <key>CFBundleExecutable</key><string>cabostty</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>A program running in cabostty wants to use the microphone.</string>
  <key>NSAppleEventsUsageDescription</key><string>A program running in cabostty wants to control another app.</string>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"

# Ad-hoc signature: Apple silicon refuses to run unsigned code.
codesign --force --sign - "$app"
codesign --verify --strict "$app"

suffix=${targets[0]%%-*}
if [[ ${#targets[@]} -gt 1 ]]; then suffix=universal; fi
zip="dist/cabostty-$version-macos-$suffix.zip"
ditto -c -k --keepParent "$app" "$zip"
echo "$zip"
