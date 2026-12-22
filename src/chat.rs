use crate::config::AiConfig;
use crate::llm::Ev;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub enum Item {
    User(String),
    Assistant(String),
    Tool(String),
    Error(String),
    Info(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlashCmd {
    pub name: &'static str,
    pub arg: &'static str,
    pub desc: &'static str,
    pub needs_arg: bool,
}

pub const SLASH_CMDS: &[SlashCmd] = &[
    SlashCmd {
        name: "/review",
        arg: "",
        desc: "review changes and flag bugs",
        needs_arg: false,
    },
    SlashCmd {
        name: "/explain",
        arg: "",
        desc: "explain the change in view",
        needs_arg: false,
    },
    SlashCmd {
        name: "/summary",
        arg: "",
        desc: "summarize all current changes",
        needs_arg: false,
    },
    SlashCmd {
        name: "/effort",
        arg: "[level]",
        desc: "cycle or set reasoning effort",
        needs_arg: false,
    },
    SlashCmd {
        name: "/context",
        arg: "[size]",
        desc: "show or set the model's context window",
        needs_arg: false,
    },
    SlashCmd {
        name: "/compact",
        arg: "[focus]",
        desc: "summarize chat into folder memory",
        needs_arg: false,
    },
    SlashCmd {
        name: "/memory",
        arg: "",
        desc: "show saved folder memory",
        needs_arg: false,
    },
    SlashCmd {
        name: "/remember",
        arg: "<note>",
        desc: "save a fact to folder memory",
        needs_arg: true,
    },
    SlashCmd {
        name: "/forget",
        arg: "<item>",
        desc: "remove a folder memory item",
        needs_arg: true,
    },
    SlashCmd {
        name: "/clear",
        arg: "",
        desc: "start a fresh chat (keeps saved notes)",
        needs_arg: false,
    },
];

pub const CONTEXT_CMDS: &[SlashCmd] = &[
    SlashCmd {
        name: "/context 32k",
        arg: "",
        desc: "small local models",
        needs_arg: false,
    },
    SlashCmd {
        name: "/context 64k",
        arg: "",
        desc: "mid-size local models",
        needs_arg: false,
    },
    SlashCmd {
        name: "/context 128k",
        arg: "",
        desc: "128k-window models",
        needs_arg: false,
    },
    SlashCmd {
        name: "/context 200k",
        arg: "",
        desc: "200k-window models (default)",
        needs_arg: false,
    },
    SlashCmd {
        name: "/context 400k",
        arg: "",
        desc: "400k-window models",
        needs_arg: false,
    },
    SlashCmd {
        name: "/context 1m",
        arg: "",
        desc: "1M-window models",
        needs_arg: false,
    },
];

pub const EFFORT_CMDS: &[SlashCmd] = &[
    SlashCmd {
        name: "/effort off",
        arg: "",
        desc: "omit reasoning_effort (server default)",
        needs_arg: false,
    },
    SlashCmd {
        name: "/effort low",
        arg: "",
        desc: "fast tool rounds, medium answer (default)",
        needs_arg: false,
    },
    SlashCmd {
        name: "/effort medium",
        arg: "",
        desc: "balanced reasoning on every round",
        needs_arg: false,
    },
    SlashCmd {
        name: "/effort high",
        arg: "",
        desc: "deep reasoning on every round",
        needs_arg: false,
    },
    SlashCmd {
        name: "/effort xhigh",
        arg: "",
        desc: "maximum reasoning (falls back to high)",
        needs_arg: false,
    },
];

/// Tokens the conversation fills, for the AI panel's context gauge: the newest request as
/// the server counted it, or else an estimate from the history (about 4 bytes a token).
/// The flag is true for an estimate.
pub fn context_use(chat: &Chat) -> (u64, bool) {
    match chat.context_used {
        Some(tokens) => (tokens, false),
        None => {
            let bytes: usize = chat.msgs.iter().map(|m| m.to_string().len()).sum();
            (bytes as u64 / 4, true)
        }
    }
}

/// Display label and 0..=4 notch count for the AI header effort lever.
pub fn effort_meter(effort: Option<&str>) -> (&'static str, usize) {
    match effort.map(|e| e.to_ascii_lowercase()).as_deref() {
        None => ("off", 0),
        Some("minimal") => ("minimal", 1),
        Some("low") => ("low", 1),
        Some("medium") => ("medium", 2),
        Some("high") => ("high", 3),
        Some("xhigh") => ("xhigh", 4),
        Some(_) => ("medium", 2),
    }
}

/// Matching `/` commands while typing a command token, `/effort <level>` or
/// `/context <size>`.
pub fn slash_matches(input: &str) -> Vec<&'static SlashCmd> {
    if !input.starts_with('/') {
        return Vec::new();
    }
    let q = input.to_ascii_lowercase();
    for (cmd, choices) in [("/effort", EFFORT_CMDS), ("/context", CONTEXT_CMDS)] {
        if let Some(rest) = q.strip_prefix(cmd)
            && rest.starts_with(char::is_whitespace)
        {
            let arg = rest.trim();
            return choices
                .iter()
                .filter(|c| c.name[cmd.len()..].trim_start().starts_with(arg))
                .collect();
        }
    }
    if input.contains(char::is_whitespace) {
        return Vec::new();
    }
    SLASH_CMDS
        .iter()
        .filter(|c| c.name.starts_with(&q))
        .collect()
}

/// Transcript item and source line of a collapsible code block.
pub type BlockId = (usize, usize);

#[derive(Default)]
pub struct CodeFolds {
    pub expanded: HashSet<BlockId>,
    pub selected: Option<BlockId>,
    pub blocks: Vec<BlockId>,
    pub rows: Vec<(u16, BlockId)>,
    /// Bring this header into view on the next draw.
    pub reveal: Option<BlockId>,
}

impl CodeFolds {
    pub fn toggle(&mut self, id: BlockId) {
        if !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
        self.selected = Some(id);
        self.reveal = Some(id);
    }

    pub fn select_next(&mut self, backwards: bool) {
        let n = self.blocks.len();
        if n == 0 {
            return;
        }
        let index = self
            .selected
            .and_then(|id| self.blocks.iter().position(|&b| b == id));
        let next = match index {
            Some(i) if backwards => (i + n - 1) % n,
            Some(i) => (i + 1) % n,
            None => self
                .rows
                .first()
                .and_then(|(_, id)| self.blocks.iter().position(|b| b == id))
                .unwrap_or(n - 1),
        };
        self.selected = Some(self.blocks[next]);
        self.reveal = self.selected;
    }
}

pub struct Chat {
    pub saved_revision: Option<u64>,
    pub folds: CodeFolds,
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
    /// containers the AI started this session (by engine and full ID): the only ones it may stop or change
    pub owned: Arc<Mutex<HashSet<String>>>,
    /// commands the user allowed with `a` in the approval box; kept until ezcode closes
    pub allowed: Arc<Mutex<Vec<String>>>,
    /// folders outside the repository the user let the AI read with `a`; kept until
    /// ezcode closes
    pub read_folders: Arc<Mutex<Vec<std::path::PathBuf>>>,
    pub active_commands: Arc<crate::run::ActiveCommands>,
    /// lines scrolled up from the bottom
    pub scroll: usize,
    /// `path:line` references from the latest answer, jumpable with 1-9
    pub refs: Vec<(String, u32)>,
    pub cfg: Option<AiConfig>,
    pub provider_options: crate::llm::ProviderOptions,
    pub started: Instant,
    /// when the current run last showed any sign of life (text, a tool, an answer)
    pub last_ev: Instant,
    pub rect: ratatui::layout::Rect,
    /// screen row of the input line, and of each visible `[n] path:line` ref (for clicks)
    pub input_row: u16,
    pub ref_rows: Vec<(u16, usize)>,
    /// highlighted index and visible `(row, match_idx)` rows of the `/` command menu
    pub slash_sel: usize,
    pub slash_rows: Vec<(u16, usize)>,
    /// clickable `[x0, x1)` column span of the effort lever on the AI panel's top border
    pub effort_cols: Option<(u16, u16)>,
    /// prompt tokens of the newest request, as the server counted them
    pub context_used: Option<u64>,
}

impl Chat {
    pub fn new(cfg: Option<AiConfig>) -> Self {
        Chat {
            saved_revision: None,
            folds: Default::default(),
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
            owned: Default::default(),
            allowed: Default::default(),
            read_folders: Default::default(),
            active_commands: Default::default(),
            scroll: 0,
            refs: vec![],
            cfg,
            provider_options: Default::default(),
            started: Instant::now(),
            last_ev: Instant::now(),
            rect: Default::default(),
            input_row: 0,
            ref_rows: vec![],
            slash_sel: 0,
            slash_rows: vec![],
            effort_cols: None,
            context_used: None,
        }
    }

    pub fn from_saved(cfg: Option<AiConfig>, raw: Option<&str>) -> Self {
        let mut c = Self::new(cfg);
        let Some(raw) = raw else { return c };
        c.saved_revision = Some(crate::memory::chat_revision(raw));
        let Ok(v) = serde_json::from_str::<Value>(raw) else {
            return c;
        };
        if let Some(arr) = v.get("items").and_then(Value::as_array) {
            for entry in arr {
                let kind = entry.get("kind").and_then(Value::as_str).unwrap_or("");
                let Some(text) = entry.get("text").and_then(Value::as_str) else {
                    continue;
                };
                match kind {
                    "user" => c.items.push(Item::User(text.to_string())),
                    "assistant" => c.items.push(Item::Assistant(text.to_string())),
                    "error" => c.items.push(Item::Error(text.to_string())),
                    _ => {}
                }
            }
        }
        if let Some(arr) = v.get("msgs").and_then(Value::as_array) {
            c.msgs = arr.clone();
        }
        if let Some(arr) = v.get("refs").and_then(Value::as_array) {
            for entry in arr.iter().take(9) {
                if let (Some(p), Some(l)) = (
                    entry.get(0).and_then(Value::as_str),
                    entry.get(1).and_then(Value::as_u64),
                ) && let Ok(line) = u32::try_from(l)
                {
                    c.refs.push((p.to_string(), line));
                }
            }
        }
        c
    }
}

/// Build the chat document for the same checkpoint that saves folder memory.
pub fn snapshot(chat: &Chat, msgs: &[Value], preserve_turns: bool) -> String {
    let saved_items: Vec<Value> = chat
        .items
        .iter()
        .filter_map(|it| match it {
            Item::User(t) => Some(serde_json::json!({"kind": "user", "text": t})),
            Item::Assistant(t) => Some(serde_json::json!({"kind": "assistant", "text": t})),
            Item::Error(t) => Some(serde_json::json!({"kind": "error", "text": t})),
            Item::Tool(_) | Item::Info(_) => None,
        })
        .collect();
    // keep the latest 80 visible items so the file stays bounded
    let start = saved_items.len().saturating_sub(80);
    let items: Vec<Value> = saved_items[start..].to_vec();
    // Prompts are rebuilt from current settings and memory for each request.
    let mut msgs: Vec<_> = msgs
        .iter()
        .filter(|m| m["role"] != "system")
        .cloned()
        .collect();
    if preserve_turns {
        crate::llm::trim_prior_turns(&mut msgs);
    } else {
        let limits = chat.cfg.as_ref().map_or(
            crate::llm::Limits::new(crate::llm::DEFAULT_CONTEXT, crate::llm::DEFAULT_COMPACT_AT),
            crate::llm::Limits::of,
        );
        crate::llm::compact_for_save(&mut msgs, limits);
    }
    let refs: Vec<Value> = chat
        .refs
        .iter()
        .map(|(p, l)| serde_json::json!([p, l]))
        .collect();
    let doc = serde_json::json!({
        "items": items,
        "msgs": msgs,
        "refs": refs,
    });
    doc.to_string()
}

/// Restore the whole turns a worker dropped when its proposed summary can't be saved.
pub fn restore_turns(previous: &[Value], completed: &[Value], compacted: usize) -> Vec<Value> {
    if compacted == 0 {
        return completed.to_vec();
    }
    let mut users = previous
        .iter()
        .enumerate()
        .filter(|(_, msg)| msg["role"] == "user");
    let Some((start, _)) = users.next() else {
        return completed.to_vec();
    };
    let end = users
        .nth(compacted - 1)
        .map_or(previous.len(), |(index, _)| index);
    let system = usize::from(completed.first().is_some_and(|m| m["role"] == "system"));
    completed[..system]
        .iter()
        .chain(previous[start..end].iter())
        .chain(completed[system..].iter())
        .cloned()
        .collect()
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
        let line = l
            .split('-')
            .next()
            .and_then(|n| n.parse::<u32>().ok())
            .filter(|&n| n > 0);
        let Some(line) = line else { continue };
        let norm = p.replace('\\', "/");
        let p = norm.trim_start_matches("./");
        if files.iter().any(|f| f == p) && !out.iter().any(|(q, n)| q == p && *n == line) {
            out.push((p.to_string(), line));
        }
        if out.len() >= 9 {
            break;
        }
    }
    out
}

/// Word-wrap to `width` display cells; over-long words are hard-split.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let disp_w = |s: &str| -> usize { s.chars().map(crate::editor::char_display_width).sum() };
    let mut out = vec![];
    for line in text.lines() {
        let mut cur = String::new();
        let mut n = 0usize;
        let indent: String = line.chars().take_while(|c| *c == ' ').collect();
        let indent_w = indent.len().min(width.saturating_sub(4));
        let indent = &indent[..indent_w];
        for word in line.split(' ').filter(|w| !w.is_empty()) {
            let wl = disp_w(word);
            if n > 0 && n + 1 + wl > width {
                out.push(std::mem::take(&mut cur));
                cur = indent.to_string();
                n = indent_w;
            }
            if wl > width {
                for ch in word.chars() {
                    let cw = crate::editor::char_display_width(ch);
                    if n > 0 && n + cw > width {
                        out.push(std::mem::take(&mut cur));
                        n = 0;
                    }
                    cur.push(ch);
                    n += cw;
                }
                continue;
            }
            if n > 0 && !cur.trim().is_empty() {
                cur.push(' ');
                n += 1;
            } else if cur.is_empty() {
                cur.push_str(indent);
                n = indent_w;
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

/// Wrap a fenced code-block line to `width` display cells without collapsing spaces.
pub fn wrap_code(line: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let cleaned = crate::git::clean(line);
    if cleaned.is_empty() {
        return vec![String::new()];
    }
    let mut out = vec![];
    let mut cur = String::new();
    let mut col = 0usize;
    for ch in cleaned.chars() {
        let cw = crate::editor::char_display_width(ch);
        if col > 0 && col + cw > width {
            out.push(std::mem::take(&mut cur));
            col = 0;
        }
        cur.push(ch);
        col += cw;
    }
    if !cur.is_empty() || out.is_empty() {
        out.push(cur);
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
    fn wrap_code_preserves_indentation_and_internal_spaces() {
        assert_eq!(wrap_code("    let x   = 1;", 40), vec!["    let x   = 1;"]);
        assert_eq!(wrap_code("\ta  b", 40), vec!["    a  b"]);
        assert_eq!(wrap_code("", 40), vec![""]);
        assert_eq!(
            wrap_code("    abcd    efgh", 8),
            vec!["    abcd", "    efgh"]
        );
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
        // wide CJK characters wrap by display width (2 cells each), never exceeding width
        let cjk = wrap("你好世界你好世界", 8);
        assert_eq!(cjk, vec!["你好世界", "你好世界"]);
    }
}
