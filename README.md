<img src="assets/icon.png" width="128" alt="">

# cabostty

A macOS terminal for working alongside Claude Code.

![The sidebar lists tabs, one of them in a section, and three running Claude Code agents with their status. One agent needs an answer, a click on it shows its question, and it goes back to work once answered.](docs/media/agents.en.webp)

cabostty (kah-BOSS-tee) is named after kabosu, a green Japanese citrus, and tty.

See [docs/usage.md](docs/usage.md) ([日本語](docs/usage.ja.md)) for a full guide.

## Install

cabostty runs on macOS 11 or later, on Apple silicon and Intel.

With [Homebrew](https://brew.sh/):

```sh
brew tap cabostty/cabostty https://github.com/cabostty/cabostty
brew install --cask cabostty/cabostty/cabostty
open -a cabostty
```

Or in a Brewfile:

```ruby
tap "cabostty/cabostty", "https://github.com/cabostty/cabostty"
cask "cabostty/cabostty/cabostty", trusted: true
```

Without Homebrew:

```sh
curl -fsSL https://raw.githubusercontent.com/cabostty/cabostty/main/install.sh | sh
open -a cabostty
```

The [script](install.sh) downloads the latest release, checks its checksum and signature, and puts `cabostty.app` in `/Applications` (or `~/Applications` if that is not writable). Run it again to update by hand. To install somewhere else, set `CABOSTTY_DIR`:

```sh
curl -fsSL https://raw.githubusercontent.com/cabostty/cabostty/main/install.sh | CABOSTTY_DIR="$HOME/Apps" sh
```

You can also download the zip from [releases](https://github.com/cabostty/cabostty/releases). The app is not notarized, so macOS blocks a copy downloaded with a browser until you allow it in System Settings > Privacy & Security.

### Upgrading from wsterm

cabostty was called wsterm before 0.2.0. wsterm does not update itself across the rename, so quit it and install cabostty as above. The first launch copies your settings and tabs. Then remove the old app:

```sh
brew uninstall --cask egumayuto/wsterm/wsterm
brew untap egumayuto/wsterm
```

### Uninstall

With Homebrew, `--zap` also removes the saved state and configuration:

```sh
brew uninstall --cask --zap cabostty/cabostty/cabostty
brew untap cabostty/cabostty
```

Otherwise, quit cabostty, then remove the app, its saved state and its configuration. `~/.cabostty/ws` may contain your own files, so check it before you delete it.

```sh
rm -r /Applications/cabostty.app
rm -r ~/Library/Application\ Support/cabostty ~/.config/cabostty
```

### Build from source

With [mise](https://mise.jdx.dev/) installed:

```sh
git clone https://github.com/cabostty/cabostty
cd cabostty
mise install
mise exec -- cargo run --release
```

## Features

- **[Automatic tabs](docs/usage.md#tabs-panes-and-agents)**: shells are grouped into tabs named after the Git repository and branch, and the sidebar lists every running Claude Code.
- **[Restoring](docs/usage.md#restoring-your-tabs)**: your tabs, panes and running Claude Code sessions come back at the next launch.
- **[Updates](docs/usage.md#updates)**: new versions are downloaded in the background and installed when you quit.
- **[Settings](docs/usage.md#settings)**: themes, fonts, layout and language, in a window or in a configuration file.
- **Keyboard shortcuts** for [opening](docs/usage.md#opening-terminals), [renaming](docs/usage.md#names), [switching](docs/usage.md#switching) and [closing](docs/usage.md#closing) tabs and panes, and for [the terminal](docs/usage.md#the-terminal).

## Development

See [docs/development.md](docs/development.md).

## License

[MIT](LICENSE). The licenses of the libraries that cabostty uses are in
`cabostty.app/Contents/Resources/licenses`.
