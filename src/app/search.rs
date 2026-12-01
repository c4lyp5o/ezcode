//! Searching the diff or file being read.

use super::*;

impl App {
    pub(super) fn search_key(&mut self, k: KeyEvent) {
        match k.code {
            KeyCode::Esc => self.searching = false,
            KeyCode::Backspace => {
                self.search_input.pop();
            }
            KeyCode::Enter => {
                self.searching = false;
                self.search = self.search_input.clone();
                if !self.search.is_empty() {
                    self.jump_match(true, true);
                }
            }
            KeyCode::Char(c) if !k.modifiers.contains(KeyModifiers::CONTROL) => {
                self.search_input.push(c)
            }
            _ => {}
        }
    }

    /// Rows of the current content that contain the search text. Case is ignored
    /// unless the search has a capital letter.
    pub fn search_rows(&self) -> Vec<usize> {
        if self.search.is_empty() {
            return vec![];
        }
        let smart = self.search.chars().any(char::is_uppercase);
        let q = if smart {
            self.search.clone()
        } else {
            self.search.to_lowercase()
        };
        let hit = |t: &str| {
            if smart {
                t.contains(&q)
            } else {
                t.to_lowercase().contains(&q)
            }
        };
        match self.view {
            View::Diff => {
                let Some(f) = self.cur_diff() else {
                    return vec![];
                };
                let text = |p: &Option<Pos>| p.is_some_and(|(h, l)| hit(&f.hunks[h].lines[l].text));
                self.rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| match r {
                        Row::Line(h, l) => hit(&f.hunks[*h].lines[*l].text),
                        Row::Pair(a, b) => text(a) || text(b),
                        _ => false,
                    })
                    .map(|(i, _)| i)
                    .collect()
            }
            View::Files => self
                .open
                .as_ref()
                .map(|o| {
                    o.buf
                        .lines
                        .iter()
                        .enumerate()
                        .filter(|(_, l)| hit(l))
                        .map(|(i, _)| i)
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    /// Move the next (or previous) match to the top of the view, wrapping round.
    /// `here` also accepts a match on the top row itself.
    pub(super) fn jump_match(&mut self, forward: bool, here: bool) {
        let hits = self.search_rows();
        if hits.is_empty() {
            self.msg = format!("no match for {} in this file", self.search);
            return;
        }
        let s = self.scroll;
        let (pick, wrapped) = if forward {
            match hits.iter().find(|&&r| r > s || (here && r == s)) {
                Some(&r) => (r, false),
                None => (hits[0], true),
            }
        } else {
            match hits.iter().rev().find(|&&r| r < s) {
                Some(&r) => (r, false),
                None => (hits[hits.len() - 1], true),
            }
        };
        self.scroll = pick;
        self.clamp();
        if self.view == View::Files
            && let Some(o) = &mut self.open
        {
            o.buf.row = pick;
            o.buf.col = 0;
            o.buf.clamp_cursor();
        }
        let n = hits.iter().position(|&r| r == pick).unwrap_or(0) + 1;
        let wrap = if wrapped { " (wrapped)" } else { "" };
        self.msg = format!(
            "match {n} of {}{wrap} — n / N next / previous, Esc clears",
            hits.len()
        );
    }
}
