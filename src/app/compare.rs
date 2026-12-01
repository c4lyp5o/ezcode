//! Comparing against a branch, tag or commit, with ref completion.

use super::*;

impl App {
    pub(super) fn compare_key(&mut self, k: KeyEvent) {
        match k.code {
            KeyCode::Esc => self.comparing = false,
            KeyCode::Backspace => {
                self.compare_input.pop();
            }
            KeyCode::Tab => self.complete_ref(),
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
            KeyCode::Char(c) if !k.modifiers.contains(KeyModifiers::CONTROL) => {
                self.compare_input.push(c)
            }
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
