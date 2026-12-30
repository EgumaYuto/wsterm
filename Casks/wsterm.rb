cask "wsterm" do
  # CI updates these two lines after each release.
  version "0.1.8"
  sha256 "840fd0dbcf4073a839bcd3f8405a311780eb3bc9dfcf0fe2bd36f451b72a2691"

  url "https://github.com/EgumaYuto/wsterm/releases/download/v#{version}/wsterm-#{version}-macos-universal.zip"
  name "wsterm"
  desc "Terminal for working alongside Claude Code"
  homepage "https://github.com/EgumaYuto/wsterm"

  auto_updates true
  depends_on :macos

  app "wsterm.app"

  # The app is not notarized, so macOS would refuse to open a quarantined copy.
  postflight_steps do
    run "/usr/bin/xattr", args: ["-dr", "com.apple.quarantine", "{{appdir}}/wsterm.app"]
  end

  zap trash: [
    "~/.config/wsterm",
    "~/Library/Application Support/wsterm",
  ]
end
