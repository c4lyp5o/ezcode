//! Asking before a formatter from the repository runs.

use super::*;

impl App {
    pub(super) fn gate(&self, path: &str) -> Gate {
        let Some(what) = fmt::repo_program(&self.root, path, &self.cfg) else {
            return Gate::Run;
        };
        let sig = self.cfg.repo_sig;
        let saved = self
            .trust
            .path
            .as_ref()
            .is_some_and(|f| config::is_trusted(f, &self.root, sig));
        if self.trust.session == Some(sig) || saved {
            Gate::Run
        } else if self.trust.skip == Some(sig) {
            Gate::Skip
        } else {
            Gate::Ask(what)
        }
    }

    pub(super) fn trust_key(&mut self, k: KeyEvent) {
        let Some((_, then_save)) = self.trust.ask.clone() else {
            return;
        };
        let sig = self.cfg.repo_sig;
        match k.code {
            KeyCode::Char('y') => {
                self.trust.ask = None;
                self.trust.session = Some(sig);
                self.trust.skip = None;
                let saved = self
                    .trust
                    .path
                    .as_ref()
                    .map(|f| config::trust(f, &self.root, sig));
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
                self.trust.ask = None;
                self.trust.skip = Some(sig);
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
