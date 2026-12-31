cask "cabostty" do
  # CI updates these two lines after each release.
  version "0.2.2"
  sha256 "bb20eaf10e01d95ae02d18aa95e5fbd6ad8f87dfdb76d22c1d8cf7eada1d5f13"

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
