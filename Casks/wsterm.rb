cask "wsterm" do
  # CI updates these two lines after each release.
  version "0.1.9"
  sha256 "df45f248881533b10b7dba7d0ff1c8df31e0e3e9f3a5c76be2435d3d547dae68"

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
