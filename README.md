# wsterm

A macOS terminal for working alongside Claude Code.

```sh
mise install
mise exec -- cargo run --release
```

## Automatic workspaces

- With nothing to restore, wsterm starts with a workspace in `~/.wsterm/ws`, creating the directory if needed.
- Opening a new terminal (⌘T) creates a workspace.
- Starting `claude` in a workspace with several tabs moves that tab into its own workspace.
- Workspaces are named after the Git repository and branch. A name you set yourself takes precedence.

## Restoring

On launch, wsterm restores the previous workspaces, tabs, names, working directories and font size.
Shells start fresh: screen contents are not kept, and Claude Code is not relaunched (run `claude --continue` to resume a conversation).

- State is stored in `~/Library/Application Support/wsterm/state.json`.
- If several instances are running, only the first one restores and saves state.

## Updates

When started from `wsterm.app`, wsterm checks [GitHub releases](https://github.com/EgumaYuto/wsterm/releases) at launch and every hour. It downloads and verifies a new version in the background, then installs it when you quit. To update right away, click the button in the notice; your workspaces are restored, but running programs stop.

To turn this off, set `auto = false` under `[update]` in the configuration file and restart wsterm.

## Configuration

Press ⌘, to open the settings, where you can pick a theme, font and layout. Changes show immediately and are saved to `~/.config/wsterm/config.toml`.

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
| ⌘O | Choose a directory and open it in a new workspace |
| ⌘D | Add a tab to the current workspace |
| ⌘W | Close (press twice while Claude Code is running) |
| ⌘R / double-click | Rename the workspace |
| ⇧⌘R / double-click | Rename the agent |
| ⌘1–9, ⇧⌘[ / ⇧⌘] | Switch workspaces |
| ⌘+ / ⌘- / ⌘0 | Increase / decrease / reset the font size |
| ⌘, | Open or close the settings |
| ⇧Enter | Insert a newline in Claude Code |

## Development

See [docs/development.md](docs/development.md).
