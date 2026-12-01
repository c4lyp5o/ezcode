//! The commit box and the AI-drafted commit message.

use super::*;

impl App {
    pub(super) fn open_commit(&mut self) {
        if !git::has_staged(&self.root) {
            self.msg = "nothing staged — y stages the hunk at the top".into();
            return;
        }
        self.commit_box.stat = git::staged_stat(&self.root);
        self.commit_box.open = true;
    }

    pub(super) fn commit_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Esc => {
                self.commit_box.open = false;
                if self.commit_box.drafting {
                    self.chat.cancel.store(true, Ordering::Relaxed);
                }
            }
            KeyCode::Char('s') if ctrl => {
                let message = self.commit_box.input.trim().to_string();
                if message.is_empty() {
                    self.msg = "write a message first, or Tab for an AI draft".into();
                    return;
                }
                match git::commit(&self.root, &format!("{message}\n")) {
                    Ok(done) => {
                        self.commit_box.open = false;
                        self.commit_box.input.clear();
                        self.msg = format!("committed {done}");
                        self.reload(true);
                    }
                    Err(e) => self.msg = e,
                }
            }
            KeyCode::Tab if !self.commit_box.drafting => self.draft_commit(),
            KeyCode::Char('u') if ctrl => self.commit_box.input.clear(),
            KeyCode::Char('w') if ctrl => {
                let t = self.commit_box.input.trim_end().len();
                let cut = self.commit_box.input[..t]
                    .rfind(char::is_whitespace)
                    .map_or(0, |i| {
                        i + self.commit_box.input[i..]
                            .chars()
                            .next()
                            .map_or(1, char::len_utf8)
                    });
                self.commit_box.input.truncate(cut);
            }
            KeyCode::Enter => self.commit_box.input.push('\n'),
            KeyCode::Backspace => {
                self.commit_box.input.pop();
            }
            KeyCode::Char(c) if !ctrl => self.commit_box.input.push(c),
            _ => {}
        }
    }

    /// Ask the AI for a commit message for the staged changes; it fills the commit box.
    pub(super) fn draft_commit(&mut self) {
        if self.chat.busy {
            self.msg = "AI is working — wait for it, or Ctrl-C cancels".into();
            return;
        }
        let prompt = "Write a git commit message for the staged changes. Read them with git_diff using base \"staged\". \
Reply with only the message inside a ```commit fenced block: a subject line in the imperative, at most 72 characters, \
then a blank line and a short body only if it helps explain why. Follow the style of recent commits (git_log). No notes, edits or other text outside the block."
            .to_string();
        self.chat_request("draft a commit message".into(), prompt, 4, true);
        if self.chat.busy {
            self.commit_box.drafting = true;
            self.msg = "AI is drafting a message…".into();
        }
    }
}

/// The commit message in an AI answer. Takes a ```commit block (also written as ``` with
/// `commit` on the next line), else the first fenced block, else the answer without
/// `@@@` lines.
pub(super) fn commit_draft(text: &str) -> Option<String> {
    let text = text.replace("\r\n", "\n");
    let mut blocks: Vec<(String, String)> = vec![];
    for (i, seg) in text.split("```").enumerate() {
        if i % 2 == 0 {
            continue;
        }
        let (mut lang, mut body) = seg.split_once('\n').unwrap_or((seg, ""));
        if lang.trim().is_empty()
            && let Some((first, rest)) = body.split_once('\n')
            && first.trim() == "commit"
        {
            (lang, body) = ("commit", rest);
        }
        blocks.push((lang.trim().to_lowercase(), body.trim().to_string()));
    }
    let picked = blocks
        .iter()
        .find(|(l, b)| l == "commit" && !b.is_empty())
        .or_else(|| blocks.iter().find(|(_, b)| !b.is_empty()))
        .map(|(_, b)| b.clone())
        .unwrap_or_else(|| {
            text.lines()
                .filter(|l| !l.trim_start().starts_with("@@@"))
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_string()
        });
    (!picked.is_empty()).then_some(picked)
}

#[cfg(test)]
mod tests {
    use super::commit_draft;

    #[test]
    pub(super) fn commit_draft_reads_the_forms_models_write() {
        let want = Some("Add x\n\nWhy.".to_string());
        assert_eq!(
            commit_draft("ok\n```commit\nAdd x\n\nWhy.\n```\nmore"),
            want
        );
        assert_eq!(
            commit_draft("Reading.\n```\ncommit\nAdd x\n\nWhy.\n```\n@@@ NOTE a:1 x"),
            want
        );
        assert_eq!(commit_draft("```text\nAdd x\n\nWhy.\n```"), want);
        assert_eq!(commit_draft("```commit\r\nAdd x\r\n\r\nWhy.\r\n```"), want);
        assert_eq!(
            commit_draft("Add x\n@@@ NOTE a.rs:1 hm"),
            Some("Add x".into())
        );
        assert_eq!(commit_draft("@@@ NOTE a.rs:1 hm\n"), None);
    }
}
