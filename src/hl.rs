use crate::git::{Kind, Seg, clean};
use crate::theme::ThemeMode;
use ratatui::style::Color;
use syntect::easy::HighlightLines;
use syntect::highlighting::{Theme, ThemeSet};
use syntect::parsing::{SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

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
        let name = path.rsplit('/').next().unwrap_or(path);
        let ext = name.rsplit_once('.').map(|x| x.1).unwrap_or("");
        self.ss
            .find_syntax_by_extension(name)
            .or_else(|| self.ss.find_syntax_by_extension(ext))
            .unwrap_or_else(|| self.ss.find_syntax_plain_text())
    }

    /// Highlight a sequence of lines (tabs already expanded) as one stream.
    pub fn lines(&self, path: &str, lines: &[&str], mode: ThemeMode) -> Vec<Vec<Seg>> {
        let mut h = HighlightLines::new(self.syntax(path), self.theme(mode));
        let joined: String = lines.iter().flat_map(|l| [*l, "\n"]).collect();
        let mut out = Vec::with_capacity(lines.len());
        let fallback_fg = match mode {
            ThemeMode::Dark => Color::Rgb(189, 189, 192),
            ThemeMode::Light => Color::Rgb(63, 65, 70),
        };
        for l in LinesWithEndings::from(&joined) {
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
}
