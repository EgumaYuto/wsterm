# wsterm

A macOS terminal for working alongside Claude Code.

```sh
mise install
mise exec -- cargo run --release
```

## Automatic workspaces

- Opening a new terminal (⌘T) creates a workspace.
- Starting `claude` in a workspace with several tabs moves that tab into its own workspace.
- Workspaces are named after the Git repository and branch. A name you set yourself takes precedence.

## Restoring

On launch, wsterm restores the previous workspaces, tabs, names, working directories and font size.
Shells start fresh: screen contents are not kept, and Claude Code is not relaunched (run `claude --continue` to resume a conversation).

- State is stored in `~/Library/Application Support/wsterm/state.json`.
- If several instances are running, only the first one restores and saves state.

## Shortcuts

| Key | Action |
|---|---|
| ⌘T | New terminal (in a new workspace) |
| ⌘D | Add a tab to the current workspace |
| ⌘W | Close (press twice while Claude Code is running) |
| ⌘R / double-click | Rename the workspace |
| ⇧⌘R / double-click | Rename the agent |
| ⌘1–9, ⇧⌘[ / ⇧⌘] | Switch workspaces |
| ⌘+ / ⌘- | Font size |
| ⇧Enter | Insert a newline in Claude Code |

## Source layout

- `model.rs`: workspace and agent rules
- `process.rs`: detects Claude Code and the working directory from the foreground process
- `session.rs`: PTY and terminal emulation (`alacritty_terminal`)
- `state.rs`: saves and restores workspaces
- `view.rs`, `input.rs`: rendering and input
- `app.rs`: sidebar and shortcuts
