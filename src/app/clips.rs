//! Makes the clips in `docs/media`: runs the real app without a window from a script, and draws its frames.
//! See "Clips in the usage guides" in `docs/development.md`.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, Event, FontId, Key, LayerId, Mesh, Modifiers, Order, Painter, PointerButton, Pos2, Rect,
    Shape, Stroke, StrokeKind, pos2, vec2,
};
use egui_kittest::TestRenderer;
use egui_kittest::wgpu::WgpuTestRenderer;
use egui_system_font_provider::SystemFontProvider;

use super::tests::{CMD, Home, key_event, text_in};
use super::{App, POLL, Paths};
use crate::i18n::Language;

/// Size of the window in points. Small, so that the text is readable at the width of a GitHub page.
const SIZE: egui::Vec2 = vec2(760.0, 420.0);
/// Pixels per point.
const SCALE: f32 = 2.0;
/// Time between frames in milliseconds.
const FRAME: u32 = 40;
/// How long the pressed keys stay visible, in seconds.
const KEYS_SHOWN: f64 = 0.9;
const PROMPT: &str = "❯";

type Script = fn(&mut Clip, Language);

/// Name and script of each clip.
const CLIPS: [(&str, Script); 1] = [("panes", panes)];

/// Generates all clips. Ignored, so that only the command in `docs/development.md` runs it.
#[test]
#[ignore = "writes docs/media"]
fn generate() {
    let media = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/media");
    std::fs::create_dir_all(&media).unwrap();
    // One after the other, because the language is global.
    for language in Language::ALL {
        for (name, script) in CLIPS {
            let mut clip = Clip::start(language);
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
    clip.enter("cd ~/my-app", |app| app.model.workspaces[1].label() == "my-app");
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

fn active_text(app: &App) -> String {
    text_in(&app.sessions[&app.model.active_term().unwrap()])
}

/// The app being recorded.
struct Clip {
    app: App,
    ctx: egui::Context,
    renderer: WgpuTestRenderer,
    /// Time in the clip in seconds. It stands still while waiting for the shells, so that their speed does not show.
    time: f64,
    pointer: Pos2,
    pressed: bool,
    /// Keys pressed last, and when.
    keys: Option<(&'static str, f64)>,
    film: Film,
    // Dropped last, after the shells.
    home: Home,
}

impl Clip {
    /// Starts the app with a temporary home and a shell that ignores the configuration of the user.
    fn start(language: Language) -> Self {
        let home = Home::new("clips");
        home.configure(&format!(
            "[general]\nlanguage = \"{}\"\n[layout]\nsidebar_width = 170\n[colors]\nbackground_opacity = 1.0",
            language.code()
        ));
        let shell = home.0.join("shell");
        let script = format!(
            "#!/bin/sh\nexec /usr/bin/env -i HOME='{}' PATH=/usr/bin:/bin TERM=\"$TERM\" LANG=en_US.UTF-8 CLICOLOR=1 \\\n\
             PS1='%F{{blue}}%1~%f %F{{green}}{PROMPT}%f ' /bin/zsh -f\n",
            home.0.display()
        );
        std::fs::write(&shell, script).unwrap();
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();

        let ctx = egui::Context::default();
        // eframe adds this in the real app. Without it, 📂 is missing.
        let fonts = SystemFontProvider::new().with_locale(Some(language.code()));
        ctx.add_font_provider(Arc::new(fonts));
        let paths = Paths { home: Some(home.0.clone()), claude: None, shell: Some(shell) };
        let app = App::start(&ctx, paths);
        let mut clip = Self {
            app,
            ctx,
            renderer: WgpuTestRenderer::new(),
            time: 0.0,
            pointer: pos2(420.0, 260.0),
            pressed: false,
            keys: None,
            film: Film::default(),
            home,
        };
        clip.run(vec![Event::PointerMoved(clip.pointer)]);
        clip.settle("the shell starts", |app| active_text(app).contains(PROMPT));
        clip
    }

    /// Runs one frame of the app and draws the pointer and the keys over it.
    fn run(&mut self, events: Vec<Event>) -> egui::FullOutput {
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        raw.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(SCALE);
        let keys = self.keys.filter(|(_, at)| self.time - at < KEYS_SHOWN).map(|(keys, _)| keys);
        let (app, pointer, pressed) = (&mut self.app, self.pointer, self.pressed);
        let mut output = self.ctx.run_ui(raw, |ui| {
            app.step(ui.ctx());
            app.show(ui);
            let painter = ui.ctx().layer_painter(LayerId::new(Order::Debug, egui::Id::unique("clip")));
            draw_window_buttons(&painter);
            if let Some(keys) = keys {
                draw_keys(&painter, keys);
            }
            draw_pointer(&painter, pointer, pressed);
        });
        self.renderer.handle_delta(&mut output.textures_delta);
        output
    }

    /// Runs one frame and adds it to the clip.
    fn frame(&mut self, events: Vec<Event>) {
        let output = self.run(events);
        let image = self.renderer.render(&self.ctx, &output).unwrap();
        self.film.add(image.width(), image.height(), image.into_raw());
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

    /// Presses a shortcut and shows it as `keys`.
    fn shortcut(&mut self, keys: &'static str, modifiers: Modifiers, key: Key) {
        self.keys = Some((keys, self.time));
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

    /// Moves the pointer to `to` and clicks.
    fn click(&mut self, to: Pos2) {
        const STEPS: u8 = 14;
        let from = self.pointer;
        for step in 1..=STEPS {
            let t = f32::from(step) / f32::from(STEPS);
            self.pointer = from.lerp(to, t * t * (3.0 - 2.0 * t));
            self.frame(vec![Event::PointerMoved(self.pointer)]);
        }
        self.pause(0.15);
        for pressed in [true, false] {
            self.pressed = pressed;
            let (button, modifiers) = (PointerButton::Primary, Modifiers::NONE);
            self.frame(vec![Event::PointerButton { pos: to, button, pressed, modifiers }]);
            self.pause(0.15);
        }
    }
}

/// macOS draws these in the real window.
fn draw_window_buttons(painter: &Painter) {
    for (x, color) in [(14.0, 0xff5f57), (34.0, 0xfebc2e), (54.0, 0x28c840)] {
        let [_, r, g, b] = u32::to_be_bytes(color);
        painter.circle_filled(pos2(x, 14.0), 6.0, Color32::from_rgb(r, g, b));
    }
}

fn draw_keys(painter: &Painter, keys: &str) {
    let text = painter.layout_no_wrap(keys.into(), FontId::proportional(30.0), Color32::WHITE);
    let rect = Align2::CENTER_BOTTOM.anchor_size(pos2(SIZE.x / 2.0, SIZE.y - 24.0), text.size() + vec2(32.0, 16.0));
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
            rgba: (top..bottom).flat_map(row).copied().collect(),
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
