use crate::llm::{Config, Ev};
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;
use std::time::Instant;

pub enum Item {
    User(String),
    Assistant(String),
    Tool(String),
    Error(String),
    Info(String),
}

pub struct Chat {
    pub open: bool,
    pub typing: bool,
    pub input: String,
    pub items: Vec<Item>,
    /// conversation sent to the model (system + turns + tool traffic)
    pub msgs: Vec<Value>,
    pub busy: bool,
    /// the last item is an assistant message still streaming in
    pub live: bool,
    pub rx: Option<Receiver<Ev>>,
    pub cancel: Arc<AtomicBool>,
    /// set by the user to make the AI answer now with what it has
    pub wrap: Arc<AtomicBool>,
    /// lines scrolled up from the bottom
    pub scroll: usize,
    /// `path:line` references from the latest answer, jumpable with 1-9
    pub refs: Vec<(String, u32)>,
    pub cfg: Option<Config>,
    pub started: Instant,
    pub rect: ratatui::layout::Rect,
    /// screen row of the input line, and of each visible `[n] path:line` ref (for clicks)
    pub input_row: u16,
    pub ref_rows: Vec<(u16, usize)>,
}

impl Chat {
    pub fn new(cfg: Option<Config>) -> Self {
        Chat {
            open: false,
            typing: false,
            input: String::new(),
            items: vec![],
            msgs: vec![],
            busy: false,
            live: false,
            rx: None,
            cancel: Arc::new(AtomicBool::new(false)),
            wrap: Arc::new(AtomicBool::new(false)),
            scroll: 0,
            refs: vec![],
            cfg,
            started: Instant::now(),
            rect: Default::default(),
            input_row: 0,
            ref_rows: vec![],
        }
    }
}

/// Find `path:line` / `path:line-line` tokens that name real repo files.
pub fn extract_refs(text: &str, files: &[String]) -> Vec<(String, u32)> {
    let mut out: Vec<(String, u32)> = vec![];
    for tok in text.split(|c: char| {
        c.is_whitespace() || matches!(c, '`' | '(' | ')' | '[' | ']' | ',' | '\'' | '"')
    }) {
        let tok = tok.trim_end_matches(['.', ';', ':']);
        let Some((p, l)) = tok.rsplit_once(':') else {
            continue;
        };
        let line = l.split('-').next().and_then(|n| n.parse::<u32>().ok());
        let Some(line) = line else { continue };
        let p = p.trim_start_matches("./");
        if files.iter().any(|f| f == p) && !out.iter().any(|(q, n)| q == p && *n == line) {
            out.push((p.to_string(), line));
        }
        if out.len() >= 9 {
            break;
        }
    }
    out
}

/// Word-wrap to `width` chars; over-long words are hard-split.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut out = vec![];
    for line in text.lines() {
        let mut cur = String::new();
        let mut n = 0;
        let indent: String = line.chars().take_while(|c| *c == ' ').collect();
        for word in line.split(' ').filter(|w| !w.is_empty()) {
            let wl = word.chars().count();
            if n > 0 && n + 1 + wl > width {
                out.push(std::mem::take(&mut cur));
                cur = indent.clone();
                n = indent.len();
            }
            if wl > width {
                for ch in word.chars() {
                    if n >= width {
                        out.push(std::mem::take(&mut cur));
                        n = 0;
                    }
                    cur.push(ch);
                    n += 1;
                }
                continue;
            }
            if n > 0 && !cur.trim().is_empty() {
                cur.push(' ');
                n += 1;
            } else if cur.is_empty() {
                cur.push_str(&indent);
                n = indent.len();
            }
            cur.push_str(word);
            n += wl;
        }
        out.push(cur);
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs() {
        let files = vec!["src/a.rs".to_string()];
        let r = extract_refs("see `src/a.rs:12-20`, and src/a.rs:7. also x.rs:3", &files);
        assert_eq!(r, vec![("src/a.rs".into(), 12), ("src/a.rs".into(), 7)]);
    }

    #[test]
    fn wraps() {
        let w = wrap("aaa bbb ccc dddddddddddd", 8);
        assert!(w.iter().all(|l| l.chars().count() <= 8), "{w:?}");
        assert_eq!(w.concat().replace(' ', ""), "aaabbbcccdddddddddddd");
    }

    #[test]
    fn refs_dedupe_strip_dot_slash_and_cap_at_nine() {
        let files = vec!["a.rs".to_string()];
        let r = extract_refs("./a.rs:1 a.rs:1 (a.rs:2)", &files);
        assert_eq!(r, vec![("a.rs".into(), 1), ("a.rs".into(), 2)]);
        let many: String = (1..=12).map(|n| format!("a.rs:{n} ")).collect();
        assert_eq!(extract_refs(&many, &files).len(), 9);
    }

    #[test]
    fn wrap_keeps_indent_and_blank_lines() {
        let w = wrap("    alpha beta gamma\n\nz", 12);
        assert!(w.iter().all(|l| l.chars().count() <= 12), "{w:?}");
        assert!(w[1].starts_with("    "), "{w:?}");
        assert!(w.contains(&String::new()));
        assert_eq!(w.last().unwrap(), "z");
        assert_eq!(wrap("", 20), vec![String::new()]);
    }
}
