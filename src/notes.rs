use serde_json::{Value, json};
use std::path::Path;

/// A review note on one diff line, to hand back to a coding agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub path: String,
    pub line: u32,
    /// true when the line only exists on the old side (a deleted line)
    pub old: bool,
    pub code: String,
    pub text: String,
    /// written by the AI (from `@@@ NOTE` lines), not by the user
    pub ai: bool,
    /// its code is no longer in the file, so `line` may be wrong
    pub stale: bool,
}

impl Note {
    pub fn same_spot(&self, path: &str, line: u32, old: bool) -> bool {
        self.path == path && self.line == line && self.old == old
    }
}

pub fn load(root: &Path) -> Vec<Note> {
    let Some(text) = crate::git::git_dir_file(root, "ezcode-notes.json")
        .and_then(|f| std::fs::read_to_string(f).ok())
    else {
        return vec![];
    };
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|n| {
                    Some(Note {
                        path: n["path"].as_str()?.to_string(),
                        line: u32::try_from(n["line"].as_u64()?).ok()?,
                        old: n["old"].as_bool().unwrap_or(false),
                        code: n["code"].as_str().unwrap_or("").to_string(),
                        text: n["text"].as_str()?.to_string(),
                        ai: n["ai"].as_bool().unwrap_or(false),
                        stale: n["stale"].as_bool().unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn save(root: &Path, notes: &[Note]) -> std::io::Result<()> {
    let file = crate::git::git_dir_file(root, "ezcode-notes.json")
        .ok_or_else(|| std::io::Error::other("no git dir"))?;
    let v: Vec<Value> = notes
        .iter()
        .map(|n| json!({"path": n.path, "line": n.line, "old": n.old, "code": n.code, "text": n.text, "ai": n.ai, "stale": n.stale}))
        .collect();
    std::fs::write(file, serde_json::to_string_pretty(&v).unwrap_or_default())
}

/// Find `@@@ NOTE path:line text` lines in an AI answer: (path, line, text).
pub fn parse_ai(text: &str) -> Vec<(String, u32, String)> {
    text.lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix("@@@ NOTE ")?;
            let (loc, msg) = rest.split_once(char::is_whitespace)?;
            let loc = loc.trim_matches('`').trim_end_matches([':', ',', ';']);
            let (path, line) = loc.rsplit_once(':')?;
            let norm = path.replace('\\', "/");
            let path = norm.trim_start_matches("./");
            let msg = msg.trim().trim_start_matches(['-', '—', ':']).trim();
            let line = line
                .split('-')
                .next()?
                .parse::<u32>()
                .ok()
                .filter(|n| *n > 0)?;
            (!path.is_empty() && !msg.is_empty()).then(|| (path.to_string(), line, msg.to_string()))
        })
        .collect()
}

/// Markdown a coding agent can act on: one bullet per note, sorted by file and line.
pub fn export(notes: &[Note], base: &str, branch: &str) -> String {
    let mut sorted: Vec<&Note> = notes.iter().collect();
    sorted.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
    let mut s = format!("Review notes on {base} (branch {branch}). Please address each one:\n\n");
    for n in sorted {
        let side = if n.old { " (removed line)" } else { "" };
        s.push_str(&format!("- `{}:{}`{side}: {}\n", n.path, n.line, n.text));
        if !n.code.trim().is_empty() {
            s.push_str(&format!("  > {}\n", n.code.trim()));
        }
    }
    s
}

/// OSC 52 escape that asks the terminal to put `text` on the clipboard.
/// Works over SSH and in most modern terminals, including Windows Terminal.
pub fn osc52(text: &str) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut b64 = String::new();
    for c in text.as_bytes().chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                b64.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                b64.push('=');
            }
        }
    }
    format!("\x1b]52;c;{b64}\x07")
}

/// Put `text` on the clipboard: OSC 52 for terminals that support it (and SSH), plus the
/// desktop's own tool when there is one locally, for terminals that ignore OSC 52.
pub fn copy(text: &str) {
    if cfg!(test) {
        return;
    }
    use std::io::Write;
    let mut out = std::io::stdout();
    let _ = out.write_all(osc52(text).as_bytes());
    let _ = out.flush();
    if std::env::var_os("SSH_CONNECTION").is_some() {
        return;
    }
    let env = |k| std::env::var_os(k).is_some();
    let tools: &[&[&str]] = if cfg!(target_os = "macos") {
        &[&["pbcopy"]]
    } else if cfg!(windows) {
        &[]
    } else if env("WAYLAND_DISPLAY") {
        &[&["wl-copy"]]
    } else if env("DISPLAY") {
        &[&["xclip", "-selection", "clipboard"], &["xsel", "-ib"]]
    } else {
        &[]
    };
    for cmd in tools {
        let child = std::process::Command::new(cmd[0])
            .args(&cmd[1..])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        if let Ok(mut c) = child {
            if let Some(mut i) = c.stdin.take() {
                let _ = i.write_all(text.as_bytes());
            }
            // xclip keeps serving the selection; reap it off the UI thread
            std::thread::spawn(move || c.wait());
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osc52_base64_matches_known_values() {
        assert_eq!(osc52("hi"), "\x1b]52;c;aGk=\x07");
        assert_eq!(osc52("abc"), "\x1b]52;c;YWJj\x07");
        assert_eq!(osc52("a"), "\x1b]52;c;YQ==\x07");
        assert_eq!(osc52(""), "\x1b]52;c;\x07");
    }

    #[test]
    fn parses_ai_note_lines() {
        let t = "Found two issues.\n@@@ NOTE `src/a.rs:12` — unwrap can panic\n  @@@ NOTE ./b.rs:3 off by one\n@@@ NOTE src\\win.rs:7-9: range and backslash\n@@@ NOTE c.rs:0 bad line\n@@@ NOTE d.rs:x nope\n@@@ NOTE e.rs:4\n";
        assert_eq!(
            parse_ai(t),
            vec![
                ("src/a.rs".into(), 12, "unwrap can panic".into()),
                ("b.rs".into(), 3, "off by one".into()),
                ("src/win.rs".into(), 7, "range and backslash".into()),
            ]
        );
    }

    #[test]
    fn export_sorts_and_quotes_code() {
        let n = |path: &str, line, old, text: &str| Note {
            path: path.into(),
            line,
            old,
            code: "  let x = 1;".into(),
            text: text.into(),
            ai: false,
            stale: false,
        };
        let out = export(
            &[
                n("b.rs", 3, false, "rename"),
                n("a.rs", 9, true, "why removed?"),
            ],
            "all changes vs HEAD",
            "dev",
        );
        let a = out.find("`a.rs:9` (removed line): why removed?").unwrap();
        let b = out.find("`b.rs:3`: rename").unwrap();
        assert!(a < b, "{out}");
        assert!(out.contains("  > let x = 1;\n"));
    }
}
