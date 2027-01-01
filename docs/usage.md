# Using cabostty

English | [日本語](usage.ja.md)

cabostty is a macOS terminal for working alongside Claude Code. It groups your shells into tabs, notices when Claude Code starts in one of them, and brings everything back the next time you open it.

This guide describes all features, shortcuts and settings. The [README](../README.md) covers installing and uninstalling.

## Install

See [Install](../README.md#install) in the README for Homebrew, the install script, the release zip and building from source, and for how to uninstall.

cabostty updates itself only when it runs from `cabostty.app` in a folder it can write to, such as `/Applications`. If macOS runs the app from a temporary read-only copy, which can happen when you open a browser download straight from the Downloads folder, cabostty asks you to move it. A copy started with `cargo run` never updates itself.

## Tabs, panes and agents

The window has a sidebar on the left and a terminal on the right.

- A **tab** is a group of terminals, usually for one repository or task. The sidebar lists them under "Sections", and the title bar shows the name of the current one. When there are others next to it, they also show in a [row above the terminal](#the-row-of-tabs).
- A **section** is a named group of tabs and other sections, like a directory. Sections are optional.
- A **pane** is one shell. A tab starts with one pane. When it has two or more, they are shown side by side, with a line above the active one, and the sidebar lists them below the tab.
- An **agent** is a pane where Claude Code is running. The sidebar shows it below its tab, and lists all of them under "Agents", until Claude Code exits.

### First launch

With nothing to restore, cabostty opens one tab in `~/.cabostty/ws`, creating that directory if needed. You can use it as a scratch area, or `cd` to a project.

### Opening terminals

| To | Do |
|---|---|
| Open a terminal in a new tab | ⌘T, the `+` after the last tab above the terminal, or the `+` button at the top of the sidebar |
| Choose a directory and open it in a new tab | ⌘O, or the open folder at the top of the sidebar |
| Open a terminal in a new tab of a section | Point at the section in the sidebar and click `+` |
| Open a background session of Claude Code | Click it under "Agents" in the sidebar |
| Split the current pane and open a terminal on its right | ⌘D |

⌘T and the `+` buttons open in `~/.cabostty/ws`, like the first tab, and create that directory if it is missing. To open new tabs in the working directory of the current terminal instead, change **New tabs open in** on the **General** page of the settings, or set `new_tab_directory = "current"` under `[general]`.

⌘D always starts in the working directory of the current terminal. The dialog for choosing a directory also starts there, and can create a new directory.

![⌘T opens a terminal in a new tab, which adds a row of tabs above the terminal, and ⌘D splits it into two panes. ⌘\[ and a click then switch between the panes, and a line above the active one moves along.](media/panes.en.webp)

### The last chosen directories

cabostty remembers the last 5 directories you chose with ⌘O or the open folder at the top of the sidebar. From then on, both show a menu with them, the last one first. Each entry shows the name of the directory and its path. Directories you reach with `cd` are not added.

| To | Do |
|---|---|
| Open one of the directories in a new tab | Click it, or select it with ↑ and ↓ and press Enter |
| Choose another directory in the dialog | **Choose another directory…**, or ⌘O again |
| Forget the directories | **Clear the list** |
| Close the menu | Esc, or click elsewhere |

The first entry is selected at the start, so ⌘O and Enter open the last directory again. Directories that do not exist at the moment, such as those on a disk that is not connected, are left out until they are back. With nothing to show, ⌘O and the open folder show the dialog directly.

![⌘O shows a menu with four directories. ↓ and Enter open the second one in a new tab. A click on the open folder shows the menu again, with that directory at the top, and a click opens another one.](media/directories.en.webp)

### The row of tabs

The row above the terminal shows the tabs in the section of the current tab, or those outside any section if it is in none, in the order of the sidebar. Tabs in nested sections are not included. The row is hidden while it would have only one tab.

- Click a tab to go to it, and × to close it. The × shows on the current tab and on the one under the pointer.
- Click `+` to open a new tab at the end, like ⌘T.
- A dot in the accent color marks a tab with an agent that needs your answer.
- With many tabs, the names are cut off. Point at a tab to see its full name. If the tabs still do not fit, scroll the row sideways.

Renaming and rearranging tabs work in the sidebar only.

### Sections

With many tabs, you can group them into sections. The sidebar shows sections and tabs as a tree. At each level, sections come first, then tabs.

| To | Do |
|---|---|
| Add a section | Click the folder with a plus at the top of the sidebar |
| Add a section inside another one | Point at the section and click the folder with a plus |
| Open a new tab in a section | Point at the section and click `+` |
| Collapse or expand a section | Click it |
| Rename a section | Double-click it |
| Delete a section | Point at it and click × |

A new section starts with its name being edited. Type a name and press Enter, or press Esc to keep the default one. Sections can be nested to any depth, and stay when they have no tabs.

![A click on the folder with a plus adds a section, which is named “Work”. The same button on its row adds a section inside it, named “Web”. The + on that row opens a new tab there.](media/sections.en.webp)

A new tab goes to the end of its section. ⌘T, ⌘O and the `+` above the terminal open it in the section of the active tab, or outside any section if that tab is in none. The buttons at the top of the sidebar, and background sessions of Claude Code, always open outside any section.

A collapsed section hides its tabs and sections, and everything in them keeps running. While the active tab is hidden, the collapsed section that holds it is highlighted. The "Agents" list still shows every agent. Adding a section inside a collapsed one, or renaming a hidden tab with ⌘R, expands what is needed to show the name being edited.

![A click collapses the section “Work”, which hides its two tabs and highlights it, because one of them is active. The agent in the other tab stays under “Agents”, where it changes from working to needing an answer. Another click expands the section.](media/collapse.en.webp)

Deleting a section moves its tabs and sections up one level. It closes no tab and stops nothing, so cabostty does not ask first.

### Rearranging tabs, sections and panes

Drag a tab, a section or a pane in the sidebar to move it. A section moves with everything in it. A line or an outline shows where it will go.

| To | Drop it |
|---|---|
| Put it at the end of a section | On the section. A pane gets a new tab there |
| Put a tab or a section between others | Between two tabs, or a section between two sections |
| Move a pane to another tab | On the tab or one of its panes |
| Move it out of all sections | On the empty space below the list. A pane gets a new tab there |

A pane becomes the rightmost one of the tab, with the average width of the panes there. The panes it leaves behind fill the width of their tab, and a tab without panes disappears. A tab with a single pane does not list it, so drag the tab itself: dropped on the middle of another tab, its pane moves there. Dropped near the top or bottom edge, the tab goes before or after the other one.

Press Esc while dragging to cancel. Dropping where nothing is shown, such as on the terminal, changes nothing. A section cannot go into itself or into a section it contains. Near the top or bottom of a long list, dragging scrolls it.

![A tab is dragged above the other one in its section, with a line showing where it will go. Another tab is then dropped on the section, and at last a whole section is, each with an outline around the target.](media/move-tabs.en.webp)

![A pane is dragged from its tab to another one, where it appears at the right with its text. It is then dropped on a section, where it gets a tab of its own.](media/move-panes.en.webp)

Moving restarts no shell. A pane keeps its screen, scrollback and Claude Code session, and the active pane stays active, even if it is the one that moved. The numbers for ⌘1 to ⌘9 follow the new order.

### Working with Claude Code

Run `claude` in any pane as usual. cabostty checks every terminal's foreground process about every 0.7 seconds:

- While Claude Code runs in a pane, the sidebar shows it below its tab and in the "Agents" list.
- The pane stays where it is when Claude Code starts or stops, and the focus does not change.

The "Agents" list in the sidebar shows every running Claude Code, with the total number in its heading. Those in the panes of cabostty come first, by their tab's name or by the name you gave them. Below that are the status and the terminal title:

- **Working** (blue): Claude Code is busy.
- **Needs your answer** (accent color): it is waiting for you.
- **Idle** (green): it is ready for the next prompt.

The status comes from the files Claude Code keeps in `~/.claude/sessions`. It is left out if Claude Code does not record one.

Click an agent to jump to it. cabostty recognizes the native `claude` binary and the npm version run through `node` or `bun`. It adds no hooks and changes no Claude Code settings.

![Three agents are listed with their status. One changes from working to needing an answer, a click on it shows its question, and it works again once answered. Another one then becomes idle.](media/agents.en.webp)

Claude Code that runs outside cabostty comes after those in the same list. Each entry shows the session's name, or its repository or directory if it has none, then the status and where it runs. The icon has the color of the status, and its shape tells where the agent runs. Those in the panes of cabostty have a dot, and the others one of these:

- **Background** (two stacked sheets): started with `claude --bg`, for example.
- **Another terminal** (a window with a prompt): runs in another terminal app.

Click the heading to collapse the list or show it again. While the list is collapsed, the heading has the accent color if any agent needs your answer, and agents in your panes still show below their tabs. Renaming an agent with ⇧⌘R expands the list. The heading is hidden when there is nothing to list.

Click a background session to open it. cabostty opens a new tab in the session's directory and types `claude attach` with the session's ID into the shell. While a pane shows a background session, through a click, `claude attach` or `claude agents`, the session is listed with the agents in your panes, with its name and status. Closing the pane leaves the session running, and it moves back to those outside cabostty. Sessions in another terminal cannot be opened, because cabostty cannot take over their screen.

![Two agents outside cabostty are listed under “Agents”: one in the background and one in another terminal. The background one needs an answer. A click opens it in a new tab with claude attach, and its icon becomes the dot of an agent in a pane.](media/other-agents.en.webp)

When an agent starts to need your answer, cabostty shows a macOS notification with the name the agent has in the list. It shows nothing of the conversation. Click it to bring cabostty to the front and go to the agent's pane, or to open the background session.

- There is no notification while you are looking at the agent, which means that cabostty is the front app and the agent's pane is the active one. Agents in another terminal, and those that were already waiting when cabostty started, are left out too.
- The notification disappears when the agent no longer needs an answer or has exited.
- macOS asks whether cabostty may send notifications when the first one is due. If you refused, you can allow them later in System Settings → Notifications → cabostty.
- To turn the notifications off, uncheck **Notify when an agent needs your answer** in the settings, or set `notify = false` under `[claude]`.

To find all this, cabostty reads the arguments, working directory, terminal and start time of processes, and the files in `~/.claude/sessions` (or in `sessions` under `CLAUDE_CONFIG_DIR`). It uses the IDs, name, directory, kind, status and start time of each session, and only reads these files.

Some keys behave differently to suit Claude Code:

- ⇧Enter (or ⌥Enter) inserts a newline instead of sending the prompt.
- Pasting an image sends Ctrl+V, so Claude Code reads the image from the clipboard.

### Names

Tabs are named automatically after the active pane's directory:

- Inside a Git repository: the repository name, followed by the branch in parentheses unless it is `main` or `master`, such as `cabostty (fix-ime)`. Worktrees and submodules work too.
- In your home directory: `~`.
- Elsewhere: the directory name.

The name follows you as you `cd`. To set your own name, press ⌘R or double-click the tab in the sidebar, type it and press Enter. Esc cancels. A name you set stays until you clear it; renaming to an empty name brings the automatic name back.

Sections are renamed the same way with a double-click. They have no automatic name, so an empty name keeps the previous one.

A pane listed below its tab has the terminal title, or its directory if there is no title. While Claude Code runs in it, it has the name of the agent.

The "Agents" list shows agents by their tab's name. To give one its own name, press ⇧⌘R while the agent's pane is active, or double-click the agent in the sidebar. The name is kept when Claude Code exits and starts again in the same pane.

### Switching

| To | Do |
|---|---|
| Go to tab 1 to 9 | ⌘1 to ⌘9 |
| Go to the next or previous tab | ⇧⌘] / ⇧⌘[ |
| Go to a tab | Click it in the sidebar or above the terminal |
| Go to an agent | Click it in the sidebar |
| Go to the next or previous pane | ⌘] / ⌘[, or ⌥⌘→ / ⌥⌘← |
| Go to a pane | Click it, or click it below its tab in the sidebar |

The numbers and the next or previous tab follow the order in the sidebar, from top to bottom, whatever the section. Tabs in collapsed sections count too, so collapsing one does not change the numbers.

Drag the line between two panes to change their widths. Double-click it to make all panes the same width.

### Closing

⌘W closes the active pane. To close a tab with all its panes, point at it in the sidebar or above the terminal and click ×. A pane also closes when its shell exits, for example with `exit`. A tab disappears with its last pane, and cabostty quits when no tab is left. Sections stay, and the next launch opens a new tab outside them.

If Claude Code is running there, cabostty shows a warning first. Press ⌘W or click × again within 3 seconds to close it.

## The terminal

- **Select** by dragging. Double-click selects a word and triple-click a line.
- **Copy** with ⌘C and **paste** with ⌘V. Pasted text is sent as a bracketed paste when the program asks for it, and escape characters are removed from it.
- **Open a link** with ⌘click. Holding ⌘ underlines the link under the pointer. This works for `https://`, `http://` and `mailto:` links, including ones that wrap over several rows and ones a program attaches to other text.
- **Scroll** with the trackpad or mouse wheel. 10,000 lines of scrollback are kept per pane. Typing scrolls back to the bottom.
- When a program uses the mouse (such as Claude Code or vim), clicks and the wheel go to the program. Hold ⇧ to select text instead. ⌘click still opens links.
- **Font size**: ⌘+ and ⌘- change it for all terminals, and ⌘0 goes back to the size in the settings. The text around the terminals keeps its size.
- Japanese input methods work as usual. The text being composed is shown at the cursor.

![Dragging selects a few words, a double-click selects a file name and a triple-click selects a line. ⌘C copies the line, ⌘V pastes it at the prompt, and Enter runs it.](media/select.en.webp)

![Holding ⌘ underlines the link under the pointer, and ⌘click opens it in the browser.](media/link.en.webp)

![⌘+ makes the text in the terminal larger, ⌘- makes it smaller, and ⌘0 goes back to the size in the settings.](media/font-size.en.webp)

Some macOS-style editing keys are translated for the shell:

| Key | Sends | Usual effect |
|---|---|---|
| ⌘← / ⌘→ | Ctrl+A / Ctrl+E | Start / end of the line |
| ⌥← / ⌥→ | Esc b / Esc f | Previous / next word |
| ⌘⌫ | Ctrl+U | Delete to the start of the line |
| ⌥⌫ | Esc Backspace | Delete the previous word |

### Environment

Each shell starts with these variables, which you can use in your shell configuration:

| Variable | Value |
|---|---|
| `TERM` | `xterm-256color` |
| `COLORTERM` | `truecolor` |
| `TERM_PROGRAM` | `cabostty` |

If `LANG` is not set, as when cabostty is opened from the Finder, it is set to `ja_JP.UTF-8` so that Japanese text displays correctly. `CLAUDECODE` is removed, so Claude Code started inside cabostty does not think it is nested when cabostty itself was started from Claude Code.

## Restoring your tabs

When you quit and open cabostty again, it restores:

- the tabs, their order and which one was active
- sections, including empty ones, with their names, their order, how they are nested and which ones are collapsed
- the panes in each tab, their widths and which one was active
- tab names and agent names you set
- each pane's working directory (if a directory no longer exists, its closest existing parent)
- the font size set with ⌘+ / ⌘-
- whether the list of agents is collapsed
- the last directories you chose with ⌘O or the open folder
- the Claude Code sessions that were running, each in its own pane

The shells themselves start fresh. Screen contents and scrollback are not kept.

To resume a session, cabostty types `claude --resume` with the session's ID into the new shell. A session without any messages starts as a new one, and a session whose directory no longer exists is not resumed. A pane that showed a background session starts as a plain shell, and the session keeps running on its own. To start with plain shells instead, uncheck **Resume sessions at launch** in the settings, or set `resume = false` under `[claude]`.

These arguments of `claude` are saved with the session and added again when it is resumed, also if they came from an alias:

- `--agent`, `--model` and `--name` (or `-n`)
- `--add-dir` and `--plugin-dir`
- `--settings`, if its value is the path of a file

Paths are saved as absolute ones. Nothing else is saved, because arguments can contain secrets. A prompt and arguments that only choose the session, such as `--resume` and `--continue`, are ignored. A session started with `--name` gets that name again, even if you changed it with `/rename`.

A session is not resumed if it was started with any other argument, such as JSON in `--settings`, `--permission-mode` or `--dangerously-skip-permissions`, or if a saved file or directory no longer exists. It could otherwise continue with other settings or permissions without you noticing. cabostty saves only that there was such an argument. The pane then starts with a plain shell in the same directory, and a message above the terminal shows the command to resume the session by hand. Click the message to copy the command and close the message, then add your arguments to the command. The message also goes away once Claude Code runs in the pane. Until then, it shows again at the next launch.

State is saved about every 0.7 seconds while cabostty runs, and when it quits, to `~/Library/Application Support/cabostty/state.json`. If that file is broken, cabostty shows an error, starts with a new tab and keeps the file as `state.json.broken`. If it cannot be read at all, for example because of its permissions, cabostty leaves it as it is and saves nothing until the next launch.

You can run several copies of cabostty at once, but only the first one restores and saves tabs, and only that one updates itself and notifies you about background sessions. The others start with a single tab and forget their windows when they quit.

## Settings

Press ⌘, to open the settings in their own window. Changes show in the terminal immediately, and you can keep using the terminal while the settings are open. Pressing ⌘, in the terminal again brings the settings to the front. To close them, press ⌘,, ⌘W or Esc in the settings window, or use its close button.

The settings have three pages:

- **Appearance**: font, font size, line height, padding, sidebar width and background transparency (0% is opaque; the file stores it as `background_opacity`). The font applies to the terminal and to the rest of the main window, such as the sidebar, the title bar and the row of tabs. The font size and line height apply only to the terminal. The settings window always keeps its own font. The font list shows the monospaced fonts installed on your Mac.
- **Colors**: pick one of the themes, or open **Customize colors** to set each color, including the 16 ANSI colors. The themes are [Catppuccin Mocha](https://catppuccin.com/) (the default), Tokyo Night, Dracula, Nord, Gruvbox Dark, One Dark, Solarized Dark, Solarized Light and Catppuccin Latte.
- **General**: the language (English or Japanese), where new tabs open, whether to resume Claude Code sessions, whether to notify you when an agent needs your answer, the current version and the switch for automatic updates.

![⌘, opens the settings over the terminal. Clicking a theme on the Colors page changes the colors of the terminal and of the settings at once.](media/theme.en.webp)

At the bottom, **Reset to defaults** restores the defaults, and **Open file** opens the configuration file in your default text editor.

### The configuration file

Settings are saved to `~/.config/cabostty/config.toml`. The file is created from a template, with every setting commented out at its default, when you first change a setting or open the file.

You can edit it by hand. cabostty checks it about every 0.7 seconds and applies changes when you save. When the settings window saves, it changes only the values that differ and keeps your comments. It writes the file in place, so the file can be a symlink into a dotfiles repository.

| Key | Default | Allowed values |
|---|---|---|
| `[general]` `language` | `"en"` | `"en"` or `"ja"` (Japanese) |
| `[general]` `new_tab_directory` | `"workspace"` | `"workspace"` (`~/.cabostty/ws`) or `"current"` (the working directory of the current terminal). Where ⌘T and the `+` buttons open new tabs |
| `[update]` `auto` | `true` | `true` or `false`. Takes effect the next time cabostty starts |
| `[claude]` `resume` | `true` | `true` or `false`. Whether to resume Claude Code sessions when restoring tabs |
| `[claude]` `notify` | `true` | `true` or `false`. Whether to show a notification when an agent starts to need your answer |
| `[font]` `family` | `"Menlo"` | Any installed font family. Use a monospaced one. Applies to the whole main window |
| `[font]` `size` | `13.0` | 8 to 32. Applies only to the terminal |
| `[font]` `line_height` | `1.0` | 0.8 to 2.0. Values above 1.0 leave gaps in vertical box-drawing lines |
| `[layout]` `padding` | `6.0` | 0 to 100 points around the terminal |
| `[layout]` `sidebar_width` | `220.0` | 100 to 600 points |
| `[colors]` `foreground` | `"#cdd6f4"` | `"#rrggbb"` |
| `[colors]` `background` | `"#1e1e2e"` | `"#rrggbb"` |
| `[colors]` `background_opacity` | `0.9` | 0.2 to 1.0 (opaque). Applies to the background and the sidebar; text stays opaque |
| `[colors]` `cursor` | `"#f5e0dc"` | `"#rrggbb"` |
| `[colors]` `selection` | `"#585b70"` | `"#rrggbb"` |
| `[colors]` `sidebar` | `"#181825"` | `"#rrggbb"`. A light sidebar switches the rest of the interface to light |
| `[colors]` `accent` | `"#fab387"` | `"#rrggbb"`. Used for agents and notices |
| `[colors]` `muted` | `"#7f849c"` | `"#rrggbb"`. Secondary text in the sidebar and the title bar |
| `[colors]` `ansi` | Catppuccin Mocha | A list of exactly 16 `"#rrggbb"` colors: black, red, green, yellow, blue, magenta, cyan, white, then the bright versions |

For example:

```toml
[font]
family = "JetBrainsMono Nerd Font Mono"
size = 14
line_height = 1.2

[colors]
background_opacity = 0.85
```

If the file has a mistake, such as an unknown key, a value out of range or a color not written as `"#rrggbb"`, cabostty shows the error above the terminal and keeps the current style. Until you fix the file, the settings window cannot change anything, so that it cannot overwrite your file.

If the font is not installed, cabostty shows an error and uses Menlo. Japanese characters that the font lacks are drawn with Hiragino Sans.

## Updates

When started from `cabostty.app`, cabostty checks [GitHub releases](https://github.com/cabostty/cabostty/releases) when it starts and then every hour. When a newer version is out, it downloads it next to the app in the background and checks its SHA-256 checksum, code signature, bundle ID and version. A failed check is shown as an error, and nothing is replaced.

To check at any other time, click **Update** at the top right of the window. This also works while automatic updates are off. The button then shows whether you are up to date or a new version is downloading. Checks and downloads that cabostty starts on its own do not change the button; click it to see their progress. Full screen hides the title bar and this button until an update is ready.

Once the download is ready, the button is filled with the accent color, gets a red dot and shows the new version, such as **Update to 0.3.0**. The new version is installed when you quit. To update right away, click the button. Your tabs and Claude Code sessions are restored after the restart, but other programs running in the terminals stop. If Claude Code is running, the button asks you to click a second time.

To turn automatic updates off, uncheck the switch on the **General** page, or set `auto = false` under `[update]`, then restart cabostty.

## Troubleshooting

| Problem | What to do |
|---|---|
| macOS will not open the app | It is not notarized. Allow it in System Settings → Privacy & Security, or install it with Homebrew or the install script |
| "move cabostty.app to the Applications folder" | Move `cabostty.app` out of the Downloads folder, for example to Applications, and open it again |
| An error about the configuration file | Fix the mistake it describes in `~/.config/cabostty/config.toml` and save |
| "Font not found" | Check the font family name, or pick a font in the settings |
| Tabs were not restored | Another copy of cabostty may be holding them. Quit the other copies. If the state file was broken, it is kept as `state.json.broken`. If the error says that it could not be read, fix its permissions and restart cabostty |
| A Claude Code session was not resumed | If a message above the terminal says why, run the command it shows with your arguments. Otherwise, run `claude --resume` in the pane and pick it from the list. Sessions that ran in cabostty 0.1.5 or earlier were not recorded |
| A Claude Code pane does not show as an agent | cabostty looks at the terminal's foreground process. A `claude` started through another wrapper may not be recognized. Then it is not listed under "Agents" either |
| No notifications appear | Allow them in System Settings → Notifications → cabostty, and check that no Focus hides them. If cabostty is not listed there, move `cabostty.app` to Applications and open it again. A copy started with `cargo run` shows none |

Error messages appear above the terminal. Click one to dismiss it. Errors about the configuration file or the font stay until you fix the cause.
