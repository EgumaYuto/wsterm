cask "cabostty" do
  # CI updates these two lines after each release.
  version "0.2.0"
  sha256 "7acb0d9284a66e5d49003203e6139185de721245b623482316598284de67dd41"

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
