use crate::git::{Kind, Seg, clean};
use crate::theme::ThemeMode;
use ratatui::style::Color;
use syntect::easy::HighlightLines;
use syntect::highlighting::{HighlightState, Highlighter as SynHighlighter, Theme, ThemeSet};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

/// Lines longer than this (in bytes) are shown without syntax colours. Minified bundles
/// carry lines of 100k+ characters, and highlighting one can take minutes.
const MAX_HL_LINE: usize = 2_000;

#[derive(Clone, PartialEq, Eq)]
pub struct LineState {
    parse: ParseState,
    hl: HighlightState,
}

pub struct Highlighter {
    ss: SyntaxSet,
    dark: Theme,
    light: Theme,
}

impl Highlighter {
    pub fn new() -> Self {
        let ts = ThemeSet::load_defaults();
        Highlighter {
            ss: SyntaxSet::load_defaults_newlines(),
            dark: ts.themes["base16-ocean.dark"].clone(),
            light: ts.themes["InspiredGitHub"].clone(),
        }
    }

    fn theme(&self, mode: ThemeMode) -> &Theme {
        match mode {
            ThemeMode::Dark => &self.dark,
            ThemeMode::Light => &self.light,
        }
    }

    fn syntax(&self, path: &str) -> &SyntaxReference {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        let ext = name
            .rsplit_once('.')
            .map(|x| x.1.to_ascii_lowercase())
            .unwrap_or_default();
        self.ss
            .find_syntax_by_extension(name)
            .or_else(|| self.ss.find_syntax_by_extension(&ext))
            .or_else(|| {
                let alias = match ext.as_str() {
                    "ts" | "tsx" | "jsx" | "mjs" | "cjs" | "mts" | "cts" => Some("js"),
                    "jsonc" | "jsonl" | "webmanifest" => Some("json"),
                    "toml" | "conf" | "cfg" | "ezcode" => Some("ini"),
                    "zsh" | "bash" | "fish" | "env" => Some("sh"),
                    "vue" | "svelte" => Some("html"),
                    "mdx" => Some("md"),
                    "hpp" | "hxx" | "cc" | "cxx" => Some("cpp"),
                    _ => match name {
                        "Containerfile" => Some("Dockerfile"),
                        ".ezcode" | ".ezcode.conf" => Some("ini"),
                        _ => None,
                    },
                };
                alias.and_then(|a| self.ss.find_syntax_by_extension(a))
            })
            .unwrap_or_else(|| self.ss.find_syntax_plain_text())
    }

    fn fallback_fg(mode: ThemeMode) -> Color {
        match mode {
            ThemeMode::Dark => Color::Rgb(189, 189, 192),
            ThemeMode::Light => Color::Rgb(63, 65, 70),
        }
    }

    fn step_line(&self, h: &mut HighlightLines, line_no_nl: &str, fallback_fg: Color) -> Vec<Seg> {
        if line_no_nl.len() > MAX_HL_LINE {
            return vec![(fallback_fg, clean(line_no_nl))];
        }
        let mut with_nl = String::with_capacity(line_no_nl.len() + 1);
        with_nl.push_str(line_no_nl);
        with_nl.push('\n');
        match h.highlight_line(&with_nl, &self.ss) {
            Ok(r) => r
                .into_iter()
                .map(|(s, t)| {
                    let c = s.foreground;
                    (
                        Color::Rgb(c.r, c.g, c.b),
                        t.trim_end_matches('\n').to_string(),
                    )
                })
                .filter(|(_, t)| !t.is_empty())
                .collect(),
            Err(_) => vec![(fallback_fg, clean(line_no_nl))],
        }
    }

    /// Highlight all lines from scratch and record per-line start states for incremental edits.
    pub fn lines_stateful(
        &self,
        path: &str,
        lines: &[String],
        mode: ThemeMode,
    ) -> (Vec<Vec<Seg>>, Vec<LineState>) {
        let syntax = self.syntax(path);
        let theme = self.theme(mode);
        let fallback_fg = Self::fallback_fg(mode);
        let syn_hl = SynHighlighter::new(theme);
        let mut state = LineState {
            parse: ParseState::new(syntax),
            hl: HighlightState::new(&syn_hl, ScopeStack::new()),
        };
        let mut out = Vec::with_capacity(lines.len());
        let mut states = Vec::with_capacity(lines.len());
        for raw in lines {
            states.push(state.clone());
            let cleaned = clean(raw);
            let mut h = HighlightLines::from_state(theme, state.hl, state.parse);
            out.push(self.step_line(&mut h, &cleaned, fallback_fg));
            let (hl, parse) = h.state();
            state = LineState { parse, hl };
        }
        (out, states)
    }

    /// Incrementally update `out` and `states` starting at `from_row`, stopping as soon as
    /// parser/highlight state converges with the existing cached state for subsequent lines.
    pub fn update_from(
        &self,
        path: &str,
        raw_lines: &[String],
        mode: ThemeMode,
        from_row: usize,
        out: &mut Vec<Vec<Seg>>,
        states: &mut Vec<LineState>,
    ) {
        if raw_lines.len() > 20_000 || states.is_empty() || from_row == 0 && out.is_empty() {
            *states = Vec::new();
            let p_fg = Self::fallback_fg(mode);
            if raw_lines.len() > 20_000 {
                *out = raw_lines.iter().map(|l| vec![(p_fg, clean(l))]).collect();
            } else {
                let (new_out, new_states) = self.lines_stateful(path, raw_lines, mode);
                *out = new_out;
                *states = new_states;
            }
            return;
        }
        let old_len = out.len();
        let new_len = raw_lines.len();
        let start = from_row
            .min(states.len().saturating_sub(1))
            .min(new_len.saturating_sub(1));
        let min_end = if new_len > old_len {
            (start + 1 + (new_len - old_len)).min(new_len)
        } else {
            (start + 1).min(new_len)
        };
        if new_len > old_len {
            let added = new_len - old_len;
            let ins_at = (start + 1).min(old_len);
            let dummy_state = states[start].clone();
            states.splice(ins_at..ins_at, std::iter::repeat_n(dummy_state, added));
            out.splice(ins_at..ins_at, std::iter::repeat_n(Vec::new(), added));
        } else if new_len < old_len {
            let removed = old_len - new_len;
            let del_at = (start + 1).min(new_len);
            states.drain(del_at..del_at + removed);
            out.drain(del_at..del_at + removed);
        }

        let theme = self.theme(mode);
        let fallback_fg = Self::fallback_fg(mode);
        let mut state = if start == 0 {
            let syn_hl = SynHighlighter::new(theme);
            LineState {
                parse: ParseState::new(self.syntax(path)),
                hl: HighlightState::new(&syn_hl, ScopeStack::new()),
            }
        } else {
            states[start].clone()
        };

        for row in start..new_len {
            if row >= min_end && states[row] == state {
                break;
            }
            states[row] = state.clone();
            let cleaned = clean(&raw_lines[row]);
            let mut h = HighlightLines::from_state(theme, state.hl, state.parse);
            out[row] = self.step_line(&mut h, &cleaned, fallback_fg);
            let (hl, parse) = h.state();
            state = LineState { parse, hl };
        }
    }

    /// Highlight a sequence of lines (tabs already expanded) as one stream.
    pub fn lines(&self, path: &str, lines: &[&str], mode: ThemeMode) -> Vec<Vec<Seg>> {
        let mut h = HighlightLines::new(self.syntax(path), self.theme(mode));
        let joined: String = lines.iter().flat_map(|l| [*l, "\n"]).collect();
        let mut out = Vec::with_capacity(lines.len());
        let fallback_fg = Self::fallback_fg(mode);
        for l in LinesWithEndings::from(&joined) {
            if l.len() > MAX_HL_LINE {
                out.push(vec![(fallback_fg, l.trim_end_matches('\n').to_string())]);
                continue;
            }
            let segs = match h.highlight_line(l, &self.ss) {
                Ok(r) => r
                    .into_iter()
                    .map(|(s, t)| {
                        let c = s.foreground;
                        (
                            Color::Rgb(c.r, c.g, c.b),
                            t.trim_end_matches('\n').to_string(),
                        )
                    })
                    .filter(|(_, t)| !t.is_empty())
                    .collect(),
                Err(_) => vec![(fallback_fg, clean(l.trim_end_matches('\n')))],
            };
            out.push(segs);
        }
        out
    }

    pub fn diff_file(&self, f: &mut crate::git::FileDiff, mode: ThemeMode) {
        let path = f.path.clone();
        for h in &mut f.hunks {
            for side_del in [false, true] {
                let idx: Vec<usize> = (0..h.lines.len())
                    .filter(|&i| (h.lines[i].kind == Kind::Del) == side_del)
                    .collect();
                let texts: Vec<&str> = idx.iter().map(|&i| h.lines[i].text.as_str()).collect();
                let hl = self.lines(&path, &texts, mode);
                for (i, segs) in idx.into_iter().zip(hl) {
                    h.lines[i].hl = segs;
                }
            }
        }
    }

    pub fn diff(&self, files: &mut [crate::git::FileDiff], mode: ThemeMode) {
        let total: usize = files
            .iter()
            .flat_map(|f| &f.hunks)
            .map(|h| h.lines.len())
            .sum();
        if total > 30_000 {
            return;
        }
        for f in files {
            self.diff_file(f, mode);
        }
    }

    /// Highlight `files`, moving already-highlighted hunks from `prev` when `(path, hash)` matches.
    pub fn diff_reuse(
        &self,
        files: &mut [crate::git::FileDiff],
        prev: Vec<crate::git::FileDiff>,
        mode: ThemeMode,
    ) {
        let total: usize = files
            .iter()
            .flat_map(|f| &f.hunks)
            .map(|h| h.lines.len())
            .sum();
        if total > 30_000 {
            return;
        }
        let mut cache: std::collections::HashMap<(String, u64), Vec<crate::git::Hunk>> = prev
            .into_iter()
            .filter(|f| {
                f.hunks
                    .iter()
                    .flat_map(|h| &h.lines)
                    .all(|l| l.text.is_empty() || !l.hl.is_empty())
            })
            .map(|f| ((f.path, f.hash), f.hunks))
            .collect();
        for f in files {
            if let Some(old_hunks) = cache.remove(&(f.path.clone(), f.hash))
                && old_hunks.len() == f.hunks.len()
                && old_hunks
                    .iter()
                    .zip(&f.hunks)
                    .all(|(a, b)| a.lines.len() == b.lines.len() && a.header == b.header)
            {
                f.hunks = old_hunks;
            } else {
                self.diff_file(f, mode);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_every_line_and_keeps_text() {
        let h = Highlighter::new();
        let src = ["fn main() {", "", "    let x = 1;", "}"];
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let out = h.lines("src/main.rs", &src, mode);
            assert_eq!(out.len(), src.len());
            for (segs, line) in out.iter().zip(src) {
                let text: String = segs.iter().map(|(_, t)| t.as_str()).collect();
                assert_eq!(text, line);
            }
            assert!(
                out[0].len() > 1,
                "rust keywords should get their own segment"
            );
        }
    }

    #[test]
    fn unknown_extension_falls_back_to_plain_text() {
        let h = Highlighter::new();
        let out = h.lines("notes.zzz", &["just text"], ThemeMode::Dark);
        assert_eq!(out.len(), 1);
        let text: String = out[0].iter().map(|(_, t)| t.as_str()).collect();
        assert_eq!(text, "just text");
    }

    #[test]
    fn aliases_ts_and_incremental_updates_match_full_rehighlight() {
        let h = Highlighter::new();
        let ts = h.lines("src\\app.tsx", &["const x = 42;"], ThemeMode::Dark);
        assert!(
            ts[0].len() > 1,
            "TypeScript + backslash paths use JS syntax"
        );

        let mut raw: Vec<String> = vec![
            "fn a() {".into(),
            "    let x = 1;".into(),
            "}".into(),
            "fn b() { let y = 2; }".into(),
        ];
        let (mut inc, mut states) = h.lines_stateful("src/lib.rs", &raw, ThemeMode::Dark);
        // Single-line edit
        raw[1] = "    let x = \"hi\";".into();
        h.update_from(
            "src/lib.rs",
            &raw,
            ThemeMode::Dark,
            1,
            &mut inc,
            &mut states,
        );
        let (full, _) = h.lines_stateful("src/lib.rs", &raw, ThemeMode::Dark);
        assert_eq!(inc, full);

        // Multi-line insert (newline)
        raw.insert(2, "    let z = 3;".into());
        h.update_from(
            "src/lib.rs",
            &raw,
            ThemeMode::Dark,
            1,
            &mut inc,
            &mut states,
        );
        let (full, _) = h.lines_stateful("src/lib.rs", &raw, ThemeMode::Dark);
        assert_eq!(inc, full);

        // Line removal (backspace join)
        raw.remove(2);
        h.update_from(
            "src/lib.rs",
            &raw,
            ThemeMode::Dark,
            1,
            &mut inc,
            &mut states,
        );
        let (full, _) = h.lines_stateful("src/lib.rs", &raw, ThemeMode::Dark);
        assert_eq!(inc, full);
    }

    #[test]
    fn very_long_lines_stay_plain_and_fast() {
        let h = Highlighter::new();
        let long = format!("var a=1;{}", "x=f(a,\"s\")+[1,2];".repeat(20_000));
        let t = std::time::Instant::now();
        let out = h.lines(
            "app.min.js",
            &["let x = 1;", &long, "let y = 2;"],
            ThemeMode::Dark,
        );
        assert!(t.elapsed().as_secs() < 2, "took {:?}", t.elapsed());
        assert_eq!(out.len(), 3);
        assert_eq!(out[1].len(), 1, "one plain segment");
        assert_eq!(out[1][0].1, long);
        assert!(
            out[0].len() > 1 && out[2].len() > 1,
            "short lines keep colours"
        );
    }
}
