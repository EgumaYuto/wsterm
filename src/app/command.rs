//! What the user can ask the app to do, and the shortcuts for it.

use std::path::PathBuf;

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};

use crate::model::{SectionId, TabId, TermId};
use crate::notify::Agent;

/// Something in the sidebar that has a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    Section(SectionId),
    Tab(TabId),
    Pane(TermId),
}

/// Where a new tab goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Destination {
    /// In the section of the active tab.
    WithActive,
    /// In this section, or outside any.
    In(Option<SectionId>),
}

/// Run by `App::run`. Those about the active pane or tab mean the one that is active when they run,
/// because an earlier command of the same frame can change it.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Opens a terminal in a new tab, in the directory of the active pane.
    Open(Destination),
    /// Shows the last chosen directories to open one in a new tab, or the dialog if there are none.
    OpenDirectory(Destination),
    /// Lets the user choose the directory for a new tab in a dialog.
    ChooseDirectory(Destination),
    /// Opens one of the last chosen directories in a new tab, if it still exists.
    OpenRecent(PathBuf, Destination),
    /// Forgets the last chosen directories.
    ClearRecent,
    /// Closes the menu of the last chosen directories.
    CloseMenu,
    /// Adds a section inside this one, or outside any, and starts naming it.
    NewSection(Option<SectionId>),
    /// Hides what is in a section, or shows it again.
    ToggleSection(SectionId),
    /// Removes a section, and moves its tabs and sections up one level.
    DeleteSection(SectionId),
    /// Moves a tab into this section, or outside any, before another tab there or to the end.
    MoveTab(TabId, Option<SectionId>, Option<TabId>),
    /// Makes a pane the rightmost one of another tab.
    MovePane(TermId, TabId),
    /// Moves a pane to a new tab at the end of this section, or outside any.
    MovePaneToNewTab(TermId, Option<SectionId>),
    /// Moves a section with everything in it, in the same way as a tab.
    MoveSection(SectionId, Option<SectionId>, Option<SectionId>),
    /// Opens a terminal next to the active pane, in the same directory.
    Split,
    /// Closes the active pane.
    Close,
    /// Closes a tab with all its panes.
    CloseTab(TabId),
    /// Starts renaming the agent in the active pane, if there is one.
    RenameAgent,
    /// Starts renaming the active tab.
    RenameTab,
    /// Lets the user type a new name in the sidebar.
    StartRename(Target),
    /// Gives the name the user typed. An empty one restores the automatic name, or keeps that of a section.
    SetName(Target, String),
    /// Selects the tab at this index.
    Select(usize),
    /// Selects this pane and its tab.
    Focus(TermId),
    /// Opens the background session with this ID in a new tab, or selects the pane that shows it.
    Attach(String),
    /// Brings the window to the front and shows this agent, if it still exists.
    ShowAgent(Agent),
    CycleTab(isize),
    CyclePane(isize),
    /// Collapses the list of all agents, or shows it again.
    ToggleAgents,
    /// Sets the shares of the width of these panes.
    SetWidths(Vec<(TermId, f32)>),
    /// Changes the font size by this many points.
    Zoom(f32),
    ResetZoom,
    /// Opens the settings, or focuses them if they are open.
    OpenSettings,
    /// Checks for a new version, or quits to install it if it is ready.
    Update,
    /// Hides the error that is showing.
    DismissError,
    /// Copies the command that resumes the session of a pane by hand, and hides the message about it.
    CopyUnresumed(TermId),
}

/// Takes the shortcuts pressed in this frame out of the input. Returns them in the order of the checks below,
/// not in the order they were pressed.
pub fn shortcuts(ctx: &egui::Context) -> Vec<Command> {
    let cmd = Modifiers::COMMAND;
    let shift = cmd | Modifiers::SHIFT;
    let option = cmd | Modifiers::ALT;
    let hit = |m, k| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
    let mut commands = Vec::new();

    // consume_shortcut ignores extra Shift, so check the shortcuts with Shift first.
    if hit(shift, Key::R) {
        commands.push(Command::RenameAgent);
    } else if hit(cmd, Key::R) {
        commands.push(Command::RenameTab);
    }
    if hit(shift, Key::CloseBracket) || hit(shift, Key::CloseCurlyBracket) {
        commands.push(Command::CycleTab(1));
    }
    if hit(shift, Key::OpenBracket) || hit(shift, Key::OpenCurlyBracket) {
        commands.push(Command::CycleTab(-1));
    }
    if hit(cmd, Key::CloseBracket) || hit(option, Key::ArrowRight) {
        commands.push(Command::CyclePane(1));
    }
    if hit(cmd, Key::OpenBracket) || hit(option, Key::ArrowLeft) {
        commands.push(Command::CyclePane(-1));
    }
    if hit(cmd, Key::T) {
        commands.push(Command::Open(Destination::WithActive));
    }
    if hit(cmd, Key::O) {
        commands.push(Command::OpenDirectory(Destination::WithActive));
    }
    if hit(cmd, Key::D) {
        commands.push(Command::Split);
    }
    if hit(cmd, Key::W) {
        commands.push(Command::Close);
    }
    if hit(cmd, Key::Plus) || hit(cmd, Key::Equals) {
        commands.push(Command::Zoom(1.0));
    }
    if hit(cmd, Key::Minus) {
        commands.push(Command::Zoom(-1.0));
    }
    if hit(cmd, Key::Num0) {
        commands.push(Command::ResetZoom);
    }
    if hit(cmd, Key::Comma) {
        commands.push(Command::OpenSettings);
    }
    let digits = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
    for (i, key) in digits.into_iter().enumerate() {
        if hit(cmd, key) {
            commands.push(Command::Select(i));
        }
    }
    commands
}

#[cfg(test)]
mod tests {
    use super::*;

    const CMD: Modifiers = Modifiers { mac_cmd: true, command: true, ..Modifiers::NONE };
    const SHIFT: Modifiers = Modifiers { shift: true, ..CMD };
    const OPTION: Modifiers = Modifiers { alt: true, ..CMD };

    /// The commands for keys pressed in one frame.
    fn pressed(keys: &[(Modifiers, Key)]) -> Vec<Command> {
        let event =
            |&(modifiers, key)| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let raw = egui::RawInput { events: keys.iter().map(event).collect(), ..Default::default() };
        let mut commands = Vec::new();
        let mut output = egui::Context::default().run_ui(raw, |ui| commands = shortcuts(ui.ctx()));
        output.textures_delta.clear();
        commands
    }

    #[test]
    fn each_shortcut_gives_one_command() {
        for (modifiers, key, command) in [
            (SHIFT, Key::R, Command::RenameAgent),
            (CMD, Key::R, Command::RenameTab),
            (SHIFT, Key::CloseBracket, Command::CycleTab(1)),
            (SHIFT, Key::CloseCurlyBracket, Command::CycleTab(1)),
            (SHIFT, Key::OpenBracket, Command::CycleTab(-1)),
            (SHIFT, Key::OpenCurlyBracket, Command::CycleTab(-1)),
            (CMD, Key::CloseBracket, Command::CyclePane(1)),
            (OPTION, Key::ArrowRight, Command::CyclePane(1)),
            (CMD, Key::OpenBracket, Command::CyclePane(-1)),
            (OPTION, Key::ArrowLeft, Command::CyclePane(-1)),
            (CMD, Key::T, Command::Open(Destination::WithActive)),
            (CMD, Key::O, Command::OpenDirectory(Destination::WithActive)),
            (CMD, Key::D, Command::Split),
            (CMD, Key::W, Command::Close),
            (CMD, Key::Plus, Command::Zoom(1.0)),
            (CMD, Key::Equals, Command::Zoom(1.0)),
            (CMD, Key::Minus, Command::Zoom(-1.0)),
            (CMD, Key::Num0, Command::ResetZoom),
            (CMD, Key::Comma, Command::OpenSettings),
            (CMD, Key::Num1, Command::Select(0)),
            (CMD, Key::Num9, Command::Select(8)),
        ] {
            assert_eq!(pressed(&[(modifiers, key)]), [command], "{modifiers:?} {key:?}");
        }
        assert_eq!(pressed(&[(Modifiers::NONE, Key::T)]), []);
    }

    #[test]
    fn the_order_does_not_depend_on_the_keys_pressed_first() {
        let keys = [(CMD, Key::Num1), (CMD, Key::W), (CMD, Key::T), (SHIFT, Key::CloseBracket), (CMD, Key::R)];
        let commands = [
            Command::RenameTab,
            Command::CycleTab(1),
            Command::Open(Destination::WithActive),
            Command::Close,
            Command::Select(0),
        ];
        assert_eq!(pressed(&keys), commands);
    }
}
