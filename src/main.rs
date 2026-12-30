mod app;
mod input;
mod model;
mod process;
mod session;
mod state;
mod style;
mod view;

use eframe::egui;

fn main() -> eframe::Result {
    // SAFETY: スレッドを作る前なので、環境変数を安全に変更できる。
    unsafe {
        // Claude Code の中から起動しても、子の Claude Code を入れ子と誤認させない。
        std::env::remove_var("CLAUDECODE");
        // Finder から起動すると LANG がなく、日本語が文字化けする。
        if std::env::var_os("LANG").is_none() {
            std::env::set_var("LANG", "ja_JP.UTF-8");
        }
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1100.0, 700.0]).with_transparent(true),
        ..Default::default()
    };
    eframe::run_native("wsterm", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
