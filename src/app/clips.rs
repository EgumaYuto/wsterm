//! Makes the clips in `docs/media`: runs the real app without a window from a script, and draws its frames.
//! See "Clips in the usage guides" in `docs/development.md`.

use std::cell::RefCell;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, Event, FontId, Key, LayerId, Mesh, Modifiers, Order, OutputCommand, Painter, PointerButton,
    Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, emath::TSTransform, epaint::ClippedShape, pos2, text::CCursor, vec2,
};
use egui_kittest::TestRenderer;
use egui_kittest::wgpu::WgpuTestRenderer;
use egui_system_font_provider::SystemFontProvider;

use super::tests::{CMD, Home, Outside, key_event, release, text_in};
use super::{App, POLL, Paths};
use crate::i18n::{Language, t};
use crate::model::{Item, Status};
use crate::ui::icons::Icon;
use crate::ui::settings;

/// Width of the sidebar and height of the title bar in points.
const SIDEBAR: f32 = 170.0;
const TITLE_BAR: f32 = 28.0;
/// Pixels per point.
const SCALE: f32 = 2.0;
/// Time between frames in milliseconds.
const FRAME: u32 = 40;
/// How long the pressed keys stay visible, in seconds.
const KEYS_SHOWN: f64 = 0.9;
const PROMPT: &str = "❯";
/// Stands in for Claude Code, whatever its arguments: shows the text in `~/screens/<pid>` whenever that changes.
/// Starts no other program, so that it stays in the foreground.
const FAKE_CLAUDE: &str = r"emulate -R zsh
zmodload zsh/mapfile zsh/zselect
while true; do
    text=$mapfile[$HOME/screens/$$]
    if [[ $text != $shown ]]; then
        print -rn -- $'\e[H\e[2J\e[3J'$text
        shown=$text
    fi
    zselect -t 2
done
";

/// What a clip shows, and its size in points. Small, so that the text is readable at the width of a GitHub page.
#[derive(Clone, Copy)]
enum View {
    Window(Vec2),
    /// Without the sidebar and the title bar, so that changes to them do not date the clip.
    Terminal(Vec2),
}

type Script = fn(&mut Clip, Language);

/// Name, view and script of each clip.
const CLIPS: [(&str, View, Script); 12] = [
    ("panes", View::Window(vec2(760.0, 420.0)), panes),
    ("directories", View::Window(vec2(600.0, 340.0)), directories),
    ("sections", View::Window(vec2(600.0, 300.0)), sections),
    ("collapse", View::Window(vec2(600.0, 300.0)), collapse),
    ("move-tabs", View::Window(vec2(600.0, 300.0)), move_tabs),
    ("move-panes", View::Window(vec2(600.0, 300.0)), move_panes),
    ("agents", View::Window(vec2(600.0, 392.0)), agents),
    ("other-agents", View::Window(vec2(600.0, 300.0)), other_agents),
    ("select", View::Terminal(vec2(560.0, 260.0)), select),
    ("link", View::Terminal(vec2(560.0, 300.0)), link),
    ("font-size", View::Terminal(vec2(560.0, 300.0)), font_size),
    ("theme", View::Terminal(vec2(780.0, 600.0)), theme),
];

/// Generates all clips. Ignored, so that only the command in `docs/development.md` runs it.
#[test]
#[ignore = "writes docs/media"]
fn generate() {
    let media = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/media");
    std::fs::create_dir_all(&media).unwrap();
    // One after the other, because the language is global.
    for language in Language::ALL {
        for (name, view, script) in CLIPS {
            let mut clip = Clip::start(language, view);
            script(&mut clip, language);
            let file = format!("{name}.{}.webp", language.code());
            let bytes = clip.film.encode();
            println!("{file}: {:.1} s, {} KB", clip.time, bytes.len() / 1000);
            std::fs::write(media.join(file), bytes).unwrap();
        }
    }
}

/// Opens a terminal, splits it and switches between the panes.
fn panes(clip: &mut Clip, language: Language) {
    let readme = match language {
        Language::En => "A small web app.",
        Language::Ja => "小さな Web アプリです。",
    };
    let project = clip.home.0.join("my-app");
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::write(project.join("README.md"), format!("{readme}\n")).unwrap();
    std::fs::write(project.join("package.json"), "{}\n").unwrap();

    clip.pause(0.6);
    clip.shortcut("⌘T", CMD, Key::T);
    clip.pause(0.9);
    clip.enter("cd ~/my-app", |app| app.model.tabs[1].label() == "my-app");
    clip.pause(0.5);
    clip.shortcut("⌘D", CMD, Key::D);
    clip.pause(0.9);
    clip.enter("ls", |app| active_text(app).contains("package.json"));
    clip.pause(0.5);
    clip.shortcut("⌘[", CMD, Key::OpenBracket);
    clip.pause(0.9);
    // A wide character is followed by an empty cell.
    clip.enter("cat README.md", |app| active_text(app).contains(&readme[..3]));
    clip.pause(0.4);
    clip.click(pos2(640.0, 230.0));
    clip.pause(1.4);
}

/// Opens one of the last chosen directories with the keys, and another one with the pointer.
fn directories(clip: &mut Clip, _: Language) {
    for dir in ["work/site/docs", "my-app/docs", "work/api", "my-app"] {
        let dir = clip.home.0.join(dir);
        std::fs::create_dir_all(&dir).unwrap();
        clip.app.model.remember_dir(dir);
    }
    clip.go("notes");

    clip.pause(0.6);
    clip.show_keys("⌘O", KEYS_SHOWN);
    clip.run(vec![key_event(CMD, Key::O)]);
    clip.pause(1.1);
    clip.show_keys("↓", KEYS_SHOWN);
    clip.run(vec![key_event(Modifiers::NONE, Key::ArrowDown)]);
    clip.pause(0.9);
    clip.show_keys("Enter", KEYS_SHOWN);
    // `go` leaves the key down, and the menu ignores a key that is held down.
    clip.run(vec![release(Modifiers::NONE, Key::Enter), key_event(Modifiers::NONE, Key::Enter)]);
    clip.settle("the shell starts", |app| app.model.tabs.len() == 2 && active_text(app).contains("api"));
    clip.pause(1.2);
    let button = clip.icon(Icon::FolderOpen);
    clip.click(button);
    clip.pause(0.6);
    let entry = clip.find("~/work/site/docs").center();
    clip.click(entry);
    clip.settle("the shell starts", |app| app.model.tabs.len() == 3 && active_text(app).contains("docs"));
    clip.move_away();
    assert_eq!(clip.app.model.recent_dirs[0], clip.home.0.join("work/site/docs"));
    clip.pause(1.4);
}

/// Creates a section with another one in it, and opens a tab there.
fn sections(clip: &mut Clip, language: Language) {
    let work = work(language);
    clip.go("docs");
    std::fs::create_dir_all(clip.home.0.join("my-app")).unwrap();

    clip.pause(0.5);
    let button = clip.icon(Icon::FolderPlus);
    clip.click(button);
    clip.type_name(work);
    clip.click_section_button(work, 2);
    clip.type_name("Web");
    clip.click_section_button("Web", 1);
    clip.settle("the shell starts", |app| app.model.tabs.len() == 2 && active_text(app).contains(PROMPT));
    clip.pause(0.4);
    clip.enter("cd ~/my-app", |app| app.model.tabs[0].label() == "my-app");
    assert_eq!(clip.tree(), [work, " Web", "  my-app", "docs"]);
    clip.pause(1.4);
}

/// Collapses a section while an agent works in it, and expands it again.
fn collapse(clip: &mut Clip, language: Language) {
    let work = work(language);
    let [busy, question] = match language {
        Language::En => [
            "> Speed up the tests\n\n● Looking for the slow ones…\n",
            "> Speed up the tests\n\n● Delete one of them?\n\n❯ ",
        ],
        Language::Ja => {
            ["> テストを速くして\n\n● 遅いテストを探しています…\n", "> テストを速くして\n\n● 1 つ消しますか?\n\n❯ "]
        }
    };
    clip.fake_claude();
    clip.go("my-app");
    clip.prepare("claude", |app| app.model.active_pane().unwrap().agent);
    let agent = clip.foreground();
    clip.set_agent(agent, "busy", busy);
    for dir in ["api", "docs"] {
        clip.new_tab();
        clip.go(dir);
    }
    clip.add_section(work, &["my-app", "api"]);
    clip.app.model.select(1);

    clip.pause(1.0);
    let row = clip.row(work);
    clip.click(row);
    assert!(clip.app.model.sections[0].collapsed);
    clip.move_away();
    clip.pause(0.7);
    clip.set_agent(agent, "waiting", question);
    assert_eq!(clip.statuses(), [Status::Waiting]);
    clip.pause(1.0);
    clip.click(row);
    assert!(!clip.app.model.sections[0].collapsed);
    clip.move_away();
    clip.pause(1.2);
}

/// Drags a tab above another one and one into a section, then a section into another one.
fn move_tabs(clip: &mut Clip, language: Language) {
    let (work, blog) = (work(language), "Blog");
    clip.go("my-app");
    for dir in ["api", "posts", "docs"] {
        clip.new_tab();
        clip.go(dir);
    }
    clip.add_section(work, &["my-app", "api"]);
    clip.add_section(blog, &["posts"]);
    assert_eq!(clip.tree(), [work, " my-app", " api", blog, " posts", "docs"]);

    clip.pause(0.5);
    let above = clip.row("my-app") - vec2(0.0, 9.0);
    clip.drag("api", above);
    assert_eq!(clip.tree(), [work, " api", " my-app", blog, " posts", "docs"]);
    let onto = clip.row(work);
    clip.drag("docs", onto);
    assert_eq!(clip.tree(), [work, " api", " my-app", " docs", blog, " posts"]);
    let onto = clip.row(work);
    clip.drag(blog, onto);
    assert_eq!(clip.tree(), [work, &format!(" {blog}"), "  posts", " api", " my-app", " docs"]);
    clip.pause(1.0);
}

/// Drags the active pane to another tab, and from there to a section.
fn move_panes(clip: &mut Clip, language: Language) {
    let work = work(language);
    clip.go("my-app");
    clip.new_tab();
    clip.go("api");
    clip.run(vec![key_event(CMD, Key::Num1)]);
    clip.settle("the first tab shows", |app| app.model.active == 0);
    clip.run(vec![key_event(CMD, Key::D)]);
    clip.settle("the shell starts", |app| app.model.tabs[0].panes.len() == 2 && active_text(app).contains(PROMPT));
    std::fs::create_dir_all(clip.home.0.join("logs")).unwrap();
    std::fs::write(clip.home.0.join("logs/today.log"), "GET /items 200\nGET /about 200\n").unwrap();
    clip.go("logs");
    clip.prepare("cat today.log", |app| active_text(app).contains("/about"));
    // Otherwise the tabs would be called like their active pane.
    for (i, name) in ["my-app", "api"].into_iter().enumerate() {
        let tab = clip.app.model.tabs[i].id;
        clip.app.model.rename_tab(tab, name);
    }
    clip.add_section(work, &[]);
    let panes = |clip: &Clip| clip.app.model.tabs.iter().map(|tab| tab.panes.len()).collect::<Vec<_>>();
    let moved = clip.app.model.active_term();

    clip.pause(1.0);
    let onto = clip.row("api");
    clip.drag("logs", onto);
    assert_eq!(panes(clip), [1, 2]);
    clip.pause(0.8);
    let onto = clip.row(work);
    clip.drag("logs", onto);
    assert_eq!((panes(clip), clip.tree()), (vec![1, 1, 1], [work, " logs", "my-app", "api"].map(String::from).into()));
    assert_eq!(clip.app.model.active_term(), moved);
    clip.pause(1.4);
}

/// Name of a section.
fn work(language: Language) -> &'static str {
    match language {
        Language::En => "Work",
        Language::Ja => "仕事",
    }
}

/// Shows three agents at work. One needs an answer and gets it after a click, and another one finishes.
/// Also in the README, so it shows a section too.
fn agents(clip: &mut Clip, language: Language) {
    let [search, search_done, tests, question, answered, guide] = match language {
        Language::En => [
            "> Add a search box to the list\n\n● I'll add it above the list.\n  Writing src/search.js…\n",
            "> Add a search box to the list\n\n● Done. Type in the box to filter the list.\n\n❯ ",
            "> Speed up the tests\n\n● Looking for the slow ones…\n",
            "> Speed up the tests\n\n● Two tests check the same thing.\n\n  \x1b[1mDelete one of them?\x1b[0m\n  1. Yes\n  2. No\n\n❯ ",
            "> Speed up the tests\n\n● Two tests check the same thing.\n  Deleting one of them…\n",
            "> Check the spelling\n\n● Done. Everything is correct.\n\n❯ ",
        ],
        Language::Ja => [
            "> 一覧に検索欄を付けて\n\n● 一覧の上に付けます。\n  src/search.js を書いています…\n",
            "> 一覧に検索欄を付けて\n\n● できました。入力すると一覧を絞り込めます。\n\n❯ ",
            "> テストを速くして\n\n● 遅いテストを探しています…\n",
            "> テストを速くして\n\n● 同じことを確かめるテストが 2 つあります。\n\n  \x1b[1m片方を消しますか?\x1b[0m\n  1. はい\n  2. いいえ\n\n❯ ",
            "> テストを速くして\n\n● 同じことを確かめるテストが 2 つあります。\n  片方を消しています…\n",
            "> 誤字を確認して\n\n● 確認しました。誤字はありません。\n\n❯ ",
        ],
    };
    clip.fake_claude();
    let [app, api, _] =
        [("my-app", "busy", search), ("api", "busy", tests), ("docs", "idle", guide)].map(|(dir, status, screen)| {
            if dir != "my-app" {
                clip.new_tab();
            }
            std::fs::create_dir_all(clip.home.0.join(dir)).unwrap();
            clip.prepare(&format!("cd ~/{dir} && claude"), |app| app.model.active_pane().unwrap().agent);
            let pid = clip.foreground();
            clip.set_agent(pid, status, screen);
            pid
        });
    clip.add_section(work(language), &["my-app"]);
    clip.run(vec![key_event(CMD, Key::Num1)]);
    clip.settle("the first tab shows", |app| app.model.active == 0);
    assert_eq!(clip.statuses(), [Status::Working, Status::Working, Status::Idle]);

    clip.pause(1.4);
    clip.set_agent(api, "waiting", question);
    assert_eq!(clip.statuses(), [Status::Working, Status::Waiting, Status::Idle]);
    clip.pause(1.3);
    // The last one is in the list of agents.
    let row = clip.find("api").center();
    clip.click(row);
    assert_eq!(clip.app.model.active, 1);
    clip.move_away();
    clip.pause(1.0);
    clip.type_answer();
    clip.set_agent(api, "busy", answered);
    clip.pause(1.3);
    clip.set_agent(app, "idle", search_done);
    assert_eq!(clip.statuses(), [Status::Idle, Status::Working, Status::Idle]);
    clip.pause(1.8);
}

/// Shows two agents that run outside cabostty, and opens the one in the background.
fn other_agents(clip: &mut Clip, language: Language) {
    let (background, terminal, [question, answered]) = match language {
        Language::En => (
            "Fix the login",
            "Update the guide",
            [
                "> Fix the login\n\n● The session ends too early.\n\n  \x1b[1mKeep it for a day?\x1b[0m\n  1. Yes\n  2. No\n\n❯ ",
                "> Fix the login\n\n● The session ends too early.\n  Changing it to a day…\n",
            ],
        ),
        Language::Ja => (
            "ログインを直す",
            "ガイドを更新",
            [
                "> ログインを直して\n\n● セッションが早く切れています。\n\n  \x1b[1m1 日に延ばしますか?\x1b[0m\n  1. はい\n  2. いいえ\n\n❯ ",
                "> ログインを直して\n\n● セッションが早く切れています。\n  1 日に延ばしています…\n",
            ],
        ),
    };
    clip.fake_claude();
    clip.project(&[("README.md", ""), ("package.json", ""), ("src/index.js", "")]);
    clip.prepare("ls", |app| active_text(app).contains("package.json"));
    let api = clip.home.0.join("api");
    std::fs::create_dir_all(&api).unwrap();
    // The time of the start sets the order.
    let session = |status: &str| {
        let cwd = api.display();
        format!(
            r#""jobId":"5c128f21","name":"{background}","kind":"bg","status":"{status}","cwd":"{cwd}","startedAt":99999999999998"#
        )
    };
    let agent = Outside::start(&clip.home, &session("busy"));
    let other = format!(r#""name":"{terminal}","kind":"interactive","status":"idle","startedAt":99999999999999"#);
    let _other = Outside::start(&clip.home, &other);
    clip.settle("both are listed", |app| app.model.others.len() == 2);

    clip.pause(1.4);
    clip.home.write_session(agent.pid(), &session("waiting"));
    clip.settle("it needs an answer", |app| app.model.others[0].status == Some(Status::Waiting));
    clip.pause(1.3);
    let row = clip.find(background).center();
    clip.click(row);
    clip.settle("it is attached", |app| app.model.active_pane().unwrap().agent);
    assert_eq!((clip.app.model.tabs.len(), clip.app.model.others.len()), (2, 1));
    clip.move_away();
    clip.pause(0.8);
    let pid = clip.foreground();
    clip.show_screen(pid, question);
    clip.pause(1.5);
    clip.type_answer();
    clip.home.write_session(agent.pid(), &session("busy"));
    clip.show_screen(pid, answered);
    assert_eq!(clip.statuses(), [Status::Working]);
    clip.pause(1.8);
}

/// Selects by dragging, with a double-click and with a triple-click, then copies the line and pastes it.
fn select(clip: &mut Clip, language: Language) {
    let (steps, dragged, [drag, double, triple]) = match language {
        Language::En => (
            "1. Update the version in package.json\n2. Check the files with this command:",
            ("Update", 18),
            ["Drag", "Double-click", "Triple-click"],
        ),
        Language::Ja => (
            "1. package.json のバージョンを上げる\n2. 次のコマンドでファイルを確かめる",
            ("package.json", 25),
            ["ドラッグ", "ダブルクリック", "トリプルクリック"],
        ),
    };
    clip.project(&[("release.txt", &format!("{steps}\n\nls src\n")), ("src/index.js", ""), ("src/style.css", "")]);
    clip.prepare("cat release.txt", |app| active_text(app).contains("ls src"));

    clip.pause(0.4);
    let (text, columns) = dragged;
    let start = clip.find(text);
    let cell = start.width() / text.len() as f32;
    clip.glide(start.left_center() + vec2(1.0, 0.0));
    clip.show_keys(drag, 1.2);
    clip.press(true);
    clip.glide(start.left_center() + vec2(cell * columns as f32 - 1.0, 0.0));
    clip.press(false);
    clip.pause(0.7);
    for (text, label, clicks) in [("package.json", double, 2), ("src", triple, 3)] {
        let at = clip.find(text).center();
        clip.glide(at);
        clip.show_keys(label, KEYS_SHOWN);
        for _ in 0..clicks {
            clip.press(true);
            clip.press(false);
        }
        clip.pause(0.8);
    }
    clip.show_keys("⌘C", KEYS_SHOWN);
    clip.run(vec![Event::Copy]);
    let copied = clip.copied.take().expect("⌘C copies");
    assert_eq!(copied.trim_end(), "ls src");
    clip.pause(1.0);
    clip.show_keys("⌘V", KEYS_SHOWN);
    clip.run(vec![Event::Paste(copied)]);
    clip.settle("the text is pasted", |app| active_text(app).matches("ls src").count() == 2);
    clip.pause(1.0);
    clip.run(vec![key_event(Modifiers::NONE, Key::Enter)]);
    clip.settle("the pasted command runs", |app| active_text(app).contains("index.js"));
    clip.pause(1.3);
}

/// Opens a link with ⌘click.
fn link(clip: &mut Clip, language: Language) {
    const URL: &str = "https://example.com/my-app";
    let (readme, click) = match language {
        Language::En => ("A small web app.\nThe guide is at", "⌘click"),
        Language::Ja => ("小さな Web アプリです。\n使い方:", "⌘クリック"),
    };
    clip.project(&[("README.md", &format!("{readme} {URL}\n"))]);
    clip.prepare("cat README.md", |app| active_text(app).contains(URL));

    clip.pause(0.7);
    let at = clip.find(URL).center();
    clip.glide(at);
    clip.pause(0.6);
    clip.show_keys("⌘", 1.0);
    clip.modifiers = CMD;
    clip.frame(vec![Event::ModifiersChanged(CMD)]);
    clip.pause(1.0);
    clip.show_keys(click, KEYS_SHOWN);
    clip.press(true);
    clip.pause(0.1);
    clip.press(false);
    clip.pause(0.6);
    let opened = clip.opened.take();
    assert_eq!(opened.as_deref(), Some(URL));
    clip.browser = opened;
    clip.modifiers = Modifiers::NONE;
    clip.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
    clip.pause(2.2);
}

/// Makes the text larger and smaller, and goes back to the size in the settings.
fn font_size(clip: &mut Clip, language: Language) {
    let readme = match language {
        Language::En => "A small web app.",
        Language::Ja => "小さな Web アプリです。",
    };
    clip.project(&[("README.md", &format!("{readme}\n")), ("package.json", ""), ("src/index.js", "")]);
    clip.prepare("ls", |app| active_text(app).contains("package.json"));
    clip.prepare("cat README.md", |app| active_text(app).contains(&readme[..3]));

    clip.pause(0.8);
    for (keys, key, times) in [("⌘+", Key::Plus, 6), ("⌘-", Key::Minus, 9), ("⌘0", Key::Num0, 1)] {
        for _ in 0..times {
            clip.shortcut(keys, CMD, key);
            clip.pause(0.24);
        }
        clip.pause(0.9);
    }
    assert_eq!(clip.app.zoom, 0.0);
}

/// Opens the settings and switches between themes.
fn theme(clip: &mut Clip, _: Language) {
    let log = "\x1b[1mapi\x1b[0m\n  \x1b[32mpass\x1b[0m lists all items\n  \x1b[32mpass\x1b[0m adds an item\n\
               \x1b[1mpages\x1b[0m\n  \x1b[32mpass\x1b[0m shows the start page\n  \x1b[31mfail\x1b[0m shows an error\n\
               \x20   \x1b[36msrc/pages.js\x1b[0m:\x1b[33m42\x1b[0m\n\
               \x20   \x1b[31m- expected 404\x1b[0m\n    \x1b[32m+ received 200\x1b[0m\n\n\
               \x1b[35m4 tests\x1b[0m, \x1b[32m3 passed\x1b[0m, \x1b[31m1 failed\x1b[0m\n";
    clip.project(&[("test.log", log), ("src/pages.js", "")]);
    clip.prepare("cat test.log", |app| active_text(app).contains("1 failed"));
    clip.prepare("ls", |app| active_text(app).matches("test.log").count() == 2);

    clip.pause(0.6);
    clip.shortcut("⌘,", CMD, Key::Comma);
    clip.pause(0.8);
    let page = clip.find(t!("settings.colors")).center();
    clip.click(page);
    clip.pause(0.4);
    for name in ["Dracula", "Gruvbox Dark", "Catppuccin Latte"] {
        let card = clip.find(name).center();
        clip.click(card);
        clip.pause(0.9);
        let theme = crate::themes::THEMES.iter().find(|theme| theme.name == name).unwrap();
        assert!(theme.matches(&clip.app.config.style.colors), "{name}");
    }
    clip.pause(0.4);
}

fn active_text(app: &App) -> String {
    text_in(&app.sessions[&app.model.active_term().unwrap()])
}

/// The settings, which are a window of their own. The clip shows them over the terminal.
#[derive(Default)]
struct SettingsWindow {
    /// Where it is in the main window. None while it is closed.
    rect: Option<Rect>,
    /// Input for the next frame.
    input: egui::RawInput,
    /// What the last frame drew, in the coordinates of the main window.
    shapes: Vec<ClippedShape>,
    textures: egui::TexturesDelta,
}

/// The app being recorded.
struct Clip {
    app: App,
    ctx: egui::Context,
    renderer: WgpuTestRenderer,
    /// Size of the main window.
    size: Vec2,
    /// The part of the main window that the clip shows.
    crop: Rect,
    settings: Rc<RefCell<SettingsWindow>>,
    /// Time in the clip in seconds. It stands still while waiting for the shells, so that their speed does not show.
    time: f64,
    pointer: Pos2,
    pressed: bool,
    modifiers: Modifiers,
    /// Keys to show, and until when.
    keys: Option<(&'static str, f64)>,
    /// What the app drew last.
    shapes: Vec<ClippedShape>,
    /// Text the app copied.
    copied: Option<String>,
    /// Link the app opened.
    opened: Option<String>,
    /// Address in the browser over the terminal, if it is open.
    browser: Option<String>,
    film: Film,
    // Dropped last, after the shells.
    home: Home,
}

impl Clip {
    /// Starts the app with a temporary home and a shell that ignores the configuration of the user.
    fn start(language: Language, view: View) -> Self {
        let (size, crop) = match view {
            View::Window(size) => (size, Rect::from_min_size(Pos2::ZERO, size)),
            View::Terminal(size) => {
                // One more for the line beside the sidebar.
                let corner = vec2(SIDEBAR + 1.0, TITLE_BAR);
                (corner + size, Rect::from_min_size(corner.to_pos2(), size))
            }
        };
        let home = Home::new("clips");
        home.configure(&format!(
            "[general]\nlanguage = \"{}\"\n[layout]\nsidebar_width = {SIDEBAR}\n[colors]\nbackground_opacity = 1.0",
            language.code()
        ));
        let shell = home.0.join("shell");
        let script = format!(
            "#!/bin/sh\nexec /usr/bin/env -i HOME='{0}' PATH='{0}/bin':/usr/bin:/bin TERM=\"$TERM\" LANG=en_US.UTF-8 CLICOLOR=1 \\\n\
             PS1='%F{{blue}}%1~%f %F{{green}}{PROMPT}%f ' /bin/zsh -f\n",
            home.0.display()
        );
        std::fs::write(&shell, script).unwrap();
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();

        let ctx = egui::Context::default();
        // eframe adds this in the real app. Without it, characters that no other font has are missing.
        let fonts = SystemFontProvider::new().with_locale(Some(language.code()));
        ctx.add_font_provider(Arc::new(fonts));
        let settings = Rc::default();
        show_settings_in(&ctx, &settings, crop);
        let paths = Paths { home: Some(home.0.clone()), claude: Some(home.0.join(".claude")), shell: Some(shell) };
        let app = App::start(&ctx, paths);
        let mut clip = Self {
            app,
            ctx,
            renderer: WgpuTestRenderer::new(),
            size,
            crop,
            settings,
            time: 0.0,
            pointer: resting_place(crop),
            pressed: false,
            modifiers: Modifiers::NONE,
            keys: None,
            shapes: vec![],
            copied: None,
            opened: None,
            browser: None,
            film: Film::default(),
            home,
        };
        clip.run(vec![Event::PointerMoved(clip.pointer)]);
        clip.settle("the shell starts", |app| active_text(app).contains(PROMPT));
        clip
    }

    /// Runs one frame of the app and draws the pointer and the keys over it.
    fn run(&mut self, events: Vec<Event>) -> egui::FullOutput {
        let (mut main, mut over) = (events, vec![]);
        if let Some(rect) = self.settings.borrow().rect.filter(|rect| rect.contains(self.pointer)) {
            for event in std::mem::take(&mut main) {
                match event {
                    Event::PointerMoved(pos) => {
                        main.push(Event::PointerGone);
                        over.push(Event::PointerMoved(pos - rect.min.to_vec2()));
                    }
                    Event::PointerButton { pos, button, pressed, modifiers } => {
                        let pos = pos - rect.min.to_vec2();
                        over.push(Event::PointerButton { pos, button, pressed, modifiers });
                    }
                    event => main.push(event),
                }
            }
        }
        let input = |events| egui::RawInput { time: Some(self.time), events, ..Default::default() };
        self.settings.borrow_mut().input = input(over);
        let mut raw = input(main);
        raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, self.size));
        raw.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(SCALE);

        let keys = self.keys.filter(|(_, until)| self.time < *until).map(|(keys, _)| keys);
        let (app, pointer, pressed, crop) = (&mut self.app, self.pointer, self.pressed, self.crop);
        let (settings, browser) = (&self.settings, self.browser.as_deref());
        let mut output = self.ctx.run_ui(raw, |ui| {
            // Drawn again below if they are still open.
            settings.borrow_mut().rect = None;
            app.step(ui.ctx());
            app.show(ui);
            let painter = ui.ctx().layer_painter(LayerId::new(Order::Debug, egui::Id::unique("clip")));
            draw_window_buttons(&painter, Pos2::ZERO, [0xff5f57, 0xfebc2e, 0x28c840]);
            let settings = settings.borrow();
            if let Some(rect) = settings.rect {
                draw_shadow(&painter, rect);
                for ClippedShape { clip_rect, shape, .. } in &settings.shapes {
                    painter.with_clip_rect(*clip_rect).add(shape.clone());
                }
                // It cannot be minimized or maximized.
                draw_window_buttons(&painter, rect.min, [0xff5f57, 0x808080, 0x808080]);
                let border = Stroke::new(1.0, Color32::from_gray(110));
                painter.rect_stroke(rect, 0.0, border, StrokeKind::Outside);
            }
            if let Some(url) = browser {
                draw_browser(&painter, crop, url);
            }
            if let Some(keys) = keys {
                draw_keys(&painter, crop, keys);
            }
            draw_pointer(&painter, pointer, pressed);
        });
        // The settings were drawn first.
        self.renderer.handle_delta(&mut self.settings.borrow_mut().textures);
        self.renderer.handle_delta(&mut output.textures_delta);
        self.shapes.clone_from(&output.shapes);
        for command in &output.platform_output.commands {
            match command {
                OutputCommand::CopyText(text) => self.copied = Some(text.clone()),
                OutputCommand::OpenUrl(open) => self.opened = Some(open.url.clone()),
                _ => {}
            }
        }
        output
    }

    /// Runs one frame and adds it to the clip.
    fn frame(&mut self, events: Vec<Event>) {
        let output = self.run(events);
        let image = self.renderer.render(&self.ctx, &output).unwrap();
        let [left, top, width, height] =
            [self.crop.left(), self.crop.top(), self.crop.width(), self.crop.height()].map(|n| (n * SCALE) as usize);
        let rows = image.as_raw().chunks(image.width() as usize * 4).skip(top).take(height);
        // Row by row, which is much faster than byte by byte in a debug build.
        let rgba = rows.map(|row| &row[left * 4..(left + width) * 4]).collect::<Vec<_>>().concat();
        self.film.add(width as u32, height as u32, rgba);
        self.time += f64::from(FRAME) / 1000.0;
    }

    fn pause(&mut self, seconds: f64) {
        let end = self.time + seconds;
        while self.time < end {
            self.frame(vec![]);
        }
    }

    /// Waits until `ok`, without recording.
    fn wait(&mut self, what: &str, ok: impl Fn(&App) -> bool) {
        let end = Instant::now() + Duration::from_secs(30);
        while !ok(&self.app) {
            assert!(Instant::now() < end, "timeout: {what}\n{}", active_text(&self.app));
            std::thread::sleep(Duration::from_millis(10));
            self.app.last_poll -= POLL;
            self.run(vec![]);
        }
    }

    /// Waits until `ok` and until no terminal changes any more, without recording.
    fn settle(&mut self, what: &str, ok: impl Fn(&App) -> bool) {
        self.wait(what, ok);
        let texts = |app: &App| {
            let mut texts: Vec<_> = app.sessions.iter().map(|(&id, session)| (id, text_in(session))).collect();
            texts.sort();
            texts
        };
        let mut last = texts(&self.app);
        let mut since = Instant::now();
        while since.elapsed() < Duration::from_millis(400) {
            std::thread::sleep(Duration::from_millis(10));
            self.app.last_poll -= POLL;
            self.run(vec![]);
            let now = texts(&self.app);
            if now != last {
                (last, since) = (now, Instant::now());
            }
        }
    }

    /// Creates files in `~/my-app` and goes there, without recording.
    fn project(&mut self, files: &[(&str, &str)]) {
        let project = self.home.0.join("my-app");
        for (name, text) in files {
            let file = project.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        self.go("my-app");
    }

    /// Goes to a directory in the home and clears the terminal, without recording.
    fn go(&mut self, dir: &str) {
        std::fs::create_dir_all(self.home.0.join(dir)).unwrap();
        // Also clears the scrollback, because a smaller font would show it.
        self.prepare(&format!(r"cd ~/{dir} && printf '\033[H\033[2J\033[3J'"), |app| {
            let tab = &app.model.tabs[app.model.active];
            tab.label() == dir && active_text(app).trim_start().starts_with(dir)
        });
    }

    /// Opens a terminal in a new tab, without recording.
    fn new_tab(&mut self) {
        self.run(vec![key_event(CMD, Key::T)]);
        self.settle("the shell starts", |app| active_text(app).contains(PROMPT));
    }

    /// Adds a section with these tabs, without recording.
    fn add_section(&mut self, name: &str, tabs: &[&str]) {
        let model = &mut self.app.model;
        let section = model.add_section(None, name);
        for name in tabs {
            let tab = model.tabs.iter().find(|tab| tab.label() == *name).unwrap().id;
            model.move_tab(tab, Some(section), None);
        }
        self.run(vec![]);
    }

    /// The sections and tabs in the sidebar, with one space per level.
    fn tree(&self) -> Vec<String> {
        let name = |item| match item {
            Item::Section(section) => section.name.clone(),
            Item::Tab(_, tab) => tab.label().to_owned(),
        };
        self.app.model.tree().into_iter().map(|(depth, item)| " ".repeat(depth) + &name(item)).collect()
    }

    /// Runs a command without recording.
    fn prepare(&mut self, command: &str, done: impl Fn(&App) -> bool) {
        self.run(vec![Event::Text(command.into()), key_event(Modifiers::NONE, Key::Enter)]);
        self.settle(command, done);
    }

    /// Puts a stand-in for `claude` first in the `PATH` of the shells. The real one is not in it.
    fn fake_claude(&self) {
        for dir in ["bin", "screens"] {
            std::fs::create_dir_all(self.home.0.join(dir)).unwrap();
        }
        // Symlink instead of copying: macOS kills copied system binaries. Unlike with a script, the process is
        // called `claude`. It runs this file first, and the shells in the panes ignore it.
        std::os::unix::fs::symlink("/bin/zsh", self.home.0.join("bin/claude")).unwrap();
        std::fs::write(self.home.0.join(".zshenv"), FAKE_CLAUDE).unwrap();
    }

    /// Process in the foreground of the active pane.
    fn foreground(&self) -> i32 {
        self.app.sessions[&self.app.model.active_term().unwrap()].foreground_pid().unwrap()
    }

    /// What the agents in the panes are doing.
    fn statuses(&self) -> Vec<Status> {
        self.app.model.agents().map(|(_, pane)| pane.status.unwrap()).collect()
    }

    /// Lets the stand-in with this `pid` show `text`, without recording.
    fn show_screen(&mut self, pid: i32, text: &str) {
        // In one step, so that the stand-in never reads half of it.
        let file = self.home.0.join(format!("screens/{pid}"));
        std::fs::write(file.with_extension("new"), text).unwrap();
        std::fs::rename(file.with_extension("new"), file).unwrap();
        let first = text.lines().next().unwrap().replace(' ', "");
        let last = text.lines().rfind(|line| line.chars().any(char::is_alphanumeric)).unwrap().replace(' ', "");
        self.settle(text, |app| {
            app.sessions.values().any(|session| {
                // Wide characters are followed by an empty cell.
                let shown = text_in(session).replace(' ', "");
                shown.contains(&first) && shown.contains(&last)
            })
        });
    }

    /// Changes the status and the text of a stand-in in a pane, without recording.
    fn set_agent(&mut self, pid: i32, status: &str, text: &str) {
        let id = format!("{pid:08x}-0000-4000-8000-000000000000");
        self.home.write_session(pid, &format!(r#""sessionId":"{id}","kind":"interactive","status":"{status}""#));
        self.show_screen(pid, text);
    }

    /// Types the answer to the question in the active pane.
    fn type_answer(&mut self) {
        self.run(vec![Event::Text("1".into())]);
        self.settle("the answer is typed", |app| active_text(app).contains(&format!("{PROMPT} 1")));
        self.pause(0.6);
    }

    /// Where the app last drew this text. The terminal draws each word on its own.
    fn find(&self, text: &str) -> Rect {
        let find = |clipped: &ClippedShape| {
            let Shape::Text(shape) = &clipped.shape else { return None };
            let before = &shape.galley.text()[..shape.galley.text().find(text)?];
            let start = before.chars().count();
            let at = |index| shape.galley.pos_from_cursor(CCursor::new(index)).translate(shape.pos.to_vec2());
            Some(at(start).union(at(start + text.chars().count())))
                .filter(|rect| clipped.clip_rect.contains_rect(*rect))
        };
        // The top one is last.
        self.shapes.iter().rev().find_map(find).unwrap_or_else(|| panic!("{text} is not visible"))
    }

    fn icon(&self, icon: Icon) -> Pos2 {
        self.find(&icon.glyph().to_string()).center()
    }

    /// Middle of the first row in the sidebar with this name.
    fn row(&self, name: &str) -> Pos2 {
        let sidebar = Rect::from_min_max(pos2(0.0, TITLE_BAR), pos2(SIDEBAR, self.size.y));
        let find = |clipped: &ClippedShape| {
            let Shape::Text(shape) = &clipped.shape else { return None };
            let rect = shape.visual_bounding_rect();
            (shape.galley.text() == name && sidebar.contains_rect(rect)).then(|| rect.center())
        };
        self.shapes.iter().find_map(find).unwrap_or_else(|| panic!("{name} is not in the sidebar"))
    }

    /// Clicks a button on the row of a section, counted from the right.
    fn click_section_button(&mut self, name: &str, slot: u8) {
        // The sidebar has a margin.
        let right = SIDEBAR - 8.0;
        let at = pos2(right - 12.0 - 18.0 * f32::from(slot), self.row(name).y);
        self.click(at);
    }

    /// Types the name of a new section.
    fn type_name(&mut self, name: &str) {
        assert!(self.app.rename.is_some());
        self.pause(0.4);
        for c in name.chars() {
            self.run(vec![Event::Text(c.into())]);
            self.pause(0.1);
        }
        self.pause(0.2);
        self.run(vec![key_event(Modifiers::NONE, Key::Enter)]);
        self.pause(0.3);
        assert!(self.app.rename.is_none());
    }

    /// Moves the pointer off the sidebar, where it would cover names and show hints.
    fn move_away(&mut self) {
        self.glide(resting_place(self.crop));
    }

    /// Drags the row with this name in the sidebar to `to`.
    fn drag(&mut self, name: &str, to: Pos2) {
        let from = self.row(name);
        self.glide(from);
        self.press(true);
        self.pause(0.1);
        self.glide(to);
        self.pause(0.3);
        self.press(false);
        self.move_away();
    }

    fn show_keys(&mut self, keys: &'static str, seconds: f64) {
        self.keys = Some((keys, self.time + seconds));
    }

    /// Presses a shortcut and shows it as `keys`.
    fn shortcut(&mut self, keys: &'static str, modifiers: Modifiers, key: Key) {
        self.show_keys(keys, KEYS_SHOWN);
        self.run(vec![key_event(modifiers, key)]);
        self.settle(keys, |app| active_text(app).contains(PROMPT));
    }

    /// Types a command into the active terminal and waits for its result.
    fn enter(&mut self, command: &str, done: impl Fn(&App) -> bool) {
        for (i, c) in command.char_indices() {
            self.run(vec![Event::Text(c.into())]);
            let typed = format!("{PROMPT} {}", &command[..i + c.len_utf8()]);
            self.wait(&typed, |app| active_text(app).contains(&typed));
            self.pause(0.04);
        }
        self.pause(0.2);
        self.run(vec![key_event(Modifiers::NONE, Key::Enter)]);
        self.settle(command, done);
    }

    /// Moves the pointer to `to`.
    fn glide(&mut self, to: Pos2) {
        const STEPS: u8 = 14;
        let from = self.pointer;
        for step in 1..=STEPS {
            let t = f32::from(step) / f32::from(STEPS);
            self.pointer = from.lerp(to, t * t * (3.0 - 2.0 * t));
            self.frame(vec![Event::PointerMoved(self.pointer)]);
        }
        self.pause(0.15);
    }

    /// Presses or releases the mouse button, for long enough to see it and short enough for a double-click.
    fn press(&mut self, pressed: bool) {
        self.pressed = pressed;
        let (pos, button, modifiers) = (self.pointer, PointerButton::Primary, self.modifiers);
        self.frame(vec![Event::PointerButton { pos, button, pressed, modifiers }]);
        self.frame(vec![]);
    }

    /// Moves the pointer to `to` and clicks.
    fn click(&mut self, to: Pos2) {
        self.glide(to);
        for pressed in [true, false] {
            self.press(pressed);
            self.pause(0.11);
        }
    }
}

/// Where the pointer does not cover text.
fn resting_place(crop: Rect) -> Pos2 {
    crop.min + crop.size() * vec2(0.55, 0.62)
}

/// Runs the settings as a window at the right of `crop`, like eframe does with a real one.
fn show_settings_in(ctx: &egui::Context, window: &Rc<RefCell<SettingsWindow>>, crop: Rect) {
    let window = window.clone();
    let rect = Align2::RIGHT_CENTER.align_size_within_rect(settings::SIZE.into(), crop.shrink(20.0));
    ctx.set_embed_viewports(false);
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        // Not borrowed while the window runs.
        let mut input = std::mem::take(&mut window.borrow_mut().input);
        input.viewport_id = viewport.ids.this;
        input.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, rect.size()));
        let info = egui::ViewportInfo {
            parent: Some(viewport.ids.parent),
            native_pixels_per_point: Some(SCALE),
            ..Default::default()
        };
        input.viewports = std::iter::once((viewport.ids.this, info)).collect();
        let mut output = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
        let move_there = TSTransform::from_translation(rect.min.to_vec2());
        output.shapes.iter_mut().for_each(|shape| shape.transform(move_there));
        let mut window = window.borrow_mut();
        window.rect = Some(rect);
        window.shapes = output.shapes;
        window.textures.append(output.textures_delta);
    });
}

/// macOS draws these in the real window.
fn draw_window_buttons(painter: &Painter, corner: Pos2, colors: [u32; 3]) {
    for (x, color) in [14.0, 34.0, 54.0].into_iter().zip(colors) {
        let [_, r, g, b] = u32::to_be_bytes(color);
        painter.circle_filled(corner + vec2(x, 14.0), 6.0, Color32::from_rgb(r, g, b));
    }
}

fn draw_shadow(painter: &Painter, rect: Rect) {
    let shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(110) };
    painter.add(shadow.as_shape(rect, 0.0));
}

/// Draws a simple browser, because the link opens outside the app.
fn draw_browser(painter: &Painter, crop: Rect, url: &str) {
    let rect = Align2::RIGHT_BOTTOM.align_size_within_rect(vec2(400.0, 200.0), crop.shrink(20.0));
    draw_shadow(painter, rect);
    painter.rect_filled(rect, 0.0, Color32::WHITE);
    painter.rect_filled(rect.with_max_y(rect.top() + 32.0), 0.0, Color32::from_gray(222));
    draw_window_buttons(painter, rect.min + vec2(0.0, 2.0), [0xff5f57, 0xfebc2e, 0x28c840]);
    let address = Rect::from_min_max(rect.min + vec2(76.0, 5.0), pos2(rect.right() - 12.0, rect.top() + 27.0));
    painter.rect_filled(address, 6.0, Color32::WHITE);
    let (at, font) = (address.left_center() + vec2(10.0, 0.0), FontId::proportional(14.0));
    painter.text(at, Align2::LEFT_CENTER, url, font, Color32::from_gray(40));
    // A page without words.
    for (y, width, height, gray) in [(54.0, 150.0, 16.0, 120), (88.0, 340.0, 8.0, 205), (106.0, 310.0, 8.0, 205)] {
        let line = Rect::from_min_size(rect.min + vec2(24.0, y), vec2(width, height));
        painter.rect_filled(line, 3.0, Color32::from_gray(gray));
    }
}

fn draw_keys(painter: &Painter, crop: Rect, keys: &str) {
    let text = painter.layout_no_wrap(keys.into(), FontId::proportional(30.0), Color32::WHITE);
    let rect =
        Align2::CENTER_BOTTOM.anchor_size(crop.center_bottom() - vec2(0.0, 24.0), text.size() + vec2(32.0, 16.0));
    painter.rect(
        rect,
        12.0,
        Color32::from_black_alpha(210),
        Stroke::new(1.0, Color32::from_white_alpha(90)),
        StrokeKind::Inside,
    );
    painter.galley(rect.center() - text.size() / 2.0, text, Color32::WHITE);
}

/// Draws an arrow like the one of macOS, with a ring while the button is pressed.
fn draw_pointer(painter: &Painter, tip: Pos2, pressed: bool) {
    if pressed {
        painter.circle(tip, 14.0, Color32::from_white_alpha(50), Stroke::new(2.0, Color32::from_white_alpha(180)));
    }
    let points = [vec2(0.0, 0.0), vec2(0.0, 17.0), vec2(4.5, 13.0), vec2(12.0, 12.0)].map(|offset| tip + offset);
    // Two triangles, because egui fills only convex paths.
    let mut fill = Mesh::default();
    for point in points {
        fill.colored_vertex(point, Color32::BLACK);
    }
    fill.add_triangle(0, 1, 2);
    fill.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(fill));
    painter.add(Shape::closed_line(points.to_vec(), Stroke::new(1.5, Color32::WHITE)));
}

/// Frames of an animated WebP. Keeps only what changed from one frame to the next.
#[derive(Default)]
struct Film {
    width: u32,
    height: u32,
    /// The last frame, as RGBA.
    last: Vec<u8>,
    frames: Vec<Change>,
}

/// A rectangle that replaces a part of the frame before.
struct Change {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    /// Milliseconds.
    duration: u32,
}

impl Film {
    fn add(&mut self, width: u32, height: u32, rgba: Vec<u8>) {
        let (mut left, mut top, mut right, mut bottom) = (0, 0, width, height);
        if self.frames.is_empty() {
            (self.width, self.height) = (width, height);
        } else {
            assert_eq!((width, height), (self.width, self.height));
            (left, top, right, bottom) = (width, height, 0, 0);
            for (i, _) in rgba.chunks(4).zip(self.last.chunks(4)).enumerate().filter(|(_, (new, old))| new != old) {
                let (x, y) = (i as u32 % width, i as u32 / width);
                (left, top) = (left.min(x), top.min(y));
                (right, bottom) = (right.max(x + 1), bottom.max(y + 1));
            }
            if right == 0 {
                self.frames.last_mut().unwrap().duration += FRAME;
                return;
            }
            // WebP stores half of the position.
            (left, top) = (left & !1, top & !1);
        }
        let row = |y| {
            let at = |x| ((y * width + x) * 4) as usize;
            &rgba[at(left)..at(right)]
        };
        self.frames.push(Change {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
            rgba: (top..bottom).map(row).collect::<Vec<_>>().concat(),
            duration: FRAME,
        });
        self.last = rgba;
    }

    /// Lossless, and repeats forever. `image-webp` encodes only still images, so this puts them together.
    /// The format is described in <https://developers.google.com/speed/webp/docs/riff_container>.
    fn encode(&self) -> Vec<u8> {
        const ANIMATION: u8 = 1 << 1;
        /// Replace the pixels instead of blending them.
        const NO_BLEND: u8 = 1 << 1;
        let u24 = |n: u32| n.to_le_bytes().into_iter().take(3);
        let mut chunks = b"WEBP".to_vec();
        let mut header = vec![ANIMATION, 0, 0, 0];
        header.extend(u24(self.width - 1).chain(u24(self.height - 1)));
        chunk(&mut chunks, b"VP8X", &header);
        // Background color and number of repetitions, where 0 is forever.
        chunk(&mut chunks, b"ANIM", &[0; 6]);
        for frame in &self.frames {
            let mut still = Vec::new();
            image_webp::WebPEncoder::new(&mut still)
                .encode(&frame.rgba, frame.width, frame.height, image_webp::ColorType::Rgba8)
                .unwrap();
            let fields = [frame.x / 2, frame.y / 2, frame.width - 1, frame.height - 1, frame.duration];
            let mut data: Vec<u8> = fields.into_iter().flat_map(u24).collect();
            data.push(NO_BLEND);
            // The image without its file header.
            data.extend(&still[12..]);
            chunk(&mut chunks, b"ANMF", &data);
        }
        let mut file = Vec::new();
        chunk(&mut file, b"RIFF", &chunks);
        file
    }
}

fn chunk(out: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
    out.extend(name);
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
}

#[test]
fn film_keeps_the_frames() {
    let (width, height) = (7, 5);
    let blank: Vec<u8> = [10, 20, 30, 255].repeat(35);
    let mut dot = blank.clone();
    dot[(3 * 7 + 5) * 4] = 200;
    let mut film = Film::default();
    for image in [&blank, &blank, &dot, &blank] {
        film.add(width, height, image.clone());
    }

    let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(film.encode())).unwrap();
    assert_eq!((decoder.dimensions(), decoder.num_frames()), ((width, height), 3));
    assert_eq!(decoder.loop_count(), image_webp::LoopCount::Forever);
    let mut image = vec![0; decoder.output_buffer_size().unwrap()];
    for (expected, duration) in [(blank.clone(), 2 * FRAME), (dot, FRAME), (blank, FRAME)] {
        assert_eq!(decoder.read_frame(&mut image).unwrap(), duration);
        let channels = image.len() / 35;
        let expected: Vec<u8> = expected.chunks(4).flat_map(|pixel| &pixel[..channels]).copied().collect();
        assert_eq!(image, expected);
    }
}
