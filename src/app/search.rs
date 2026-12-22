//! Searching the diff or file being read.

use super::*;

pub struct SearchQuery {
    smart: bool,
    ascii: bool,
    q: String,
}

impl SearchQuery {
    pub fn new(raw: &str) -> Option<Self> {
        if raw.is_empty() {
            return None;
        }
        let smart = raw.chars().any(char::is_uppercase);
        let q = if smart {
            raw.to_string()
        } else {
            raw.to_lowercase()
        };
        let ascii = q.is_ascii();
        Some(Self { smart, ascii, q })
    }

    pub fn new_case_insensitive(raw: &str) -> Option<Self> {
        if raw.is_empty() {
            return None;
        }
        let q = raw.to_lowercase();
        let ascii = q.is_ascii();
        Some(Self {
            smart: false,
            ascii,
            q,
        })
    }

    pub fn matches(&self, t: &str) -> bool {
        if self.smart {
            t.contains(&self.q)
        } else if self.ascii {
            let needle = self.q.as_bytes();
            t.as_bytes()
                .windows(needle.len())
                .any(|w| w.eq_ignore_ascii_case(needle))
        } else {
            t.to_lowercase().contains(&self.q)
        }
    }

    pub fn find_char_col(&self, t: &str) -> Option<usize> {
        if self.smart {
            let b = t.find(&self.q)?;
            Some(t[..b].chars().count())
        } else if self.ascii {
            let needle = self.q.as_bytes();
            let b = t
                .as_bytes()
                .windows(needle.len())
                .position(|w| w.eq_ignore_ascii_case(needle))?;
            Some(t.get(..b).map_or(0, |s| s.chars().count()))
        } else {
            // Non-ASCII lowercase fallback: scan character positions so lowercasing length diffs stay aligned
            for (char_idx, (byte_idx, _)) in t.char_indices().enumerate() {
                if t[byte_idx..].to_lowercase().starts_with(&self.q) {
                    return Some(char_idx);
                }
            }
            None
        }
    }

    pub fn matches_row(&self, app: &App, row_idx: usize) -> bool {
        match app.view {
            View::Diff => {
                let Some(f) = app.cur_diff() else {
                    return false;
                };
                let Some(row) = app.rows.get(row_idx) else {
                    return false;
                };
                let text = |p: &Option<Pos>| {
                    p.is_some_and(|(h, l)| self.matches(&f.hunks[h].lines[l].text))
                };
                match row {
                    Row::Line(h, l) => self.matches(&f.hunks[*h].lines[*l].text),
                    Row::Pair(a, b) => text(a) || text(b),
                    _ => false,
                }
            }
            View::Files => app
                .open
                .as_ref()
                .and_then(|o| o.buf.lines.get(row_idx))
                .is_some_and(|l| self.matches(l)),
        }
    }
}

impl App {
    pub fn search_query(&self) -> Option<SearchQuery> {
        SearchQuery::new(&self.search)
    }

    pub(super) fn search_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Esc => self.searching = false,
            KeyCode::Char('u') if ctrl => self.search_input.clear(),
            KeyCode::Char('w') if ctrl => {
                let t = self.search_input.trim_end().len();
                let cut = self.search_input[..t].rfind(' ').map_or(0, |i| i + 1);
                self.search_input.truncate(cut);
            }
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
            KeyCode::Char(c) if !ctrl => self.search_input.push(c),
            _ => {}
        }
    }

    /// Rows of the current content that contain the search text. Case is ignored
    /// unless the search has a capital letter.
    pub fn search_rows(&self) -> Vec<usize> {
        let Some(sq) = self.search_query() else {
            return vec![];
        };
        match self.view {
            View::Diff => {
                let Some(f) = self.cur_diff() else {
                    return vec![];
                };
                let text =
                    |p: &Option<Pos>| p.is_some_and(|(h, l)| sq.matches(&f.hunks[h].lines[l].text));
                self.rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| match r {
                        Row::Line(h, l) => sq.matches(&f.hunks[*h].lines[*l].text),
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
                        .filter(|(_, l)| sq.matches(l))
                        .map(|(i, _)| i)
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    fn unfold_matching_hunks(&mut self, file_idx: usize, sq: &SearchQuery) -> bool {
        let Some(f) = self.files.get(file_idx) else {
            return false;
        };
        let path = f.path.clone();
        let mut unfolded = false;
        for h in &f.hunks {
            if h.lines.iter().any(|l| sq.matches(&l.text)) {
                let key = (path.clone(), h.header.trim_end().to_string());
                if self.folded.remove(&key) {
                    unfolded = true;
                }
            }
        }
        unfolded
    }

    /// Move the next (or previous) match to the top of the view, wrapping round.
    /// In Diff view, steps into the next / previous changed file before wrapping.
    /// `here` also accepts a match on the top row itself.
    pub(super) fn jump_match(&mut self, forward: bool, here: bool) {
        let Some(sq) = self.search_query() else {
            return;
        };
        if self.view == View::Diff {
            let vis = self.visible_diff();
            if let Some(&cur_fi) = vis.get(self.sel_diff)
                && here
                && self.unfold_matching_hunks(cur_fi, &sq)
            {
                self.build_rows();
                self.clamp();
            }
            let hits = self.search_rows();
            let s = self.scroll;
            let local = if forward {
                hits.iter().copied().find(|&r| r > s || (here && r == s))
            } else {
                hits.iter().rev().copied().find(|&r| r < s)
            };
            if let Some(pick) = local {
                self.scroll = pick;
                self.clamp();
                let n = hits.iter().position(|&r| r == pick).unwrap_or(0) + 1;
                self.msg = format!(
                    "match {n} of {} — N / P next / previous, Esc clears",
                    hits.len()
                );
                return;
            }
            // try subsequent / preceding changed files in the diff list
            for step in 1..vis.len() {
                let next_pos = if forward {
                    (self.sel_diff + step) % vis.len()
                } else {
                    (self.sel_diff + vis.len() - step) % vis.len()
                };
                let fi = vis[next_pos];
                let has_match = self.files[fi]
                    .hunks
                    .iter()
                    .any(|h| h.lines.iter().any(|l| sq.matches(&l.text)));
                if has_match {
                    self.unfold_matching_hunks(fi, &sq);
                    self.select(next_pos);
                    let new_hits = self.search_rows();
                    if let Some(&pick) = if forward {
                        new_hits.first()
                    } else {
                        new_hits.last()
                    } {
                        self.scroll = pick;
                        self.clamp();
                        let n = if forward { 1 } else { new_hits.len() };
                        let path = self.files[fi].path.clone();
                        self.msg = format!(
                            "match {n} of {} in {path} — N / P next / previous, Esc clears",
                            new_hits.len()
                        );
                        return;
                    }
                }
            }
            // no other changed file matched; unfold current file if needed and wrap within it
            if let Some(&cur_fi) = vis.get(self.sel_diff)
                && self.unfold_matching_hunks(cur_fi, &sq)
            {
                self.build_rows();
                self.clamp();
            }
            let hits = self.search_rows();
            if hits.is_empty() {
                self.msg = format!("no match for {} in changed files", self.search);
                return;
            }
            let pick = if forward {
                hits[0]
            } else {
                hits[hits.len() - 1]
            };
            self.scroll = pick;
            self.clamp();
            let n = hits.iter().position(|&r| r == pick).unwrap_or(0) + 1;
            self.msg = format!(
                "match {n} of {} (wrapped) — N / P next / previous, Esc clears",
                hits.len()
            );
            return;
        }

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
            o.buf.col = o
                .buf
                .lines
                .get(pick)
                .and_then(|l| sq.find_char_col(l))
                .unwrap_or(0);
            o.buf.clamp_cursor();
            let code_w = self.view_w.saturating_sub(8).max(1);
            let vcol = o.buf.visual_col();
            if vcol < self.hscroll {
                self.hscroll = vcol;
            } else if vcol >= self.hscroll + code_w {
                self.hscroll = vcol + 1 - code_w;
            }
        }
        let n = hits.iter().position(|&r| r == pick).unwrap_or(0) + 1;
        let wrap = if wrapped { " (wrapped)" } else { "" };
        self.msg = format!(
            "match {n} of {}{wrap} — N / P next / previous, Esc clears",
            hits.len()
        );
    }
}
