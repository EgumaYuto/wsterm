cask "cabostty" do
  # CI updates these two lines after each release.
  version "0.3.0"
  sha256 "f129399cea8d7c8502a14af791752ddd91425834b55f1386ae93e8d4c6ea9676"

  url "https://github.com/cabostty/cabostty/releases/download/v#{version}/cabostty-#{version}-macos-universal.zip"
  name "cabostty"
  desc "Terminal for working alongside Claude Code"
  homepage "https://github.com/cabostty/cabostty"

  auto_updates true
  depends_on :macos

  app "cabostty.app"

  # The app is not notarized, so macOS would refuse to open a quarantined copy.
  postflight_steps do
    run "/usr/bin/xattr", args: ["-dr", "com.apple.quarantine", "{{appdir}}/cabostty.app"]
  end

  zap trash: [
    "~/.config/cabostty",
    "~/Library/Application Support/cabostty",
  ]
end
