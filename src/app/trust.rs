//! Asking before a formatter from the repository runs.

use super::*;

impl App {
    pub(super) fn gate(&self, path: &str) -> Gate {
        let Some(what) = fmt::repo_program(&self.root, path, &self.cfg) else {
            return Gate::Run;
        };
        let saved = self
            .trust_path
            .as_ref()
            .is_some_and(|f| config::is_trusted(f, &self.root, self.cfg.repo_sig));
        if self.trust_session || saved {
            Gate::Run
        } else if self.trust_skip {
            Gate::Skip
        } else {
            Gate::Ask(what)
        }
    }

    pub(super) fn trust_key(&mut self, k: KeyEvent) {
        let Some((_, then_save)) = self.trust_ask.clone() else {
            return;
        };
        match k.code {
            KeyCode::Char('y') => {
                self.trust_ask = None;
                self.trust_session = true;
                let saved = self
                    .trust_path
                    .as_ref()
                    .map(|f| config::trust(f, &self.root, self.cfg.repo_sig));
                if then_save {
                    self.save_open()
                } else {
                    self.format_open();
                }
                if let Some(Err(e)) = saved {
                    self.msg = format!("trusted for this session only: could not save ({e})");
                }
            }
            KeyCode::Char('n') | KeyCode::Esc => {
                self.trust_ask = None;
                self.trust_skip = true;
                if then_save {
                    self.save_open();
                } else {
                    self.msg = "skipped the repository's formatter for this session".into();
                }
            }
            _ => {}
        }
    }
}
