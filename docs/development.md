# Development

Rust is managed by [mise](https://mise.jdx.dev/) through `mise.toml`.

```sh
mise install
mise exec -- cargo run
mise exec -- cargo test
mise exec -- cargo clippy --all-targets
mise exec -- cargo fmt
```

cabostty supports macOS only: process detection and font paths depend on it.

## Source layout

- `src/model.rs`: section, tab and agent rules, independent of the UI and PTY
- `src/args.rs`: arguments of Claude Code to repeat when resuming a session, and quoting for the shell
- `src/process.rs`: detects Claude Code and the working directory from the foreground process
- `src/state.rs`: saves and restores tabs and sections
- `src/update.rs`: downloads, verifies and installs new releases
- `src/notify.rs`: decides when to notify about agents that need an answer, and shows the notifications of macOS
- `src/i18n.rs`: text in the user's language, from `locales/*.toml`
- `src/themes.rs`: color themes offered in the settings
- `src/style.rs`: reads and edits the configuration file; `src/config.toml` is the template written on first use
- `src/terminal/`: fonts of the main and settings windows, and of the icons (`fonts.rs`), and colors of the terminal (`colors.rs`)
- `src/terminal/session.rs`: PTY and terminal emulation (`alacritty_terminal`); one `Session` per shell
- `src/terminal/view.rs`: `TermView`; its `show` runs `keyboard.rs` (keys and IME), `mouse.rs` and `paint.rs` in order
- `src/terminal/link.rs`: finds URLs and OSC 8 links in the terminal
- `src/terminal/input.rs`: converts keys and pasted text to bytes
- `src/ui/panes.rs`: panes side by side and their dividers; draws the terminals and returns commands
- `src/ui/directory_menu.rs`: menu of the last chosen directories; takes all key input while it shows, and returns commands
- `src/ui/icons.rs`: icons of the main window, as glyphs of `assets/icons.ttf`
- `src/ui/notices.rs`: messages above the panes; returns commands
- `src/ui/settings.rs`: settings window
- `src/ui/sidebar.rs`: sidebar and renaming; returns commands instead of changing the app
- `src/ui/tab_bar.rs`: row of tabs above the panes; returns commands
- `src/ui/title_bar.rs`: title bar of the main and settings windows, and the update button
- `src/app/command.rs`: actions of the user as `Command`, and the shortcuts for them
- `src/app/config.rs`: reads, applies and saves the configuration, and shows the settings window
- `src/app/restore.rs`: saves the tabs, and reopens them and resumes Claude Code at the next start; opens background sessions
- `src/app/updates.rs`: follows the check and download of a new release, and installs it on exit
- `src/ui/theme.rs`: colors of egui widgets from the configured ones
- `src/app/mod.rs`: order of a frame, running commands and process polling (every 700 ms)
- `src/app/clips.rs`: makes the clips in `docs/media`; only built for tests

`scripts/licenses.py` collects the licenses of all libraries into the app. If it fails after a dependency
change, see [licenses/README.md](../licenses/README.md).

The icon of the app is `assets/icon.svg`. After editing it, run `scripts/icon.sh` and commit the generated files.

## Icons in the window

All icons in the main window, apart from the dots, come from [Lucide](https://lucide.dev). `assets/icons.ttf` is its font with only the icons in use, so it is independent of the configured font. To add one:

1. Add its name to `ICONS` in `scripts/icons.py`, and run the script with [uv](https://docs.astral.sh/uv/): `mise exec uv -- uv run scripts/icons.py`. It writes the font and the license of Lucide, and prints the code points.
2. Add the icon with its code point to `Icon` in `src/ui/icons.rs`, and to the test there.
3. Draw it with `Icon::paint`, or `Icon::paint_button` for a button.

## How Claude Code is detected

cabostty reads the arguments of the PTY's foreground process group (`tcgetpgrp`). It does not use hooks or change any Claude Code settings.

To resume sessions, it reads the session ID from `~/.claude/sessions/<pid>.json`. That file is not a documented interface, so treat every field as optional: if it changes, sessions are no longer resumed, the status and the agents outside cabostty are missing or incomplete in the list, and nothing else breaks.

`src/args.rs` decides which arguments are saved and repeated. They can contain secrets, so everything outside its fixed list is only recorded as `"args": "other"` in `state.json`, and the session is not resumed. Before adding an argument to the list, check with `claude --help` how it takes its values, and that repeating it grants nothing by itself. Arguments are read once per process, when its session is first known, because relative paths depend on the directory it started in.

Agents outside cabostty come from all files in that directory. A file counts only if its process is Claude Code and did not start after the session. Processes in the terminals of our panes are left out. `claude attach` and `claude agents` have no session file: the session they show is found by the ID or name in the arguments, or by the terminal title, which is the name of the session opened from `claude agents`.

## Notifications

`notify.rs` uses the UserNotifications framework. It needs an app bundle, so `cargo run` and the tests show nothing; tests use `Center::fake`.

macOS accepts the ad-hoc signature. It keeps the permission of the user by bundle ID, so an update does not ask again although the signature changes. It refuses apps in `/tmp` without asking. To try notifications, build with `scripts/bundle.sh`, give a copy its own `CFBundleIdentifier`, sign it again with `codesign --force --sign -` and open it from `~/Applications`. With the real ID, your answer also counts for the installed cabostty.

## Text and languages

Text shown in the app is in `locales/en.toml` and `locales/ja.toml`. Use it with `t!("section.key")`, or `t!("section.key", name = value)` to fill in `{name}`. Tests check that all languages have the same keys and placeholders, and that the source uses every key.

To add a language, add a file in `locales/` and a variant to `Language` in `src/i18n.rs`.

## Clips in the usage guides

The clips in `docs/media` come from a script. After changing how the app looks, regenerate all of them and commit the result:

```sh
mise exec -- cargo test clips::generate -- --ignored --nocapture
```

This runs the real app without a window, with a temporary home and a fixed shell prompt, and needs no permissions. It takes a few minutes and prints the length and size of each clip. A plain `cargo test` skips it.

To add a clip, write a function like `panes` in `src/app/clips.rs` and add it to `CLIPS`. Use `View::Terminal` to leave out the sidebar unless the clip is about it. It runs once for each language. To show Claude Code, call `fake_claude` and write its text and session file from the script; never start the real one. Keep a clip between 5 and 10 seconds and below 1 MB, and add it to both guides with an alternative text. The guides must be complete without the clips.

## Pitfalls

- In `App::ui`, decide `focused` before drawing the sidebar. Otherwise the Enter that confirms a rename also reaches the terminal in the same frame.
- Type a command into a new shell with `Session::run`, not `write`. It waits until the shell reads single keys, since the terminal shows earlier input twice. Send answers to terminal queries with `reply`, because the shell may need them to get ready.
- Text in the main window uses the configured font by default. The settings window keeps its own, through `fonts::with_settings_font`. Do not use `FontId::proportional` in the main window.
- Do not lock `term` inside an egui `ctx` closure. The PTY thread can request a repaint while holding that lock, which risks a deadlock.
- To fake `claude` in tests, symlink a system binary instead of copying it. macOS kills copied system binaries.
- To try the app without touching your saved tabs, set `HOME` to a temporary directory.

## Names

| | Form | Example |
|---|---|---|
| Branch | `feature/#<issue>_<what it does>` | `feature/#18_move-shortcuts` |
| Commit | `#<issue> <summary>` | `#18 Move the shortcuts to Command` |
| Pull request title | same as a commit | `#18 Move the shortcuts to Command` |

- The number is that of the issue, the same as in `Closes #<issue>` in the description, and not that of the pull request.
- Work without an issue has no number. Its branch is `release/<version>`, `cask/<version>` or `chore/<what it does>`.
- Merge commits, and pull requests from Renovate or forks, are exempt.
- Do not rename the branch of an open pull request, since that closes it.
- With `core.commentChar` at its default, Git drops lines that start with `#` when a commit message is edited in an editor. Set it to `;`.

## Packaging

```sh
mise exec -- scripts/bundle.sh
```

This writes `dist/cabostty.app` and a zip for the current architecture. CI builds a universal binary for Apple silicon and Intel; download it from the `cabostty-macos` artifact of the run.

macOS runners are scarce, so the `build` job, which also runs the tests, is skipped unless one of these holds:

- the version in `Cargo.toml` has no tag yet, so a release is coming, or the tag is on this commit
- the pull request is from a fork or from Renovate
- the pull request changes `ci.yml` or `scripts/`

It is always skipped for changes to only Markdown files and the cask. For all other pull requests, run `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings` and `cargo test --locked` on a Mac, on top of the latest `main`, before merging.

To publish a release, set `version` in `Cargo.toml`, commit it together with the updated `Cargo.lock`, merge it to `main`, and then push a matching tag such as `v0.1.0`. The tag does not build again: CI waits for the run on `main` for the same commit, attaches its zip to a GitHub release and points `Casks/cabostty.rb` at it. Without a successful run nothing is released. If that run got no macOS runner, rerun it, then rerun the release.

The release pushes the cask to `main` with the deploy key in the `CASK_DEPLOY_KEY` secret of the `release` environment.

Installed copies update themselves from the latest release. They expect a `vX.Y.Z` tag and a zip named `*-macos-universal.zip`, and check its SHA-256 digest from the GitHub API, its code signature, bundle ID and version. The signature is ad-hoc, so these checks catch corruption but trust whoever can publish releases. `cargo run` never updates.

The app has an ad-hoc signature only. It is not notarized, which would need an Apple Developer account.

## Reviews

`.github/workflows/review.yml` lets Claude review pull requests from branches of this repository, except those from Renovate. It approves those without problems, including releases, which change only the version in `Cargo.toml` and `Cargo.lock`. A person must approve changes to `.github` or to instructions for Claude, such as `CLAUDE.md`, and a new version together with any other change. It needs the `CLAUDE_CODE_OAUTH_TOKEN` secret, made with `claude setup-token`. It also needs **Allow GitHub Actions to create and approve pull requests** in the Actions settings of the organization and the repository. The ruleset for `main` must dismiss approvals on push, since an approval covers only the commit that was reviewed.

## Dependency updates

Renovate runs every Monday from `.github/workflows/renovate.yml` and opens pull requests for releases at least 7 days old. Compatible crate updates merge automatically once CI passes. These wait for review:

- major versions, and minor versions of 0.x crates
- `eframe` with the `egui` crates for the clips, `alacritty_terminal`, `fontdb` and `rfd`, because CI cannot check rendering or input
- GitHub Actions, and the monthly update of indirect dependencies

The workflow needs a GitHub App installed on this repository, and the secrets `RENOVATE_APP_CLIENT_ID` and `RENOVATE_APP_PRIVATE_KEY`.
