# Development

Rust is managed by [mise](https://mise.jdx.dev/) through `mise.toml`.

```sh
mise install
mise exec -- cargo run
mise exec -- cargo test
mise exec -- cargo clippy --all-targets
mise exec -- cargo fmt
```

wsterm supports macOS only: process detection and font paths depend on it.

## Source layout

- `src/model.rs`: workspace and agent rules, independent of the UI and PTY
- `src/process.rs`: detects Claude Code and the working directory from the foreground process
- `src/session.rs`: PTY and terminal emulation (`alacritty_terminal`); one `Session` per shell
- `src/state.rs`: saves and restores workspaces
- `src/style.rs`: reads the configuration file; `src/config.toml` is the template written on first use
- `src/view.rs`: grid rendering, keyboard, IME and mouse handling
- `src/input.rs`: converts keys and pasted text to bytes
- `src/app.rs`: sidebar, tabs, shortcuts, renaming and process polling (every 700 ms)

## How Claude Code is detected

wsterm reads the arguments of the PTY's foreground process group (`tcgetpgrp`). It does not use hooks or change any Claude Code settings.

## Pitfalls

- In `App::ui`, decide `focused` before drawing the sidebar. Otherwise the Enter that confirms a rename also reaches the terminal in the same frame.
- Do not lock `term` inside an egui `ctx` closure. The PTY thread can request a repaint while holding that lock, which risks a deadlock.
- To fake `claude` in tests, symlink a system binary instead of copying it. macOS kills copied system binaries.
- To try the app without touching your saved workspaces, set `HOME` to a temporary directory.
