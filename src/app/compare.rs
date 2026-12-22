//! Comparing against a branch, tag or commit, with ref completion and commit log picker.

use super::*;

impl App {
    pub(super) fn open_commits(&mut self) {
        if self.view == View::Files && self.guard_dirty_switch(None) {
            return;
        }
        let entries = git::recent_commits(&self.root, 60);
        if entries.is_empty() {
            self.msg = "no commits in this repository yet".into();
            return;
        }
        self.log.list = entries;
        self.log.sel = 0;
        self.log.top = 0;
        self.log.base = None;
        self.log.open = true;
    }

    pub(super) fn commits_key(&mut self, k: KeyEvent) {
        let n = self.log.list.len();
        if n == 0 {
            self.log.open = false;
            return;
        }
        match k.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('H') => {
                self.log.open = false;
                self.log.base = None;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.log.sel = (self.log.sel + 1).min(n - 1);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.log.sel = self.log.sel.saturating_sub(1);
            }
            KeyCode::PageDown => {
                self.log.sel = (self.log.sel + 10).min(n - 1);
            }
            KeyCode::PageUp => {
                self.log.sel = self.log.sel.saturating_sub(10);
            }
            KeyCode::Char('g') | KeyCode::Home => self.log.sel = 0,
            KeyCode::Char('G') | KeyCode::End => self.log.sel = n - 1,
            KeyCode::Char(' ') => {
                if self.log.base == Some(self.log.sel) {
                    self.log.base = None;
                } else {
                    self.log.base = Some(self.log.sel);
                }
            }
            KeyCode::Char('c') => {
                let c = self.log.list[self.log.sel].clone();
                let spec = format!("{}...HEAD", c.short);
                self.apply_commit_spec(
                    spec,
                    format!("diff: {}...HEAD — b returns to normal bases", c.short),
                );
            }
            KeyCode::Enter => {
                let sel = self.log.sel;
                if let Some(base) = self.log.base.filter(|&b| b != sel) {
                    // commits are newest-first, so larger index is older
                    let older = &self.log.list[base.max(sel)];
                    let newer = &self.log.list[base.min(sel)];
                    let spec = format!("{}..{}", older.short, newer.short);
                    let label = format!("diff: {spec} — b returns to normal bases");
                    self.apply_commit_spec(spec, label);
                } else {
                    let c = self.log.list[sel].clone();
                    let spec = git::commit_diff_spec(&self.root, &c.hash, &c.short);
                    let label = format!(
                        "diff: commit {} {} — b returns to normal bases",
                        c.short, c.subject
                    );
                    self.apply_commit_spec(spec, label);
                }
            }
            _ => self.msg = "no action for that key — ? for help".into(),
        }
    }

    fn apply_commit_spec(&mut self, spec: String, msg: String) {
        self.log.open = false;
        self.log.base = None;
        self.view = View::Diff;
        self.filter.clear();
        self.compare = Some(spec);
        self.sel_diff = 0;
        self.reload(true);
        self.select(0);
        self.msg = msg;
    }

    pub(super) fn compare_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Esc => self.comparing = false,
            KeyCode::Char('u') if ctrl => self.compare_input.clear(),
            KeyCode::Char('w') if ctrl => {
                let t = self.compare_input.trim_end().len();
                let cut = self.compare_input[..t].rfind(' ').map_or(0, |i| i + 1);
                self.compare_input.truncate(cut);
            }
            KeyCode::Backspace => {
                self.compare_input.pop();
            }
            KeyCode::Tab => {
                // complete the typed ref; the commit picker is H
                self.complete_ref();
            }
            KeyCode::Enter if self.compare_input.trim().is_empty() => {
                self.comparing = false;
                self.set_base(self.base_idx);
            }
            KeyCode::Enter => match git::compare_spec(&self.root, &self.compare_input) {
                Ok(spec) => {
                    self.comparing = false;
                    self.compare = Some(spec);
                    self.sel_diff = 0;
                    self.reload(true);
                    self.select(0);
                    self.msg = format!("diff: {} — b returns to normal bases", self.base().label());
                }
                Err(e) => self.msg = e,
            },
            KeyCode::Char(c) if !ctrl => self.compare_input.push(c),
            _ => {}
        }
    }

    /// Complete the ref being typed (the part after any `..` or `...`).
    pub(super) fn complete_ref(&mut self) {
        let cut = match self.compare_input.find("...") {
            Some(i) => i + 3,
            None => self.compare_input.find("..").map_or(0, |i| i + 2),
        };
        let typed = self.compare_input[cut..].to_string();
        let hits: Vec<&String> = self.refs.iter().filter(|r| r.starts_with(&typed)).collect();
        let Some(first) = hits.first() else {
            self.msg = format!("no ref starts with {typed}");
            return;
        };
        let common = hits.iter().fold(first.to_string(), |acc, r| {
            acc.chars()
                .zip(r.chars())
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a)
                .collect()
        });
        self.compare_input.replace_range(cut.., &common);
        if hits.len() > 1 {
            let list: Vec<&str> = hits.iter().take(6).map(|s| s.as_str()).collect();
            let more = if hits.len() > 6 { "  …" } else { "" };
            self.msg = format!("{}{more}", list.join("  "));
        }
    }
}
