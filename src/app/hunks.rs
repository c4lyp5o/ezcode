//! Hunk and line actions: stage, unstage and discard, and the hunk keys act on.

use super::*;

impl App {
    /// Hunk under the top of the diff view (same rule as `open_at_cursor`).
    /// The hunk keys act on: the one in line mode, else the one at the top.
    pub fn active_hunk(&self) -> Option<usize> {
        if self.line_mode {
            Some(self.line_hunk)
        } else {
            self.cur_hunk()
        }
    }

    pub fn is_hunk_folded(&self, path: &str, header: &str) -> bool {
        self.folded
            .contains(&(path.to_string(), header.trim_end().to_string()))
    }

    pub(super) fn toggle_fold_hunk(&mut self) {
        let Some(hi) = self.active_hunk() else {
            self.msg = "no hunk here".into();
            return;
        };
        let Some(f) = self.cur_diff() else { return };
        let key = (f.path.clone(), f.hunks[hi].header.trim_end().to_string());
        let total = f.hunks.len();
        let now_folded = if self.folded.remove(&key) {
            false
        } else {
            self.folded.insert(key);
            true
        };
        if now_folded && self.line_mode && self.line_hunk == hi {
            self.line_mode = false;
            self.line_picked.clear();
        }
        self.build_rows();
        if let Some(pos) = self
            .rows
            .iter()
            .position(|r| matches!(r, Row::Hunk(x) if *x == hi))
        {
            self.scroll = pos;
        }
        self.clamp();
        self.msg = if now_folded {
            format!("folded hunk {}/{total} — z unfolds", hi + 1)
        } else {
            format!("unfolded hunk {}/{total}", hi + 1)
        };
    }

    pub(super) fn toggle_fold_all(&mut self) {
        let keep = self.active_hunk();
        let Some(f) = self.cur_diff() else { return };
        if f.hunks.is_empty() {
            self.msg = "no hunks in this file".into();
            return;
        }
        let path = f.path.clone();
        let headers: Vec<String> = f
            .hunks
            .iter()
            .map(|h| h.header.trim_end().to_string())
            .collect();
        let any_open = headers
            .iter()
            .any(|hdr| !self.folded.contains(&(path.clone(), hdr.clone())));
        let n = headers.len();
        if any_open {
            for hdr in headers {
                self.folded.insert((path.clone(), hdr));
            }
            self.line_mode = false;
            self.line_picked.clear();
            self.msg = format!("folded all {n} hunk(s) — Z unfolds all");
        } else {
            for hdr in headers {
                self.folded.remove(&(path.clone(), hdr));
            }
            self.msg = format!("unfolded all {n} hunk(s)");
        }
        self.build_rows();
        if let Some(hi) = keep
            && let Some(pos) = self
                .rows
                .iter()
                .position(|r| matches!(r, Row::Hunk(x) if *x == hi))
        {
            self.scroll = pos;
        }
        self.clamp();
    }

    pub(super) fn start_line_mode(&mut self) {
        if self.ignore_ws {
            self.msg = "whitespace is hidden — press w first before staging or discarding".into();
            return;
        }
        let Some(h) = self.cur_hunk() else {
            self.msg = "no hunk here".into();
            return;
        };
        if let Some(f) = self.cur_diff() {
            let key = (f.path.clone(), f.hunks[h].header.trim_end().to_string());
            if self.folded.remove(&key) {
                self.build_rows();
            }
        }
        if self.split {
            self.split = false;
            self.build_rows();
        }
        let Some(f) = self.cur_diff() else { return };
        let first = self.rows.iter().position(
            |r| matches!(r, Row::Line(x, l) if *x == h && f.hunks[h].lines[*l].kind != Kind::Ctx),
        );
        let Some(first) = first else {
            self.msg = "this hunk has no changed lines".into();
            return;
        };
        self.line_mode = true;
        self.line_hunk = h;
        self.line_cursor = first;
        self.line_picked.clear();
        if let Some(head) = self
            .rows
            .iter()
            .position(|r| matches!(r, Row::Hunk(x) if *x == h))
        {
            self.scroll = head;
        }
        self.keep_line_cursor_visible();
    }

    pub(super) fn keep_line_cursor_visible(&mut self) {
        let h = self.view_h.max(1);
        if self.line_cursor < self.scroll {
            self.scroll = self.line_cursor;
        } else if self.line_cursor >= self.scroll + h {
            self.scroll = self.line_cursor + 1 - h;
        }
    }

    pub(super) fn line_key(&mut self, k: KeyEvent) {
        let in_hunk = |r: &Row, h: usize| matches!(r, Row::Line(x, _) if *x == h);
        let h = self.line_hunk;
        match k.code {
            KeyCode::Esc | KeyCode::Char('V') => {
                self.line_mode = false;
                self.line_picked.clear();
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if self
                    .rows
                    .get(self.line_cursor + 1)
                    .is_some_and(|r| in_hunk(r, h))
                {
                    self.line_cursor += 1;
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if self.line_cursor > 0 && in_hunk(&self.rows[self.line_cursor - 1], h) {
                    self.line_cursor -= 1;
                }
            }
            KeyCode::Char(' ') => {
                if let Some(Row::Line(_, l)) = self.rows.get(self.line_cursor) {
                    let l = *l;
                    let change = self
                        .cur_diff()
                        .is_some_and(|f| f.hunks[h].lines[l].kind != Kind::Ctx);
                    if change && !self.line_picked.remove(&l) {
                        self.line_picked.insert(l);
                    }
                }
                if self
                    .rows
                    .get(self.line_cursor + 1)
                    .is_some_and(|r| in_hunk(r, h))
                {
                    self.line_cursor += 1;
                }
            }
            KeyCode::Char('y') => self.hunk_action(HunkAct::Stage),
            KeyCode::Char('u') => self.hunk_action(HunkAct::Unstage),
            KeyCode::Char('x') => self.hunk_action(HunkAct::Discard),
            _ => {}
        }
        self.keep_line_cursor_visible();
    }

    pub fn cur_hunk(&self) -> Option<usize> {
        let start = self.scroll.min(self.rows.len().saturating_sub(1));
        self.rows.get(start..)?.iter().find_map(|r| match r {
            Row::Hunk(h) | Row::Line(h, _) => Some(*h),
            Row::Pair(Some((h, _)), _) | Row::Pair(_, Some((h, _))) => Some(*h),
            _ => None,
        })
    }

    pub(super) fn hunk_action(&mut self, act: HunkAct) {
        let base = self.base();
        let ok = match act {
            HunkAct::Stage | HunkAct::Discard => matches!(base, Base::Worktree | Base::Unstaged),
            HunkAct::Unstage => base == Base::Staged,
        };
        if !ok {
            self.msg = match act {
                HunkAct::Unstage => "u unstages in the staged base (press b)",
                _ => "y / x work in the all-changes or unstaged base (press b)",
            }
            .into();
            return;
        }
        let Some(f) = self.cur_diff() else { return };
        if f.binary {
            self.msg = "binary files are not supported".into();
            return;
        }
        let path = f.path.clone();
        if f.status == git::Status::Untracked {
            if self.line_mode {
                self.msg = "a new file is staged whole — Esc, then y".into();
                return;
            }
            self.untracked_action(act, path);
            return;
        }
        if self.ignore_ws {
            self.msg = "whitespace is hidden — press w first before staging or discarding".into();
            return;
        }
        let Some(hi) = self.active_hunk() else {
            self.msg = "no hunk here".into();
            return;
        };
        let header = f.hunks[hi].header.trim_end().to_string();
        let total = f.hunks.len();
        let lines = self.line_picked.len();
        if self.line_mode && lines == 0 {
            self.msg = "pick lines with Space first".into();
            return;
        }
        let what = if self.line_mode {
            format!(
                "{lines} picked line(s) of hunk {}/{total} of {path}",
                hi + 1
            )
        } else {
            format!("hunk {}/{total} of {path}", hi + 1)
        };
        if act == HunkAct::Discard && !self.confirmed(&path, &header, &what) {
            return;
        }
        let raw = git::raw_diff(&self.root, &base);
        let Some((patch, head)) = git::hunk_patch(&raw, &path, hi) else {
            self.msg = "diff changed — try again".into();
            return;
        };
        if head != header {
            self.msg = "diff changed — try again".into();
            return;
        }
        let patch = if self.line_mode {
            match git::partial_hunk(&patch, &self.line_picked, act != HunkAct::Stage) {
                Some(p) => p,
                None => {
                    self.msg = "pick + or - lines with Space first".into();
                    return;
                }
            }
        } else {
            patch
        };
        if patch.contains('\u{FFFD}') {
            self.msg = "hunk is not valid UTF-8 — use git directly".into();
            return;
        }
        let res = match act {
            HunkAct::Stage => git::apply(&self.root, &patch, &["--cached"]).map(|()| "staged"),
            HunkAct::Unstage => {
                git::apply(&self.root, &patch, &["--cached", "-R"]).map(|()| "unstaged")
            }
            HunkAct::Discard if base == Base::Worktree => {
                if git::check_apply(&self.root, &patch, &["--index", "-R"]) {
                    git::apply(&self.root, &patch, &["--index", "-R"]).map(|()| "discarded")
                } else if git::check_apply(&self.root, &patch, &["--cached"]) {
                    git::apply(&self.root, &patch, &["-R"]).map(|()| "discarded")
                } else {
                    Err(
                        "hunk has both staged and unstaged changes — switch base with b first"
                            .into(),
                    )
                }
            }
            HunkAct::Discard => git::apply(&self.root, &patch, &["-R"]).map(|()| "discarded"),
        };
        match res {
            Ok(done) => {
                self.msg = format!("{done} {what}");
                self.line_mode = false;
                self.line_picked.clear();
            }
            Err(e) if act == HunkAct::Stage && base == Base::Worktree => {
                self.msg = format!("{e} — already staged? try the unstaged base (b)")
            }
            Err(e) => self.msg = e,
        }
        self.reload_keep_scroll();
    }

    pub(super) fn untracked_action(&mut self, act: HunkAct, path: String) {
        let res = match act {
            HunkAct::Stage => git::git(&self.root, &["add", "--", &path])
                .map(|_| format!("staged new file {path}"))
                .ok_or_else(|| format!("could not stage {path}")),
            HunkAct::Discard => {
                if !self.confirmed(&path, "", "untracked file (deletes it)") {
                    return;
                }
                std::fs::remove_file(self.root.join(&path))
                    .map(|_| format!("deleted {path}"))
                    .map_err(|e| format!("could not delete {path}: {e}"))
            }
            HunkAct::Unstage => return,
        };
        self.msg = res.unwrap_or_else(|e| e);
        self.reload_keep_scroll();
    }

    /// Stage the whole file in `Worktree` / `Unstaged`, or unstage the whole file in `Staged`.
    pub(super) fn file_stage_or_unstage(&mut self) {
        let base = self.base();
        let stage = match base {
            Base::Worktree | Base::Unstaged => true,
            Base::Staged => false,
            _ => {
                self.msg =
                    "Y stages in all-changes/unstaged, or unstages in staged (press b)".into();
                return;
            }
        };
        let Some(f) = self.cur_diff() else { return };
        if self.ignore_ws && f.status != git::Status::Untracked {
            self.msg = "whitespace is hidden — press w first before staging or discarding".into();
            return;
        }
        let path = f.path.clone();
        let old_path = f.old_path.clone();
        let res = if stage {
            git::stage_file(&self.root, &path, old_path.as_deref())
                .map(|()| format!("staged file {path}"))
        } else {
            git::unstage_file(&self.root, &path, old_path.as_deref())
                .map(|()| format!("unstaged file {path}"))
        };
        match res {
            Ok(done) => {
                self.msg = done;
                self.line_mode = false;
                self.line_picked.clear();
                self.reload(true);
            }
            Err(e) => self.msg = e,
        }
    }

    /// Discard all changes in the selected file (press `X` twice, no undo).
    pub(super) fn file_discard(&mut self) {
        let base = self.base();
        if !matches!(base, Base::Worktree | Base::Unstaged) {
            self.msg = "X works in the all-changes or unstaged base (press b)".into();
            return;
        }
        let Some(f) = self.cur_diff() else { return };
        if self.ignore_ws && f.status != git::Status::Untracked {
            self.msg = "whitespace is hidden — press w first before staging or discarding".into();
            return;
        }
        let path = f.path.clone();
        let old_path = f.old_path.clone();
        let status = f.status;
        let what = if status == git::Status::Untracked {
            format!("untracked file {path} (deletes it)")
        } else if base == Base::Unstaged {
            format!("unstaged changes in {path}")
        } else {
            format!("all changes in {path}")
        };
        if !self.confirmed_key(&path, "\0file", &what, 'X') {
            return;
        }
        let res = if status == git::Status::Untracked {
            std::fs::remove_file(self.root.join(&path))
                .map(|()| format!("deleted {path}"))
                .map_err(|e| format!("could not delete {path}: {e}"))
        } else if base == Base::Unstaged {
            git::discard_unstaged_file(&self.root, &path, old_path.as_deref())
                .map(|()| format!("discarded unstaged changes in {path}"))
        } else {
            git::discard_worktree_file(&self.root, &path, old_path.as_deref(), status)
                .map(|()| format!("discarded all changes in {path}"))
        };
        match res {
            Ok(done) => {
                self.msg = done;
                self.line_mode = false;
                self.line_picked.clear();
                self.reload(true);
            }
            Err(e) => self.msg = e,
        }
    }

    /// First call arms the confirm and returns false; a second call on the same target returns true.
    pub(super) fn confirmed(&mut self, path: &str, header: &str, what: &str) -> bool {
        self.confirmed_key(path, header, what, 'x')
    }

    fn confirmed_key(&mut self, path: &str, header: &str, what: &str, key: char) -> bool {
        let target = (path.to_string(), header.to_string());
        if self.confirm.as_ref() == Some(&target) {
            self.confirm = None;
            return true;
        }
        self.confirm = Some(target);
        self.msg = format!("press {key} again to discard {what} — cannot be undone");
        false
    }

    pub(super) fn reload_keep_scroll(&mut self) {
        let scroll = self.scroll;
        self.reload(true);
        self.scroll = scroll;
        self.clamp();
    }
}
