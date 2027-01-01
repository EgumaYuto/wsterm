//! Arguments of Claude Code to repeat when resuming its session.
//!
//! Arguments can hold secrets, so nothing is kept but those in a fixed list. Any other one only counts as `Other`.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How the Claude Code of a session was started.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "Value", into = "Value")]
pub enum Args {
    /// Each as `--name=value`, with absolute paths. Empty if none matter for resuming.
    Repeat(Vec<String>),
    /// There was one that is not in the list or that cannot be repeated, so the session must not be resumed.
    Other,
}

impl Default for Args {
    fn default() -> Self {
        Self::Repeat(vec![])
    }
}

/// Anything unexpected counts as `Other` instead of failing, because that would lose all tabs.
impl From<Value> for Args {
    fn from(value: Value) -> Self {
        serde_json::from_value(value).map_or(Self::Other, Self::Repeat)
    }
}

impl From<Args> for Value {
    fn from(args: Args) -> Self {
        match args {
            Args::Repeat(args) => args.into(),
            Args::Other => "other".into(),
        }
    }
}

impl Args {
    /// Reads what follows the program name. `cwd` is the directory of the process.
    pub fn read(args: &[String], cwd: Option<&Path>) -> Self {
        read(args, cwd).map_or(Self::Other, Self::Repeat)
    }

    /// Checks saved arguments again: a file can be gone by now, or the state can have been edited.
    pub fn check(self) -> Self {
        match self {
            Self::Repeat(args) => Self::read(&args, None),
            Self::Other => Self::Other,
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Follows how Claude Code 2.1.358 reads its arguments. None if one is not in the list, or its meaning is unclear.
fn read(args: &[String], cwd: Option<&Path>) -> Option<Vec<String>> {
    let mut kept: Vec<String> = Vec::new();
    let mut keep = |name: &str, value: &str| {
        let arg = checked(name, value, cwd)?;
        // An alias for `claude` adds its arguments again at each start. The last one of a name can win.
        kept.retain(|a| *a != arg);
        kept.push(arg);
        Some(())
    };
    let mut args = args.iter().map(String::as_str).peekable();
    while let Some(arg) = args.next() {
        // All that follows is the prompt.
        if arg == "--" {
            break;
        }
        // Node.js can blank out the arguments when it changes the title of the process.
        if arg.is_empty() {
            return None;
        }
        if !arg.starts_with('-') {
            continue; // the prompt
        }
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value)),
            _ => (arg, None),
        };
        // A separate value that looks like an option is unclear, so it is not taken as one.
        let mut value = || inline.or_else(|| args.next_if(|a| !a.starts_with('-')));
        match name {
            "-c" | "--continue" | "--fork-session" if inline.is_none() => {}
            "-r" | "--resume" | "--from-pr" => {
                value();
            }
            "--session-id" => {
                value()?;
            }
            "-n" => keep("--name", value()?)?,
            "--agent" | "--model" | "--name" | "--settings" | "--plugin-dir" => keep(name, value()?)?,
            "--add-dir" => {
                keep(name, value()?)?;
                // Takes several values, but only one after `=`.
                while let Some(dir) = args.next_if(|a| inline.is_none() && !a.starts_with('-')) {
                    keep(name, dir)?;
                }
            }
            _ => return None,
        }
    }
    Some(kept)
}

/// The argument as one word. None if its file or directory does not exist, which is also so for JSON and for a
/// prompt after `--add-dir`.
fn checked(name: &str, value: &str, cwd: Option<&Path>) -> Option<String> {
    let arg = if matches!(name, "--agent" | "--model" | "--name") {
        format!("{name}={value}")
    } else {
        let path = Path::new(value);
        let path = if path.is_absolute() { path.to_owned() } else { cwd?.join(path) };
        let exists = match name {
            "--settings" => path.is_file(),
            "--add-dir" => path.is_dir(),
            _ => path.exists(),
        };
        format!("{name}={}", path.to_str().filter(|_| exists)?)
    };
    // The shell takes control characters as keys. U+FFFD replaces what was not valid UTF-8.
    let unusable = |c: char| c.is_control() || c == char::REPLACEMENT_CHARACTER;
    (!value.is_empty() && !arg.contains(unusable)).then_some(arg)
}

/// Quotes a word for a shell command that is typed in. Works in zsh, bash and fish, which differ in how they
/// read a backslash between quotes. The word must not contain control characters.
pub fn quote(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_=/.,:+@".contains(c);
    if word.chars().all(plain) {
        return word.to_owned();
    }
    let pieces = word.split_inclusive(['\'', '\\']).map(|piece| {
        let text = piece.trim_end_matches(['\'', '\\']);
        let special = &piece[text.len()..];
        let text = if text.is_empty() { String::new() } else { format!("'{text}'") };
        if special.is_empty() { text } else { format!("{text}\\{special}") }
    });
    pieces.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn words(args: &[&str]) -> Vec<String> {
        args.iter().map(|&a| a.to_owned()).collect()
    }

    /// A directory with `dir/`, `-dir/`, `settings.json` and `plugin.zip`.
    fn temp(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("cabostty-args-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for dir in ["dir", "-dir"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        for file in ["settings.json", "plugin.zip"] {
            fs::write(root.join(file), "{}").unwrap();
        }
        root
    }

    #[test]
    fn keeps_arguments_from_the_list() {
        let root = temp("keeps");
        let at = root.display();
        let read = |args: &[&str]| Args::read(&words(args), Some(&root));
        let repeat = |args: &[String]| Args::Repeat(args.to_vec());
        assert!(read(&[]).is_empty());
        assert_eq!(
            read(&["--agent", "pm", "--model=opus[1m]", "--settings", "settings.json", "fix it"]),
            repeat(&["--agent=pm".into(), "--model=opus[1m]".into(), format!("--settings={at}/settings.json")])
        );
        assert_eq!(
            read(&["--plugin-dir", "plugin.zip", "--plugin-dir=dir", "prompt"]),
            repeat(&[format!("--plugin-dir={at}/plugin.zip"), format!("--plugin-dir={at}/dir")])
        );
        let dirs = repeat(&[format!("--add-dir={at}/dir"), format!("--add-dir={at}/-dir")]);
        assert_eq!(
            read(&["--add-dir", "dir", "./-dir", "-c"]),
            repeat(&[format!("--add-dir={at}/dir"), format!("--add-dir={at}/./-dir")])
        );
        assert_eq!(read(&["--add-dir=dir", "--add-dir=-dir", "prompt"]), dirs);
        assert_eq!(dirs.clone().check(), dirs, "saved ones stay the same");
        let name = "it's \"my\" $(date) 名前";
        for args in [&["--name", name][..], &["-n", name, "prompt"], &[&format!("--name={name}"), "-c"]] {
            let named = repeat(&[format!("--name={name}")]);
            assert_eq!(read(args), named);
            assert_eq!(named.clone().check(), named);
        }
        assert_eq!(read(&["--model=-x"]), repeat(&["--model=-x".into()]));
        assert_eq!(
            read(&["--model=a", "--model=b", "--model=a"]),
            repeat(&["--model=b".into(), "--model=a".into()]),
            "an alias does not make the list longer each time"
        );
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(dirs.check(), Args::Other, "they are gone");
    }

    #[test]
    fn ignores_what_chooses_the_session() {
        for args in [
            &["prompt"][..],
            &["-c"],
            &["--continue", "prompt"],
            &["-r"],
            &["-r", "id", "prompt"],
            &["--resume", "id", "--fork-session"],
            &["--resume=id"],
            &["--from-pr", "12"],
            &["--session-id", "id"],
            &["--", "--dangerously-skip-permissions"],
        ] {
            assert!(Args::read(&words(args), None).is_empty(), "{args:?}");
        }
    }

    #[test]
    fn anything_else_is_other() {
        let root = temp("other");
        for args in [
            &["--dangerously-skip-permissions"][..],
            &["--allow-dangerously-skip-permissions"],
            &["--permission-mode", "bypassPermissions"],
            &["--resume", "--dangerously-skip-permissions"],
            &["--model", "--dangerously-skip-permissions"],
            &["--model=opus", "--append-system-prompt", "secret"],
            &["--settings", r#"{"env":{"TOKEN":"secret"}}"#],
            &[r#"--settings={"env":{"TOKEN":"secret"}}"#],
            &["--settings", "dir"],
            &["--settings", "missing.json"],
            &["--add-dir", "dir", "a secret prompt"],
            &["--add-dir", "settings.json"],
            &["--plugin-dir", "missing"],
            &["--mcp-config", "settings.json"],
            &["--model"],
            &["--model="],
            &["--model", "a\nb"],
            &["--model=a\tb"],
            &["--model=\u{fffd}"],
            &["--continue=x"],
            &["--session-id"],
            &["--name"],
            &["--name="],
            &["-n"],
            &["-n", "-x"],
            &["-n", "a\nb"],
            &["--name=a\u{1b}b"],
            &["-nname"],
            &["-cp"],
            &["-"],
            &[""],
            &["--unknown"],
        ] {
            assert_eq!(Args::read(&words(args), Some(&root)), Args::Other, "{args:?}");
        }
        assert_eq!(Args::read(&words(&["--add-dir", "dir"]), None), Args::Other, "the directory is unknown");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reads_anything_saved() {
        let read = |json: &str| serde_json::from_str::<Args>(json).unwrap();
        assert_eq!(read(r#"["--model=opus"]"#), Args::Repeat(words(&["--model=opus"])));
        for json in [r#""other""#, "null", "3", r#"["--model=opus",3]"#, r#"{"a":1}"#] {
            assert_eq!(read(json), Args::Other, "{json}");
        }
        for args in [Args::Other, Args::Repeat(words(&["--model=opus"])), Args::default()] {
            assert_eq!(read(&serde_json::to_string(&args).unwrap()), args);
        }
        assert_eq!(read(r#"["--dangerously-skip-permissions"]"#).check(), Args::Other, "edited by hand");
    }

    #[test]
    fn a_shell_reads_a_quoted_word_as_it_was() {
        assert_eq!(quote("--model=opus"), "--model=opus");
        assert_eq!(quote(r"a'b\c d"), r"'a'\''b'\\'c d'");
        for shell in ["/bin/sh", "/bin/bash", "/bin/zsh"] {
            for word in [
                "--add-dir=/a b",
                "--model=opus[1m]",
                "--model=$(date)`date`$HOME",
                "--model=it's \"quoted\"",
                r"--model=\'; date; '\\",
                "''",
                "'",
                r"\",
                "-x",
                "~/* ?{a,b} !! # & | > < ;",
                "--add-dir=/日本 語",
            ] {
                let command = format!("printf %s, {}", quote(word));
                let output = std::process::Command::new(shell).args(["-c", &command]).output().unwrap();
                assert_eq!(String::from_utf8(output.stdout).unwrap(), format!("{word},"), "{shell}: {command}");
            }
        }
    }
}
