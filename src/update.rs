//! Self-update from GitHub releases. Only works when running from `cabostty.app`.
//!
//! A background thread downloads and verifies a new version next to the app.
//! Installing is a rename, done when cabostty quits or when the user asks for a restart.

use std::fs;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde::Deserialize;

use crate::i18n::t;

const LATEST: &str = "https://api.github.com/repos/cabostty/cabostty/releases/latest";
const BUNDLE_ID: &str = "io.github.cabostty";
/// Must match the zip that CI builds with `scripts/bundle.sh`.
const ASSET_SUFFIX: &str = "-macos-universal.zip";
const INTERVAL: Duration = Duration::from_secs(60 * 60);

type Version = (u32, u32, u32);

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    /// "sha256:<hex>", computed by GitHub.
    digest: Option<String>,
}

/// A verified new version, ready to replace the app.
#[derive(Debug)]
pub struct Update {
    pub version: String,
    app: PathBuf,
    staging: PathBuf,
}

#[derive(Debug)]
pub enum Event {
    Checking,
    UpToDate,
    CheckFailed(String),
    Downloading(String),
    DownloadFailed(String),
    /// The last event: checking stops here.
    Ready(Update),
}

/// Checks for updates in the background.
pub struct Updater {
    requests: mpsc::Sender<()>,
    pub events: mpsc::Receiver<Event>,
}

impl Updater {
    /// Checks now and every hour if `auto`, and whenever `check` is called.
    /// Returns None when not running from an app bundle, such as with `cargo run`.
    pub fn start(auto: bool, wake: impl Fn() + Send + 'static) -> Option<Self> {
        let app = bundle_of(&std::env::current_exe().ok()?)?;
        let (requests, requested) = mpsc::channel();
        let (tx, events) = mpsc::channel();
        thread::spawn(move || {
            let send = |event| {
                let _ = tx.send(event);
                wake();
            };
            let wait = || match auto {
                true => requested.recv_timeout(INTERVAL) != Err(mpsc::RecvTimeoutError::Disconnected),
                false => requested.recv().is_ok(),
            };
            if !auto && !wait() {
                return;
            }
            loop {
                send(Event::Checking);
                match newer_release() {
                    Ok(Some((version, asset))) => {
                        send(Event::Downloading(version.clone()));
                        match download(&app, &version, &asset) {
                            Ok(update) => return send(Event::Ready(update)),
                            Err(e) => send(Event::DownloadFailed(e)),
                        }
                    }
                    Ok(None) => send(Event::UpToDate),
                    Err(e) => send(Event::CheckFailed(e)),
                }
                if !wait() {
                    return;
                }
            }
        });
        Some(Self { requests, events })
    }

    pub fn check(&self) {
        let _ = self.requests.send(());
    }

    /// Checks nothing. Tests send the events and receive the requests to check.
    #[cfg(test)]
    pub fn fake() -> (Self, mpsc::Sender<Event>, mpsc::Receiver<()>) {
        let (requests, requested) = mpsc::channel();
        let (tx, events) = mpsc::channel();
        (Self { requests, events }, tx, requested)
    }
}

/// `/x/cabostty.app/Contents/MacOS/cabostty` -> `/x/cabostty.app`
fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let app = exe.ancestors().nth(3)?;
    (app.extension()? == "app" && exe.strip_prefix(app).ok()?.starts_with("Contents/MacOS")).then(|| app.to_owned())
}

fn parse_version(s: &str) -> Option<Version> {
    let mut parts = s.split('.').map(|p| p.parse().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

fn run(command: &mut Command) -> Result<String, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let out = command.stdin(Stdio::null()).output().map_err(|e| format!("{name}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{name}: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn curl(url: &str) -> Command {
    let mut c = Command::new("/usr/bin/curl");
    // -q ignores ~/.curlrc. Redirects must stay on HTTPS as well.
    c.args(["-q", "-fsSL", "--proto", "=https", "--retry", "2", "--connect-timeout", "20", "--max-time", "900", url]);
    c
}

fn newer_release() -> Result<Option<(String, Asset)>, String> {
    let json = run(&mut curl(LATEST))?;
    pick(&json, env!("CARGO_PKG_VERSION"))
}

fn pick(json: &str, current: &str) -> Result<Option<(String, Asset)>, String> {
    let release: Release = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let version = release.tag_name.strip_prefix('v').unwrap_or(&release.tag_name);
    let latest = parse_version(version).ok_or_else(|| format!("unexpected tag: {}", release.tag_name))?;
    if Some(latest) <= parse_version(current) {
        return Ok(None);
    }
    let asset = release.assets.into_iter().find(|a| a.name.ends_with(ASSET_SUFFIX));
    Ok(Some((version.to_owned(), asset.ok_or("the release has no macOS build")?)))
}

fn download(app: &Path, version: &str, asset: &Asset) -> Result<Update, String> {
    // macOS runs a freshly downloaded app from a read-only copy until it is moved.
    if app.components().any(|c| c.as_os_str() == "AppTranslocation") {
        return Err(t!("error.move_app").into());
    }
    // Stage beside the app: renaming works only within a volume.
    let staging = app.with_file_name(".cabostty-update");
    let result = (|| {
        if staging.exists() {
            fs::remove_dir_all(&staging).map_err(|e| e.to_string())?;
        }
        fs::create_dir(&staging).map_err(|e| format!("{}: {e}", staging.display()))?;
        let zip = staging.join("update.zip");
        run(curl(&asset.browser_download_url).arg("-o").arg(&zip))?;
        let digest = asset.digest.as_deref().ok_or("the release has no checksum")?;
        unpack(&zip, digest, version, &staging)
    })();
    if let Err(e) = result {
        let _ = fs::remove_dir_all(&staging);
        return Err(e);
    }
    Ok(Update { version: version.to_owned(), app: app.to_owned(), staging })
}

/// Verifies the zip and extracts it to `staging/cabostty.app`.
fn unpack(zip: &Path, digest: &str, version: &str, staging: &Path) -> Result<(), String> {
    let sum = run(Command::new("/usr/bin/shasum").args(["-a", "256"]).arg(zip))?;
    let sum = sum.split_whitespace().next().unwrap_or_default();
    if digest.strip_prefix("sha256:") != Some(sum) {
        return Err("checksum mismatch".into());
    }
    run(Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(zip).arg(staging))?;
    let new = staging.join("cabostty.app");
    run(Command::new("/usr/bin/codesign").args(["--verify", "--strict"]).arg(&new))?;
    for (key, expected) in [("CFBundleIdentifier", BUNDLE_ID), ("CFBundleShortVersionString", version)] {
        let plist = new.join("Contents/Info.plist");
        let value = run(Command::new("/usr/bin/plutil").args(["-extract", key, "raw", "-o", "-"]).arg(plist))?;
        if value != expected {
            return Err(format!("{key} is {value}, expected {expected}"));
        }
    }
    Ok(())
}

impl Update {
    /// An update of `app` for tests, staged where `download` would put it.
    #[cfg(test)]
    pub fn fake(version: &str, app: &Path) -> Self {
        Self { version: version.into(), app: app.to_owned(), staging: app.with_file_name(".cabostty-update") }
    }

    /// Replaces the app. The running process keeps using the old files.
    pub fn install(&self) -> io::Result<()> {
        let old = self.staging.join("old.app");
        fs::rename(&self.app, &old)?;
        if let Err(e) = fs::rename(self.staging.join("cabostty.app"), &self.app) {
            fs::rename(&old, &self.app)?;
            return Err(e);
        }
        let _ = fs::remove_dir_all(&self.staging);
        Ok(())
    }

    /// Opens the app again once this process has exited.
    pub fn relaunch_after_exit(&self) -> io::Result<()> {
        let script = r#"while kill -0 "$1" 2>/dev/null; do sleep 0.2; done; exec /usr/bin/open "$2""#;
        Command::new("/bin/sh")
            .args(["-c", script, "sh", &std::process::id().to_string()])
            .arg(&self.app)
            .stdin(Stdio::null())
            .process_group(0)
            .spawn()
            .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_bundle() {
        let app = |p: &str| bundle_of(Path::new(p));
        assert_eq!(
            app("/Applications/cabostty.app/Contents/MacOS/cabostty"),
            Some("/Applications/cabostty.app".into())
        );
        assert_eq!(app("/src/target/release/cabostty"), None);
        assert_eq!(app("/x.app/target/release/cabostty"), None);
    }

    #[test]
    fn picks_only_newer_releases() {
        let json = |tag: &str| {
            format!(
                r#"{{"tag_name":"{tag}","assets":[
                    {{"name":"notes.txt","browser_download_url":"n","digest":null}},
                    {{"name":"cabostty-macos-universal.zip","browser_download_url":"u","digest":"sha256:0"}}]}}"#
            )
        };
        let version = |tag: &str| pick(&json(tag), "0.9.1").map(|r| r.map(|(v, a)| (v, a.browser_download_url)));
        assert_eq!(version("v0.10.0"), Ok(Some(("0.10.0".into(), "u".into()))));
        assert_eq!(version("v0.9.1"), Ok(None));
        assert_eq!(version("v0.9.0"), Ok(None));
        assert!(version("nightly").is_err());
        assert!(pick(r#"{"tag_name":"v1.0.0","assets":[]}"#, "0.9.1").is_err());
    }

    /// Builds a signed bundle whose executable is a copy of this test binary.
    fn bundle(app: &Path, version: &str) {
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        fs::copy(std::env::current_exe().unwrap(), app.join("Contents/MacOS/cabostty")).unwrap();
        let plist = format!(
            r#"<?xml version="1.0"?><plist version="1.0"><dict>
            <key>CFBundleIdentifier</key><string>{BUNDLE_ID}</string>
            <key>CFBundleExecutable</key><string>cabostty</string>
            <key>CFBundlePackageType</key><string>APPL</string>
            <key>CFBundleShortVersionString</key><string>{version}</string></dict></plist>"#
        );
        fs::write(app.join("Contents/Info.plist"), plist).unwrap();
        run(Command::new("/usr/bin/codesign").args(["--force", "--sign", "-"]).arg(app)).unwrap();
    }

    #[test]
    fn verifies_and_installs() {
        let dir = std::env::temp_dir().join(format!("cabostty-update-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (app, staging, zip) = (dir.join("cabostty.app"), dir.join(".cabostty-update"), dir.join("new.zip"));
        bundle(&app, "1.0.0");
        bundle(&dir.join("build/cabostty.app"), "1.1.0");
        run(Command::new("/usr/bin/ditto")
            .args(["-c", "-k", "--keepParent"])
            .arg(dir.join("build/cabostty.app"))
            .arg(&zip))
        .unwrap();
        fs::create_dir(&staging).unwrap();
        let sum = run(Command::new("/usr/bin/shasum").args(["-a", "256"]).arg(&zip)).unwrap();
        let digest = format!("sha256:{}", &sum[..64]);

        assert_eq!(unpack(&zip, "sha256:00", "1.1.0", &staging).unwrap_err(), "checksum mismatch");
        assert!(!staging.join("cabostty.app").exists(), "nothing is extracted before the checksum matches");
        assert!(unpack(&zip, &digest, "1.2.0", &staging).unwrap_err().contains("expected 1.2.0"));
        unpack(&zip, &digest, "1.1.0", &staging).unwrap();

        let update = Update { version: "1.1.0".into(), app: app.clone(), staging: staging.clone() };
        update.install().unwrap();
        assert!(fs::read_to_string(app.join("Contents/Info.plist")).unwrap().contains("1.1.0"));
        assert!(!staging.exists());
        // With nothing staged, a failed install must leave the app in place.
        fs::create_dir(&staging).unwrap();
        assert!(update.install().is_err());
        assert!(app.join("Contents/MacOS/cabostty").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
