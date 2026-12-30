cask "wsterm" do
  # CI updates these two lines after each release.
  version "0.1.6"
  sha256 "dec82ad1b2bad42ef9fe7e19968da76404da03b0e1ee0dc8e9f23c0e2ddc2cb3"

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
