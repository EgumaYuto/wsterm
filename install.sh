#!/bin/sh
# Install or update wsterm.app from the latest GitHub release.
#
#   curl -fsSL https://raw.githubusercontent.com/EgumaYuto/wsterm/main/install.sh | sh
#
# WSTERM_DIR: where to put wsterm.app. Defaults to /Applications, or ~/Applications if that is not writable.
set -eu

fail() {
  echo "error: $*" >&2
  exit 1
}

fetch() {
  curl -fsSL --proto '=https' --retry 2 "$@"
}

# Everything runs from main, so that a partly downloaded script does nothing.
main() {
  [ "$(uname -s)" = Darwin ] || fail "wsterm supports macOS only"

  dir=${WSTERM_DIR:-/Applications}
  if [ -z "${WSTERM_DIR:-}" ] && [ ! -w "$dir" ]; then dir=$HOME/Applications; fi
  mkdir -p "$dir"
  app=$dir/wsterm.app

  # Stage beside the destination, so that installing is a rename within one volume.
  tmp=$(mktemp -d "$dir/.wsterm-install.XXXXXX")
  trap 'rm -rf "$tmp"' EXIT
  trap 'exit 1' HUP INT TERM

  fetch https://api.github.com/repos/EgumaYuto/wsterm/releases/latest -o "$tmp/release.json"
  # macOS has no jq, but it can run JavaScript.
  # shellcheck disable=SC2016
  release=$(osascript -l JavaScript -e 'function run([path]) {
    const text = $.NSString.stringWithContentsOfFileEncodingError(path, $.NSUTF8StringEncoding, null).js;
    const release = JSON.parse(text);
    const asset = release.assets.find(a => a.name.endsWith("-macos-universal.zip"));
    return [release.tag_name, asset.browser_download_url, asset.digest].join(" ");
  }' "$tmp/release.json") || fail "could not read the latest release"
  # shellcheck disable=SC2086
  set -- $release
  [ $# -eq 3 ] || fail "unexpected release data"
  tag=$1 url=$2 digest=$3

  echo "Downloading wsterm $tag"
  fetch "$url" -o "$tmp/wsterm.zip"
  sum=$(shasum -a 256 "$tmp/wsterm.zip" | cut -d ' ' -f 1)
  [ "sha256:$sum" = "$digest" ] || fail "checksum mismatch"
  ditto -x -k "$tmp/wsterm.zip" "$tmp"
  codesign --verify --strict "$tmp/wsterm.app" || fail "invalid code signature"

  if [ -e "$app" ]; then mv "$app" "$tmp/old.app"; fi
  if ! mv "$tmp/wsterm.app" "$app"; then
    if [ -e "$tmp/old.app" ]; then mv "$tmp/old.app" "$app"; fi
    fail "could not install to $dir"
  fi
  echo "Installed $app"
  echo "Start it with: open \"$app\""
}

main
