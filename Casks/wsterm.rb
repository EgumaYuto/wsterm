cask "wsterm" do
  # CI updates these two lines after each release.
  version "0.1.2"
  sha256 "44081ea076f578cdc32406a9dda7e6a9bed71a0d67f2d077bac7fa22509acc07"

  url "https://github.com/EgumaYuto/wsterm/releases/download/v#{version}/wsterm-#{version}-macos-universal.zip"
  name "wsterm"
  desc "Terminal for working alongside Claude Code"
  homepage "https://github.com/EgumaYuto/wsterm"

  auto_updates true
  depends_on macos: :big_sur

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
