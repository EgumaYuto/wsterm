<img src="assets/icon.png" width="128" alt="">

# wsterm

A macOS terminal for working alongside Claude Code.

See the [website](https://wsterm-ubzewn.amplify.app) for an overview, and [docs/usage.md](docs/usage.md) ([日本語](docs/usage.ja.md)) for a full guide.

## Install

wsterm runs on macOS 11 or later, on Apple silicon and Intel.

With [Homebrew](https://brew.sh/):

```sh
brew tap EgumaYuto/wsterm https://github.com/EgumaYuto/wsterm
brew install --cask egumayuto/wsterm/wsterm
open -a wsterm
```

Or in a Brewfile:

```ruby
tap "egumayuto/wsterm", "https://github.com/EgumaYuto/wsterm"
cask "egumayuto/wsterm/wsterm", trusted: true
```

Without Homebrew:

```sh
curl -fsSL https://raw.githubusercontent.com/EgumaYuto/wsterm/main/install.sh | sh
open -a wsterm
```

The [script](install.sh) downloads the latest release, checks its checksum and signature, and puts `wsterm.app` in `/Applications` (or `~/Applications` if that is not writable). Run it again to update by hand. To install somewhere else, set `WSTERM_DIR`:

```sh
curl -fsSL https://raw.githubusercontent.com/EgumaYuto/wsterm/main/install.sh | WSTERM_DIR="$HOME/Apps" sh
```

You can also download the zip from [releases](https://github.com/EgumaYuto/wsterm/releases). The app is not notarized, so macOS blocks a copy downloaded with a browser until you allow it in System Settings > Privacy & Security.

### Uninstall

With Homebrew, `--zap` also removes the saved state and configuration:

```sh
brew uninstall --cask --zap egumayuto/wsterm/wsterm
brew untap egumayuto/wsterm
```

Otherwise, quit wsterm, then remove the app, its saved state and its configuration. `~/.wsterm/ws` may contain your own files, so check it before you delete it.

```sh
rm -r /Applications/wsterm.app
rm -r ~/Library/Application\ Support/wsterm ~/.config/wsterm
```

### Build from source

With [mise](https://mise.jdx.dev/) installed:

```sh
git clone https://github.com/EgumaYuto/wsterm
cd wsterm
mise install
mise exec -- cargo run --release
```

## Automatic workspaces

- With nothing to restore, wsterm starts with a workspace in `~/.wsterm/ws`, creating the directory if needed.
- Opening a new terminal (⌘T) creates a workspace.
- Starting `claude` in a workspace with several panes moves that pane into its own workspace.
- Workspaces are named after the Git repository and branch. A name you set yourself takes precedence.

## Restoring

On launch, wsterm restores the previous workspaces, panes, names, working directories and font size.
Shells start fresh, without their previous screen contents.

Claude Code sessions that were running when wsterm quit are resumed in the same panes with `claude --resume`. Options you had passed to `claude` are not repeated. To turn this off, set `resume = false` under `[claude]` in the configuration file.

- State is stored in `~/Library/Application Support/wsterm/state.json`.
- If several instances are running, only the first one restores and saves state.

## Updates

When started from `wsterm.app`, wsterm checks [GitHub releases](https://github.com/EgumaYuto/wsterm/releases) at launch and every hour. It downloads and verifies a new version in the background, then installs it when you quit. To check at any time, click **Update** at the top right of the window. When a new version is ready, a red dot appears on the button, and clicking it updates right away; your workspaces and Claude Code sessions are restored, but other running programs stop.

To turn this off, set `auto = false` under `[update]` in the configuration file and restart wsterm.

## Configuration

Press ⌘, to open the settings window, where you can pick a theme, font, layout and language (English or Japanese). Changes show immediately and are saved to `~/.config/wsterm/config.toml`.

You can also edit that file by hand, with the button in the settings or any editor. It lists every setting with its default, and changes apply when you save. The settings keep your comments.

```toml
[font]
family = "JetBrainsMono Nerd Font Mono"
size = 14
line_height = 1.2

[layout]
padding = 10
sidebar_width = 240

[colors]
background = "#002b36"
background_opacity = 0.85
accent = "#cb4b16"
```

The default colors are [Catppuccin Mocha](https://catppuccin.com/). You can also set the foreground, cursor, selection, sidebar, muted text and 16 ANSI colors. If the file has a mistake, wsterm shows the error and keeps the current style.

## Shortcuts

| Key | Action |
|---|---|
| ⌘T | New terminal (in a new workspace) |
| ⌘click | Open a link |
| ⌘O | Choose a directory and open it in a new workspace |
| ⌘D | Split: open a terminal on the right |
| ⌘[ / ⌘], ⌥⌘← / ⌥⌘→ | Move between panes |
| ⌘W | Close (press twice while Claude Code is running) |
| × on a workspace in the sidebar | Close the workspace with all its panes |
| ⌘R / double-click | Rename the workspace |
| ⇧⌘R / double-click | Rename the agent |
| ⌘1–9, ⇧⌘[ / ⇧⌘] | Switch workspaces |
| ⌘+ / ⌘- / ⌘0 | Increase / decrease / reset the font size |
| ⌘, | Open the settings |
| ⇧Enter | Insert a newline in Claude Code |

## Development

See [docs/development.md](docs/development.md).

## License

[MIT](LICENSE). The licenses of the libraries that wsterm uses are in
`wsterm.app/Contents/Resources/licenses`.
