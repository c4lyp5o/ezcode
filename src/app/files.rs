//! Files view: opening, highlighting, editing, formatting and saving a file.

use super::*;

impl App {
    pub(super) fn highlight_buf(
        &self,
        path: &str,
        buf: &EditorBuf,
        binary: bool,
    ) -> (Vec<Vec<Seg>>, Vec<crate::hl::LineState>) {
        let p = self.palette();
        if binary {
            return (vec![vec![(p.mute, "<binary file>".into())]], vec![]);
        }
        if buf.lines.len() > 20_000 {
            let plain = buf
                .lines
                .iter()
                .map(|l| vec![(p.dim, git::clean(l))])
                .collect();
            (plain, vec![])
        } else {
            self.hl.lines_stateful(path, &buf.lines, self.theme)
        }
    }

    pub(super) fn rehighlight_open(&mut self) {
        let Some(o) = &self.open else { return };
        let (hl, states) = self.highlight_buf(&o.path, &o.buf, o.binary);
        if let Some(o) = &mut self.open {
            o.lines = hl;
            o.hl_states = states;
        }
    }

    pub(super) fn rehighlight_open_from(&mut self, from_row: usize) {
        let theme = self.theme;
        let Some(o) = &mut self.open else { return };
        if o.binary {
            return;
        }
        self.hl.update_from(
            &o.path,
            &o.buf.lines,
            theme,
            from_row,
            &mut o.lines,
            &mut o.hl_states,
        );
    }

    /// Block switching away from an unsaved file in `self.open`. Returns `true` when blocked.
    pub(super) fn guard_dirty_switch(&mut self, target_path: Option<&str>) -> bool {
        let Some(o) = &self.open else { return false };
        if !o.buf.dirty || target_path == Some(o.path.as_str()) {
            return false;
        }
        self.msg = format!(
            "unsaved changes in {} — Ctrl-S to save, or x twice in Files to discard",
            o.path
        );
        true
    }

    pub(super) fn load_open(&mut self, keep_scroll: bool) {
        let Some(path) = self.cur_path() else {
            if !self.is_dirty() {
                self.open = None;
                self.picked_lines = None;
            }
            return;
        };
        let formatter = fmt::resolve(&self.root, &path, &self.cfg)
            .name()
            .to_string();
        let (changed, chunks) = self.diff_chunks_for(&path);
        // Never clobber an in-memory dirty buffer for the same path
        if self
            .open
            .as_ref()
            .is_some_and(|o| o.buf.dirty && o.path == path)
        {
            if let Some(o) = &mut self.open {
                o.formatter = formatter;
                o.changed = changed;
                o.chunks = chunks;
            }
            if !keep_scroll {
                self.scroll = 0;
                self.hscroll = 0;
            }
            self.clamp();
            return;
        }
        let full = self.root.join(&path);
        let mtime = std::fs::metadata(&full).and_then(|m| m.modified()).ok();
        let bytes = std::fs::read(&full).unwrap_or_default();
        let binary = bytes.contains(&0);
        let buf = if binary {
            EditorBuf::from_bytes(b"")
        } else {
            EditorBuf::from_bytes(&bytes)
        };
        let (lines, hl_states) = self.highlight_buf(&path, &buf, binary);
        self.open = Some(OpenFile {
            path,
            buf,
            binary,
            formatter,
            lines,
            hl_states,
            changed,
            chunks,
            mtime,
        });
        // keep mouse-picked lines only while the same file still holds them
        let o = self.open.as_ref();
        if !self.picked_lines.as_ref().is_some_and(|(p, start, lines)| {
            o.is_some_and(|o| {
                *p == o.path && o.buf.lines.get(*start..start + lines.len()) == Some(&lines[..])
            })
        }) {
            self.picked_lines = None;
        }
        if !keep_scroll {
            self.scroll = 0;
            self.hscroll = 0;
        }
        self.clamp();
    }

    pub(super) fn open_at_cursor(&mut self, start_edit: bool) {
        self.open_at_row(self.scroll, start_edit);
    }

    /// Open the file of the current diff in Files, at the line shown on diff row `at`.
    pub(super) fn open_at_row(&mut self, at: usize, start_edit: bool) {
        let Some(f) = self.cur_diff() else { return };
        let path = f.path.clone();
        let at = at.min(self.rows.len().saturating_sub(1));
        let line_new = |r: &Row| match r {
            Row::Line(h, l) => f.hunks[*h].lines[*l].new,
            Row::Pair(_, Some((h, l))) | Row::Pair(Some((h, l)), _) => f.hunks[*h].lines[*l].new,
            _ => None,
        };
        let line_old = |r: &Row| match r {
            Row::Line(h, l) => f.hunks[*h].lines[*l].old,
            Row::Pair(Some((h, l)), _) | Row::Pair(_, Some((h, l))) => f.hunks[*h].lines[*l].old,
            _ => None,
        };
        let line = self.rows[at..]
            .iter()
            .find_map(line_new)
            .or_else(|| self.rows[..at].iter().rev().find_map(line_new))
            .or_else(|| self.rows[at..].iter().find_map(line_old))
            .unwrap_or(1);
        if !self.root.join(&path).is_file() {
            self.msg = "file no longer exists (deleted)".into();
            return;
        }
        if self.guard_dirty_switch(Some(&path)) {
            return;
        }
        if !self.all.contains(&path) {
            self.all = git::all_files(&self.root);
        }
        self.filter.clear();
        self.view = View::Files;
        let Some(i) = self.visible_all().iter().position(|&i| self.all[i] == path) else {
            self.view = View::Diff;
            return;
        };
        self.select(i);
        let row = (line as usize).saturating_sub(1);
        if let Some(o) = &mut self.open {
            o.buf.row = row;
            o.buf.col = 0;
            o.buf.clamp_cursor();
        }
        self.scroll = row.saturating_sub(3);
        self.focus = Focus::Content;
        self.clamp();
        if start_edit {
            self.enter_edit();
        }
    }

    pub fn enter_edit(&mut self) {
        if self.view == View::Diff {
            self.open_at_cursor(true);
            return;
        }
        let Some(o) = &mut self.open else { return };
        if o.binary {
            self.msg = "cannot edit binary file".into();
            return;
        }
        if o.buf.row < self.scroll || o.buf.row >= self.scroll + self.view_h.max(1) {
            o.buf.row = self.scroll;
            o.buf.clamp_cursor();
        }
        self.editing = true;
        self.focus = Focus::Content;
        self.ensure_cursor_visible();
    }

    pub(super) fn ensure_cursor_visible(&mut self) {
        let Some(o) = &self.open else { return };
        let h = self.view_h.max(1);
        if o.buf.row < self.scroll {
            self.scroll = o.buf.row;
        } else if o.buf.row >= self.scroll + h {
            self.scroll = o.buf.row + 1 - h;
        }
        let code_w = self.view_w.saturating_sub(8).max(1);
        let vcol = o.buf.visual_col();
        if vcol < self.hscroll {
            self.hscroll = vcol;
        } else if vcol >= self.hscroll + code_w {
            self.hscroll = vcol + 1 - code_w;
        }
    }

    pub fn format_open(&mut self) -> bool {
        let (path, content) = match &self.open {
            Some(o) if !o.binary => (o.path.clone(), o.buf.to_text()),
            Some(_) => {
                self.msg = "cannot format binary file".into();
                return false;
            }
            None => return false,
        };
        match self.gate(&path) {
            Gate::Run => {}
            Gate::Skip => {
                self.msg = "skipped the repository's formatter: not trusted this session".into();
                return false;
            }
            Gate::Ask(what) => {
                self.trust.ask = Some((what, false));
                return false;
            }
        }
        match fmt::format_buffer(&self.root, &path, &content, &self.cfg) {
            Ok((formatted, tool)) => {
                if let Some(o) = &mut self.open {
                    o.buf.replace_all(&formatted);
                }
                self.rehighlight_open();
                self.ensure_cursor_visible();
                self.msg = format!("formatted with {tool}");
                true
            }
            Err(e) => {
                self.msg = e;
                false
            }
        }
    }

    pub fn save_open(&mut self) {
        if self.cfg.format_on_save
            && let Some(path) = self
                .open
                .as_ref()
                .filter(|o| !o.binary)
                .map(|o| o.path.clone())
        {
            match self.gate(&path) {
                Gate::Ask(what) => {
                    self.trust.ask = Some((what, true));
                    return;
                }
                Gate::Skip => {}
                Gate::Run => {
                    let _ = self.format_open();
                }
            }
        }
        let Some(o) = &mut self.open else { return };
        if o.binary {
            return;
        }
        let full = self.root.join(&o.path);
        match o.buf.save(&full) {
            Ok(()) => {
                o.mtime = std::fs::metadata(&full).and_then(|m| m.modified()).ok();
                let saved_path = o.path.clone();
                let prev_row = o.buf.row;
                let prev_col = o.buf.col;
                self.reload(true);
                if let Some(o) = &mut self.open {
                    o.buf.row = prev_row;
                    o.buf.col = prev_col;
                    o.buf.clamp_cursor();
                }
                self.msg = format!("saved {saved_path}");
            }
            Err(e) => {
                self.msg = format!("save failed: {e}");
            }
        }
    }

    pub(super) fn edit_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let page = self.view_h.max(2);
        let tab_w = self.cfg.tab_width;
        match k.code {
            KeyCode::Esc => {
                self.editing = false;
                return;
            }
            KeyCode::Char('s') if ctrl => {
                self.save_open();
                return;
            }
            KeyCode::Char('f') if ctrl => {
                self.format_open();
                return;
            }
            KeyCode::Char('z') if ctrl => {
                if let Some(o) = &mut self.open
                    && o.buf.undo()
                {
                    self.rehighlight_open();
                    self.ensure_cursor_visible();
                }
                return;
            }
            KeyCode::Char('y') if ctrl => {
                if let Some(o) = &mut self.open
                    && o.buf.redo()
                {
                    self.rehighlight_open();
                    self.ensure_cursor_visible();
                }
                return;
            }
            KeyCode::Char('w') if ctrl => {
                if let Some(o) = &mut self.open {
                    let r = o.buf.row;
                    o.buf.delete_word_left();
                    self.rehighlight_open_from(r);
                }
            }
            KeyCode::Char('u') if ctrl => {
                if let Some(o) = &mut self.open {
                    let r = o.buf.row;
                    o.buf.delete_to_line_start();
                    self.rehighlight_open_from(r);
                }
            }
            KeyCode::Left if ctrl => {
                if let Some(o) = &mut self.open {
                    o.buf.move_word_left();
                }
            }
            KeyCode::Right if ctrl => {
                if let Some(o) = &mut self.open {
                    o.buf.move_word_right();
                }
            }
            KeyCode::Home if ctrl => {
                if let Some(o) = &mut self.open {
                    o.buf.row = 0;
                    o.buf.col = 0;
                }
            }
            KeyCode::End if ctrl => {
                if let Some(o) = &mut self.open {
                    o.buf.row = o.buf.lines.len().saturating_sub(1);
                    o.buf.move_end();
                }
            }
            KeyCode::Up => {
                if let Some(o) = &mut self.open {
                    o.buf.move_up(1);
                }
            }
            KeyCode::Down => {
                if let Some(o) = &mut self.open {
                    o.buf.move_down(1);
                }
            }
            KeyCode::Left => {
                if let Some(o) = &mut self.open {
                    o.buf.move_left();
                }
            }
            KeyCode::Right => {
                if let Some(o) = &mut self.open {
                    o.buf.move_right();
                }
            }
            KeyCode::Home => {
                if let Some(o) = &mut self.open {
                    o.buf.move_home();
                }
            }
            KeyCode::End => {
                if let Some(o) = &mut self.open {
                    o.buf.move_end();
                }
            }
            KeyCode::PageUp => {
                if let Some(o) = &mut self.open {
                    o.buf.move_up(page.saturating_sub(2));
                }
            }
            KeyCode::PageDown => {
                if let Some(o) = &mut self.open {
                    o.buf.move_down(page.saturating_sub(2));
                }
            }
            KeyCode::Enter => {
                if let Some(o) = &mut self.open {
                    let r = o.buf.row;
                    o.buf.newline();
                    self.rehighlight_open_from(r);
                }
            }
            KeyCode::Tab => {
                if let Some(o) = &mut self.open {
                    let r = o.buf.row;
                    o.buf.insert_tab(tab_w);
                    self.rehighlight_open_from(r);
                }
            }
            KeyCode::Backspace => {
                if let Some(o) = &mut self.open {
                    let r0 = o.buf.row;
                    o.buf.backspace();
                    let r = r0.min(o.buf.row);
                    self.rehighlight_open_from(r);
                }
            }
            KeyCode::Delete => {
                if let Some(o) = &mut self.open {
                    let r = o.buf.row;
                    o.buf.delete();
                    self.rehighlight_open_from(r);
                }
            }
            KeyCode::Char(c) if !ctrl => {
                if let Some(o) = &mut self.open {
                    let r = o.buf.row;
                    o.buf.insert_char(c);
                    self.rehighlight_open_from(r);
                }
            }
            _ => {}
        }
        self.ensure_cursor_visible();
    }
}
