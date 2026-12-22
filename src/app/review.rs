//! Review notes, the AI fix flow, applied AI edits and their undo.

use super::commit::commit_draft;
use super::*;

impl App {
    /// Keep notes on their code: move each to the nearest line with the same text, or
    /// mark it stale when that text is gone. Notes on removed lines stay as they are.
    pub(super) fn reanchor_notes(&mut self) {
        let mut files: HashMap<String, Option<Vec<String>>> = HashMap::new();
        let mut changed = false;
        for n in self
            .notes
            .iter_mut()
            .filter(|n| !n.old && !n.code.trim().is_empty())
        {
            let lines = files.entry(n.path.clone()).or_insert_with(|| {
                std::fs::read_to_string(self.root.join(&n.path))
                    .ok()
                    .map(|t| {
                        t.lines()
                            .map(|l| git::clean(l).trim_end().to_string())
                            .collect()
                    })
            });
            let want = git::clean(&n.code).trim_end().to_string();
            let at = (n.line as usize).saturating_sub(1);
            let found = lines.as_ref().and_then(|ls| {
                ls.iter()
                    .enumerate()
                    .filter(|(_, l)| **l == want)
                    .min_by_key(|(i, _)| i.abs_diff(at))
                    .map(|(i, _)| i as u32 + 1)
            });
            match found {
                Some(line) if line != n.line || n.stale => {
                    n.line = line;
                    n.stale = false;
                    changed = true;
                }
                None if !n.stale => {
                    n.stale = true;
                    changed = true;
                }
                _ => {}
            }
        }
        if changed && let Err(e) = notes::save(&self.root, &self.notes) {
            self.msg = format!("could not save notes: {e}");
        }
    }

    /// Diff line under the top of the view: (line, old side only, code).
    pub(super) fn line_at_top(&self) -> Option<(u32, bool, String)> {
        let f = self.cur_diff()?;
        let start = self.scroll.min(self.rows.len().saturating_sub(1));
        let pick = |(h, l): Pos, old_side: bool| {
            let d = &f.hunks[h].lines[l];
            match (old_side, d.new, d.old) {
                (false, Some(n), _) => Some((n, false, d.text.clone())),
                (_, _, Some(o)) => Some((o, d.new.is_none(), d.text.clone())),
                _ => None,
            }
        };
        self.rows.get(start..)?.iter().find_map(|r| match r {
            Row::Line(h, l) => pick((*h, *l), false),
            Row::Pair(_, Some(b)) => pick(*b, false),
            Row::Pair(Some(a), None) => pick(*a, true),
            _ => None,
        })
    }

    /// True when a note sits on this diff line of `path`.
    pub fn noted(&self, path: &str, d: &git::DLine) -> bool {
        self.notes.iter().filter(|n| !n.stale).any(|n| match d.new {
            Some(x) => n.same_spot(path, x, false),
            None => d.old.is_some_and(|o| n.same_spot(path, o, true)),
        })
    }

    pub(super) fn start_note(&mut self) {
        let Some(path) = self.cur_diff().map(|f| f.path.clone()) else {
            return;
        };
        let Some((line, old, code)) = self.line_at_top() else {
            self.msg = "no diff line here".into();
            return;
        };
        self.note_input = self
            .notes
            .iter()
            .find(|n| n.same_spot(&path, line, old))
            .map(|n| n.text.clone())
            .unwrap_or_default();
        self.noting = Some(Note {
            path,
            line,
            old,
            code,
            text: String::new(),
            ai: false,
            stale: false,
        });
    }

    pub(super) fn note_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Esc => self.noting = None,
            KeyCode::Char('u') if ctrl => self.note_input.clear(),
            KeyCode::Char('w') if ctrl => {
                let t = self.note_input.trim_end().len();
                let cut = self.note_input[..t].rfind(' ').map_or(0, |i| i + 1);
                self.note_input.truncate(cut);
            }
            KeyCode::Backspace => {
                self.note_input.pop();
            }
            KeyCode::Enter => {
                let Some(mut n) = self.noting.take() else {
                    return;
                };
                self.notes.retain(|x| !x.same_spot(&n.path, n.line, n.old));
                let text = self.note_input.trim().to_string();
                self.msg = if text.is_empty() {
                    format!("removed note on {}:{}", n.path, n.line)
                } else {
                    n.text = text;
                    let m = format!("noted {}:{} — M copies all notes", n.path, n.line);
                    self.notes.push(n);
                    m
                };
                if let Err(e) = notes::save(&self.root, &self.notes) {
                    self.msg = format!("could not save notes: {e}");
                }
            }
            KeyCode::Char(c) if !ctrl => self.note_input.push(c),
            _ => {}
        }
    }

    pub(super) fn export_notes(&mut self) {
        if self.notes.is_empty() {
            self.msg = "no notes yet — m adds one on the line at the top".into();
            return;
        }
        let n = self.notes.len();
        let armed = self
            .confirm
            .as_ref()
            .is_some_and(|(p, h)| p == "M\0" && h == "\0notes");
        if armed {
            self.confirm = None;
            self.notes.clear();
            self.msg = match notes::save(&self.root, &self.notes) {
                Ok(()) => format!("cleared all {n} notes"),
                Err(e) => format!("could not save notes: {e}"),
            };
            return;
        }
        let text = notes::export(&self.notes, &self.base().label(), &self.branch);
        let file = git::git_dir_file(&self.root, "ezcode-review.md");
        let saved = file
            .as_ref()
            .map(|f| std::fs::write(f, &text).is_ok())
            .unwrap_or(false);
        notes::copy(&text);
        self.confirm_twice('M', ("", "\0notes"), &format!("clear all {n} notes"));
        let copied = match (saved, file) {
            (true, Some(f)) => format!("copied {n} notes to clipboard and {}", f.display()),
            _ => format!("copied {n} notes to clipboard"),
        };
        self.msg = format!("{copied} — {}", self.msg);
    }

    pub(super) fn notes_key(&mut self, k: KeyEvent) {
        let n = self.notes.len();
        match k.code {
            KeyCode::Esc | KeyCode::Char('L') | KeyCode::Char('q') => self.notes_list.open = false,
            KeyCode::Char('j') | KeyCode::Down if n > 0 => {
                self.notes_list.sel = (self.notes_list.sel + 1).min(n - 1)
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.notes_list.sel = self.notes_list.sel.saturating_sub(1)
            }
            KeyCode::Char(' ') if n > 0 => {
                if !self.notes_list.picked.remove(&self.notes_list.sel) {
                    self.notes_list.picked.insert(self.notes_list.sel);
                }
                self.notes_list.sel = (self.notes_list.sel + 1).min(n - 1);
            }
            KeyCode::Char('d') if n > 0 => {
                let removed = self.notes_list.sel;
                let armed = self.confirm.as_ref().is_some_and(|(p, h)| {
                    p == &format!("d\0{removed}") && h == &"\0notes-list".to_string()
                });
                if !armed {
                    self.confirm_twice(
                        'd',
                        (removed.to_string().as_str(), "\0notes-list"),
                        "delete this note",
                    );
                    return;
                }
                self.confirm = None;
                self.notes.remove(removed);
                self.notes_list.picked = self
                    .notes_list
                    .picked
                    .iter()
                    .filter_map(|&i| match i.cmp(&removed) {
                        std::cmp::Ordering::Less => Some(i),
                        std::cmp::Ordering::Equal => None,
                        std::cmp::Ordering::Greater => Some(i - 1),
                    })
                    .collect();
                self.notes_list.sel = self.notes_list.sel.min(self.notes.len().saturating_sub(1));
                if let Err(e) = notes::save(&self.root, &self.notes) {
                    self.msg = format!("could not save notes: {e}");
                }
            }
            KeyCode::Enter if n > 0 => {
                let note = self.notes[self.notes_list.sel].clone();
                self.notes_list.open = false;
                self.jump_to_note(&note);
            }
            KeyCode::Char('a') if n > 0 => self.ask_fix(),
            _ => self.msg = "no action for that key — ? for help".into(),
        }
    }

    pub(super) fn jump_to_note(&mut self, note: &Note) {
        let Some(i) = self
            .visible_diff()
            .iter()
            .position(|&i| self.files[i].path == note.path)
        else {
            self.msg = format!("{} is not in this diff", note.path);
            return;
        };
        self.select(i);
        let Some(f) = self.cur_diff() else { return };
        let hit = |p: &Option<Pos>| {
            p.is_some_and(|(h, l)| {
                let d = &f.hunks[h].lines[l];
                if note.old {
                    d.new.is_none() && d.old == Some(note.line)
                } else {
                    d.new == Some(note.line)
                }
            })
        };
        if let Some(r) = self.rows.iter().position(|r| match r {
            Row::Line(h, l) => hit(&Some((*h, *l))),
            Row::Pair(a, b) => hit(a) || hit(b),
            _ => false,
        }) {
            self.scroll = r;
            self.clamp();
        }
    }

    /// Send the picked notes (or the selected one) to the AI and ask for edit blocks.
    pub(super) fn ask_fix(&mut self) {
        if self.chat.busy {
            self.msg = "AI is working — Ctrl-C cancels".into();
            return;
        }
        let mut idx: Vec<usize> = self.notes_list.picked.iter().copied().collect();
        if idx.is_empty() {
            idx.push(self.notes_list.sel);
        }
        idx.sort_unstable();
        let allow = self.chat.cfg.as_ref().is_some_and(|c| c.read_secrets);
        let sent: Vec<Note> = idx
            .iter()
            .filter_map(|&i| self.notes.get(i))
            .filter(|n| !tools::is_hidden_from_ai(&self.root, &n.path, None, allow))
            .cloned()
            .collect();
        if sent.is_empty() {
            self.msg =
                "cannot send secret or gitignored files to the AI (ai_read_secrets = true allows it)"
                    .into();
            return;
        }
        let shown = format!("fix {} review note(s)", sent.len());
        self.notes_list.open = false;
        self.notes_list.picked.clear();
        self.fixing = Some(sent.clone());
        self.chat_request(shown, propose::prompt(&sent), llm::DEFAULT_MAX_STEPS);
        if !self.chat.busy {
            self.fixing = None;
        } else {
            self.msg = "AI is reading the code — its edits will show here for y / n".into();
        }
    }

    /// When an AI run ends: queue any edit blocks for y / n, and turn `@@@ NOTE`
    /// lines into AI notes (only for normal chat, not note fixes).
    pub(super) fn finish_fix(&mut self, ok: bool) {
        let sent = self.fixing.take();
        let text = std::mem::take(&mut self.run_text);
        if std::mem::take(&mut self.commit_box.drafting) {
            match (ok, commit_draft(&text)) {
                (true, Some(draft)) if self.commit_box.open => {
                    self.commit_box.input = draft;
                    self.msg = "AI draft ready — edit it, then Ctrl+S commits".into();
                }
                (true, None) => self.msg = "AI gave no message — see the AI panel (a)".into(),
                _ => {}
            }
            return;
        }
        if !ok {
            return;
        }
        self.progress = memory::parse_progress(&text);
        if self.progress.is_some() {
            self.chat.items.push(Item::Info(
                "progress saved — the AI picks it up from your next message, such as \"continue\""
                    .into(),
            ));
        }
        let root = self.root.clone();
        self.proposal_scroll = 0;
        let parsed = propose::parse(&text);
        let found = parsed.len();
        self.proposals = parsed
            .into_iter()
            .filter(|p| {
                if p.is_new_file() {
                    tools::new_file_path(&root, &p.path).is_ok()
                } else {
                    tools::safe_path(&root, &p.path).is_ok_and(|f| f.is_file())
                }
            })
            .map(|p| {
                let note = sent
                    .as_ref()
                    .and_then(|s| p.note.and_then(|i| s.get(i).cloned()));
                (p, note)
            })
            .collect();
        let added = if sent.is_none() {
            self.add_ai_notes(&text)
        } else {
            0
        };
        let edits = self.proposals.len();
        let dropped = found - edits;
        if edits > 0 && dropped > 0 {
            self.msg = format!(
                "AI proposed {edits} edit(s) — y applies, n skips ({dropped} skipped: file missing, already exists or outside the repo)"
            );
        } else if edits > 0 {
            self.msg = format!("AI proposed {edits} edit(s) — y applies, n skips");
        } else if dropped > 0 {
            self.msg = format!(
                "AI proposed {dropped} edit(s) ezcode can't apply: file missing, already exists or outside the repo"
            );
        } else if added > 0 {
            self.msg = format!("AI added {added} note(s) — L to pick what it should fix");
        } else if sent.is_some() {
            self.msg = "AI proposed no edits — see the AI panel (a)".into();
        }
    }

    pub(super) fn add_ai_notes(&mut self, text: &str) -> usize {
        let allow = self.chat.cfg.as_ref().is_some_and(|c| c.read_secrets);
        let mut added = 0;
        for (path, line, msg) in notes::parse_ai(text) {
            if tools::is_hidden_from_ai(&self.root, &path, None, allow) {
                continue;
            }
            let Ok(full) = tools::safe_path(&self.root, &path) else {
                continue;
            };
            // one note per line: a second finding on the same line joins the first
            if let Some(n) = self
                .notes
                .iter_mut()
                .find(|n| n.same_spot(&path, line, false))
            {
                if !n.text.contains(&msg) {
                    n.text = format!("{} · {msg}", n.text);
                    added += 1;
                }
                continue;
            }
            let code = std::fs::read_to_string(&full)
                .ok()
                .and_then(|t| t.lines().nth(line as usize - 1).map(str::to_string))
                .unwrap_or_default();
            self.notes.push(Note {
                path,
                line,
                old: false,
                code,
                text: msg,
                ai: true,
                stale: false,
            });
            added += 1;
        }
        if added > 0
            && let Err(e) = notes::save(&self.root, &self.notes)
        {
            self.msg = format!("could not save notes: {e}");
        }
        added
    }

    pub(super) fn proposal_key(&mut self, k: KeyEvent) {
        match k.code {
            KeyCode::Char('j') | KeyCode::Down => {
                self.proposal_scroll = self.proposal_scroll.saturating_add(1);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.proposal_scroll = self.proposal_scroll.saturating_sub(1);
            }
            KeyCode::PageDown | KeyCode::Char(' ') => {
                self.proposal_scroll = self.proposal_scroll.saturating_add(10);
            }
            KeyCode::PageUp => {
                self.proposal_scroll = self.proposal_scroll.saturating_sub(10);
            }
            KeyCode::Char('y') => {
                self.proposal_scroll = 0;
                let (p, note) = self.proposals.remove(0);
                self.msg = match self.apply_proposal(&p) {
                    Ok((before, after, formatted)) => {
                        if self.ai_undo.len() >= 10 {
                            self.ai_undo.remove(0);
                        }
                        self.ai_undo
                            .push((p.path.clone(), before, after, note.clone()));
                        if let Some(n) = note {
                            self.notes.retain(|x| {
                                !(x.same_spot(&n.path, n.line, n.old) && x.text == n.text)
                            });
                            if let Err(e) = notes::save(&self.root, &self.notes) {
                                self.msg = format!("could not save notes: {e}");
                            }
                        }
                        self.reload_keep_scroll();
                        let what = if p.is_new_file() {
                            "created"
                        } else {
                            "applied edit to"
                        };
                        let fmt = if formatted { ", formatted" } else { "" };
                        self.edit_results.push(format!("{what} {}{fmt}", p.path));
                        format!("{what} {}{fmt} — U undoes it", p.path)
                    }
                    Err(e) => {
                        self.edit_results
                            .push(format!("could not apply the edit to {}: {e}", p.path));
                        e
                    }
                };
            }
            KeyCode::Char('n') => {
                self.proposal_scroll = 0;
                let (p, _) = self.proposals.remove(0);
                self.edit_results
                    .push(format!("the user skipped the edit to {}", p.path));
            }
            KeyCode::Esc => {
                if self.proposals.is_empty() {
                    return;
                }
                self.proposal_scroll = 0;
                for (p, _) in self.proposals.drain(..) {
                    self.edit_results.push(format!(
                        "the user stopped before reviewing the edit to {}",
                        p.path
                    ));
                }
                self.msg = "cleared all AI proposals — Esc again to close".into();
            }
            _ => self.msg = "no action for that key — ? for help".into(),
        }
    }

    /// Undo the last applied AI edit, if the file has not changed since.
    pub(super) fn undo_ai_edit(&mut self) {
        if let Some((path, _, _, _)) = self.ai_undo.last()
            && self.is_dirty()
            && self.open.as_ref().is_some_and(|o| o.path == *path)
        {
            self.msg = format!("{path} has unsaved edits — save first");
            return;
        }
        let Some((path, before, after, note)) = self.ai_undo.pop() else {
            self.msg = "no AI edit to undo".into();
            return;
        };
        let full = self.root.join(&path);
        let now = std::fs::read_to_string(&full).unwrap_or_default();
        if now != after {
            self.msg = format!("{path} changed after the AI edit — not undone, so nothing is lost");
            return;
        }
        let done = match before {
            Some(before) => std::fs::write(&full, before),
            None => std::fs::remove_file(&full),
        };
        if let Err(e) = done {
            self.msg = format!("could not write {path}: {e}");
            return;
        }
        if let Some(n) = note {
            self.notes.push(n);
            if let Err(e) = notes::save(&self.root, &self.notes) {
                self.msg = format!("could not save notes: {e}");
                return;
            }
        }
        self.reload_keep_scroll();
        self.edit_results
            .push(format!("the user undid the applied edit to {path}"));
        self.msg = format!("undid the AI edit to {path}");
    }

    /// Write one AI edit; returns the file's text before (None for a new file), the text
    /// written, and whether the repository's formatter ran on it.
    pub(super) fn apply_proposal(
        &self,
        p: &Proposal,
    ) -> Result<(Option<String>, String, bool), String> {
        if p.is_new_file() {
            let full = tools::new_file_path(&self.root, &p.path)?;
            let mut text = p.new.clone();
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            if let Some(dir) = full.parent() {
                std::fs::create_dir_all(dir)
                    .map_err(|e| format!("could not create the folder for {}: {e}", p.path))?;
            }
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&full)
                .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()))
                .map_err(|e| format!("could not create {}: {e}", p.path))?;
            let (text, formatted) = self.format_applied(&p.path, &full, text);
            return Ok((None, text, formatted));
        }
        if self.is_dirty() && self.open.as_ref().is_some_and(|o| o.path == p.path) {
            return Err(format!("{} has unsaved edits — save first", p.path));
        }
        let full = tools::safe_path(&self.root, &p.path)?;
        let bytes = std::fs::read(&full).map_err(|e| e.to_string())?;
        let content = String::from_utf8(bytes).map_err(|_| format!("{} is not UTF-8", p.path))?;
        let updated = propose::apply_to(&content, p)?;
        std::fs::write(&full, &updated).map_err(|e| format!("could not write {}: {e}", p.path))?;
        let (updated, formatted) = self.format_applied(&p.path, &full, updated);
        Ok((Some(content), updated, formatted))
    }

    /// Run the repository's formatter on a file an AI edit just wrote, when formatting on
    /// save is on and the formatter needs no new trust; a formatter that fails leaves the
    /// edit as written. Returns the file's text and whether it was formatted.
    fn format_applied(&self, rel: &str, full: &std::path::Path, text: String) -> (String, bool) {
        if !self.cfg.format_on_save || !matches!(self.gate(rel), Gate::Run) {
            return (text, false);
        }
        match crate::fmt::format_buffer(&self.root, rel, &text, &self.cfg) {
            Ok((out, _)) if out != text && std::fs::write(full, &out).is_ok() => (out, true),
            _ => (text, false),
        }
    }
}
