cask "cabostty" do
  # CI updates these two lines after each release.
  version "0.1.11"
  sha256 "9bdd327714f64d6f6399352bca6f9530b4cca7edab642749ee7a0c659d2c4ece"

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
