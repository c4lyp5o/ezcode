use crate::chat::{self, Chat, Item};
use crate::config::{self, AppConfig};
use crate::editor::EditorBuf;
use crate::fmt;
use crate::git::{self, Base, FileDiff, Kind, Seg};
use crate::hl::Highlighter;
use crate::llm::{self, Ev};
use crate::notes::{self, Note};
use crate::propose::{self, Proposal};
use crate::theme::{Palette, ThemeMode};
use crate::tools;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::widgets::ListState;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Instant, SystemTime};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Diff,
    Files,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    List,
    Content,
}

pub type Pos = (usize, usize);

pub enum Row {
    Hunk(usize),
    Line(usize, usize),
    Pair(Option<Pos>, Option<Pos>),
    Msg(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HunkAct {
    Stage,
    Unstage,
    Discard,
}

pub struct OpenFile {
    pub path: String,
    pub buf: EditorBuf,
    pub binary: bool,
    pub formatter: String,
    pub lines: Vec<Vec<Seg>>,
    pub changed: HashSet<u32>,
    /// first row of each contiguous changed block
    pub chunks: Vec<usize>,
    mtime: Option<SystemTime>,
}

pub struct App {
    pub root: PathBuf,
    pub cfg: AppConfig,
    pub theme: ThemeMode,
    pub branch: String,
    pub base_idx: usize,
    pub view: View,
    pub focus: Focus,
    pub editing: bool,
    pub files: Vec<FileDiff>,
    fp: u64,
    pub sel_diff: usize,
    pub sel_files: usize,
    pub list_state: ListState,
    pub list_rect: Rect,
    pub content_rect: Rect,
    pub rows: Vec<Row>,
    pub scroll: usize,
    pub hscroll: usize,
    pub split: bool,
    pub viewed: HashMap<String, u64>,
    pub all: Vec<String>,
    pub filter: String,
    pub filtering: bool,
    pub open: Option<OpenFile>,
    pub msg: String,
    pub help: bool,
    pub view_h: usize,
    pub view_w: usize,
    pub quit: bool,
    pub hl: Highlighter,
    pub chat: Chat,
    last_check: Instant,
    /// (path, hunk header) waiting for a second `x` to confirm discard
    confirm: Option<(String, String)>,
    /// active compare range (overrides `base_idx` while set)
    pub compare: Option<String>,
    pub comparing: bool,
    pub compare_input: String,
    refs: Vec<String>,
    pub notes: Vec<Note>,
    /// note being written (text lives in `note_input`)
    pub noting: Option<Note>,
    pub note_input: String,
    /// set after `M` exports, so a second `M` clears the notes
    export_armed: bool,
    pub notes_open: bool,
    pub notes_sel: usize,
    pub notes_picked: HashSet<usize>,
    /// notes sent to the AI for a fix, while it works
    fixing: Option<Vec<Note>>,
    /// all assistant text of the current AI run, scanned for edits and notes when it ends
    run_text: String,
    /// AI edits waiting for y / n; the first one is shown
    pub proposals: Vec<(Proposal, Option<Note>)>,
    /// repository program waiting for y / n before it runs; true = save after
    pub trust_ask: Option<(String, bool)>,
    /// "not now": skip the repository's formatter for this session
    trust_skip: bool,
    trust_session: bool,
    /// where trust is saved (`None` keeps it for this session only)
    pub trust_path: Option<PathBuf>,
    /// commit box: open, message being written, staged summary, AI drafting
    pub committing: bool,
    pub commit_input: String,
    pub commit_stat: String,
    pub drafting: bool,
    /// active search in the content; while set, n / N move between matches
    pub search: String,
    pub searching: bool,
    pub search_input: String,
    /// applied AI edits, newest last, for `U`: (path, before, after, note it resolved)
    ai_undo: Vec<(String, String, String, Option<Note>)>,
    /// line mode: pick single lines of one hunk to stage, unstage or discard
    pub line_mode: bool,
    pub line_hunk: usize,
    pub line_cursor: usize,
    pub line_picked: HashSet<usize>,
}

enum Gate {
    Run,
    Ask(String),
    Skip,
}

impl App {
    pub fn new(root: PathBuf) -> Self {
        let cfg = AppConfig::load(&root);
        let ai_cfg = cfg.ai.clone();
        let theme = cfg.theme;
        let viewed = git::load_viewed(&root);
        let saved_notes = notes::load(&root);
        let mut a = App {
            branch: git::branch_name(&root),
            cfg,
            theme,
            root,
            base_idx: 0,
            view: View::Diff,
            focus: Focus::Content,
            editing: false,
            files: vec![],
            fp: 0,
            sel_diff: 0,
            sel_files: 0,
            list_state: ListState::default(),
            list_rect: Rect::default(),
            content_rect: Rect::default(),
            rows: vec![],
            scroll: 0,
            hscroll: 0,
            split: false,
            viewed,
            all: vec![],
            filter: String::new(),
            filtering: false,
            open: None,
            msg: String::new(),
            help: false,
            view_h: 20,
            view_w: 80,
            quit: false,
            hl: Highlighter::new(),
            chat: Chat::new(ai_cfg),
            last_check: Instant::now(),
            confirm: None,
            compare: None,
            comparing: false,
            compare_input: String::new(),
            refs: vec![],
            notes: vec![],
            noting: None,
            note_input: String::new(),
            export_armed: false,
            notes_open: false,
            notes_sel: 0,
            notes_picked: HashSet::new(),
            fixing: None,
            run_text: String::new(),
            proposals: vec![],
            trust_ask: None,
            trust_skip: false,
            trust_session: false,
            trust_path: config::trust_file(),
            committing: false,
            commit_input: String::new(),
            commit_stat: String::new(),
            drafting: false,
            search: String::new(),
            searching: false,
            search_input: String::new(),
            ai_undo: vec![],
            line_mode: false,
            line_hunk: 0,
            line_cursor: 0,
            line_picked: HashSet::new(),
        };
        a.notes = saved_notes;
        a.reload(true);
        a
    }

    pub fn palette(&self) -> &'static Palette {
        Palette::for_mode(self.theme)
    }

    pub fn toggle_theme(&mut self) {
        self.theme = match self.theme {
            ThemeMode::Dark => ThemeMode::Light,
            ThemeMode::Light => ThemeMode::Dark,
        };
        self.hl.diff(&mut self.files, self.theme);
        self.rehighlight_open();
        self.msg = match self.theme {
            ThemeMode::Dark => "theme: dark".into(),
            ThemeMode::Light => "theme: light".into(),
        };
    }

    pub fn base(&self) -> Base {
        match &self.compare {
            Some(spec) => Base::Compare(spec.clone()),
            None => Base::ALL[self.base_idx].clone(),
        }
    }

    fn matches(&self, p: &str) -> bool {
        self.filter.is_empty() || p.to_lowercase().contains(&self.filter.to_lowercase())
    }

    pub fn visible_diff(&self) -> Vec<usize> {
        (0..self.files.len())
            .filter(|&i| self.matches(&self.files[i].path))
            .collect()
    }

    pub fn visible_all(&self) -> Vec<usize> {
        (0..self.all.len())
            .filter(|&i| self.matches(&self.all[i]))
            .collect()
    }

    pub fn cur_diff(&self) -> Option<&FileDiff> {
        let v = self.visible_diff();
        v.get(self.sel_diff).map(|&i| &self.files[i])
    }

    fn cur_path(&self) -> Option<String> {
        match self.view {
            View::Diff => self.cur_diff().map(|f| f.path.clone()),
            View::Files => {
                let v = self.visible_all();
                v.get(self.sel_files).map(|&i| self.all[i].clone())
            }
        }
    }

    pub fn is_viewed(&self, f: &FileDiff) -> bool {
        self.viewed.get(&f.path) == Some(&f.hash)
    }

    /// Re-run git and rebuild state. Without `force`, only when something changed.
    pub fn reload(&mut self, force: bool) {
        let (mut files, fp) = git::load(&self.root, &self.base());
        let all = git::all_files(&self.root);
        if !force && fp == self.fp && all == self.all {
            return;
        }
        let keep = self.cur_diff().map(|f| (f.path.clone(), f.hash));
        self.hl.diff(&mut files, self.theme);
        self.files = files;
        self.fp = fp;
        self.all = all;
        self.branch = git::branch_name(&self.root);
        if let Some((p, _)) = &keep
            && let Some(i) = self
                .visible_diff()
                .iter()
                .position(|&i| self.files[i].path == *p)
        {
            self.sel_diff = i;
        }
        let n = self.visible_diff().len();
        self.sel_diff = self.sel_diff.min(n.saturating_sub(1));
        let n = self.visible_all().len();
        self.sel_files = self.sel_files.min(n.saturating_sub(1));
        let same =
            keep.is_some_and(|(p, h)| self.cur_diff().is_some_and(|f| f.path == p && f.hash == h));
        self.build_rows();
        if !same {
            self.line_mode = false;
            self.line_picked.clear();
        }
        if !same && self.view == View::Diff {
            self.scroll = 0;
        }
        if self.view == View::Files && !self.is_dirty() {
            self.load_open(true);
        }
        self.reanchor_notes();
        self.clamp();
    }

    /// Keep notes on their code: move each to the nearest line with the same text, or
    /// mark it stale when that text is gone. Notes on removed lines stay as they are.
    fn reanchor_notes(&mut self) {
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

    pub fn is_dirty(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.buf.dirty)
    }

    pub fn tick(&mut self) {
        if self.last_check.elapsed().as_millis() < 1200 {
            return;
        }
        self.last_check = Instant::now();
        self.reload(false);
        if self.view == View::Files
            && !self.is_dirty()
            && let Some(o) = &self.open
        {
            let m = std::fs::metadata(self.root.join(&o.path))
                .and_then(|m| m.modified())
                .ok();
            if m != o.mtime {
                self.load_open(true);
            }
        }
    }

    fn build_rows(&mut self) {
        self.rows.clear();
        let Some(f) = self.cur_diff() else { return };
        let mut rows = vec![];
        if f.binary {
            rows.push(Row::Msg("binary or very large file".into()));
        } else if f.hunks.is_empty() {
            rows.push(Row::Msg(
                "no textual changes (mode change or empty file)".into(),
            ));
        }
        for (hi, h) in f.hunks.iter().enumerate() {
            rows.push(Row::Hunk(hi));
            if !self.split {
                rows.extend((0..h.lines.len()).map(|li| Row::Line(hi, li)));
                continue;
            }
            let mut i = 0;
            while i < h.lines.len() {
                match h.lines[i].kind {
                    Kind::Ctx => {
                        rows.push(Row::Pair(Some((hi, i)), Some((hi, i))));
                        i += 1;
                    }
                    _ => {
                        let ds = i;
                        while i < h.lines.len() && h.lines[i].kind == Kind::Del {
                            i += 1;
                        }
                        let as_ = i;
                        while i < h.lines.len() && h.lines[i].kind == Kind::Add {
                            i += 1;
                        }
                        let (nd, na) = (as_ - ds, i - as_);
                        for k in 0..nd.max(na) {
                            rows.push(Row::Pair(
                                (k < nd).then_some((hi, ds + k)),
                                (k < na).then_some((hi, as_ + k)),
                            ));
                        }
                    }
                }
            }
        }
        self.rows = rows;
    }

    fn highlight_buf(&self, path: &str, buf: &EditorBuf, binary: bool) -> Vec<Vec<Seg>> {
        let p = self.palette();
        if binary {
            return vec![vec![(p.mute, "<binary file>".into())]];
        }
        let cleaned: Vec<String> = buf.lines.iter().map(|l| git::clean(l)).collect();
        if cleaned.len() > 20_000 {
            cleaned.into_iter().map(|l| vec![(p.dim, l)]).collect()
        } else {
            let refs: Vec<&str> = cleaned.iter().map(String::as_str).collect();
            self.hl.lines(path, &refs, self.theme)
        }
    }

    fn rehighlight_open(&mut self) {
        let Some(o) = &self.open else { return };
        let hl = self.highlight_buf(&o.path, &o.buf, o.binary);
        if let Some(o) = &mut self.open {
            o.lines = hl;
        }
    }

    fn load_open(&mut self, keep_scroll: bool) {
        let Some(path) = self.cur_path() else {
            self.open = None;
            return;
        };
        let full = self.root.join(&path);
        let mtime = std::fs::metadata(&full).and_then(|m| m.modified()).ok();
        let bytes = std::fs::read(&full).unwrap_or_default();
        let binary = bytes.contains(&0);
        let buf = if binary {
            EditorBuf::from_bytes(b"")
        } else {
            EditorBuf::from_bytes(&bytes)
        };
        let lines = self.highlight_buf(&path, &buf, binary);
        let formatter = fmt::resolve(&self.root, &path, &self.cfg)
            .name()
            .to_string();
        let changed: HashSet<u32> = self
            .files
            .iter()
            .find(|f| f.path == path)
            .map(|f| {
                f.hunks
                    .iter()
                    .flat_map(|h| &h.lines)
                    .filter(|l| l.kind == Kind::Add)
                    .filter_map(|l| l.new)
                    .collect()
            })
            .unwrap_or_default();
        let mut sorted: Vec<u32> = changed.iter().copied().collect();
        sorted.sort_unstable();
        let mut chunks = vec![];
        let mut prev = 0;
        for n in sorted {
            if prev == 0 || n != prev + 1 {
                chunks.push(n as usize - 1);
            }
            prev = n;
        }
        self.open = Some(OpenFile {
            path,
            buf,
            binary,
            formatter,
            lines,
            changed,
            chunks,
            mtime,
        });
        if !keep_scroll {
            self.scroll = 0;
            self.hscroll = 0;
        }
        self.clamp();
    }

    pub fn content_len(&self) -> usize {
        match self.view {
            View::Diff => self.rows.len(),
            View::Files => self.open.as_ref().map_or(0, |o| o.lines.len()),
        }
    }

    fn clamp(&mut self) {
        self.scroll = self.scroll.min(self.content_len().saturating_sub(1));
    }

    pub fn scroll_by(&mut self, d: isize) {
        self.scroll = self.scroll.saturating_add_signed(d);
        self.clamp();
    }

    fn list_len(&self) -> usize {
        match self.view {
            View::Diff => self.visible_diff().len(),
            View::Files => self.visible_all().len(),
        }
    }

    pub fn sel(&self) -> usize {
        match self.view {
            View::Diff => self.sel_diff,
            View::Files => self.sel_files,
        }
    }

    pub fn select(&mut self, i: usize) {
        self.editing = false;
        let n = self.list_len();
        let i = i.min(n.saturating_sub(1));
        match self.view {
            View::Diff => self.sel_diff = i,
            View::Files => self.sel_files = i,
        }
        self.scroll = 0;
        self.hscroll = 0;
        match self.view {
            View::Diff => self.build_rows(),
            View::Files => self.load_open(false),
        }
    }

    fn select_delta(&mut self, d: isize) {
        let n = self.list_len();
        if n == 0 {
            return;
        }
        self.select(self.sel().saturating_add_signed(d).min(n - 1));
    }

    fn jump_change(&mut self, forward: bool) {
        let starts: Vec<usize> = match self.view {
            View::Diff => self
                .rows
                .iter()
                .enumerate()
                .filter(|(_, r)| matches!(r, Row::Hunk(_)))
                .map(|(i, _)| i)
                .collect(),
            View::Files => self
                .open
                .as_ref()
                .map(|o| o.chunks.clone())
                .unwrap_or_default(),
        };
        let target = if forward {
            starts.iter().find(|&&s| s > self.scroll)
        } else {
            starts.iter().rev().find(|&&s| s < self.scroll)
        };
        match target {
            Some(&t) => self.scroll = t,
            None if forward => self.next_file_hint(),
            None => self.msg = "first change".into(),
        }
        self.clamp();
    }

    fn next_file_hint(&mut self) {
        self.msg = "last change in file — ] for next file".into();
    }

    fn set_base(&mut self, i: usize) {
        self.base_idx = i % Base::ALL.len();
        self.compare = None;
        self.sel_diff = 0;
        self.reload(true);
        self.select(0);
        self.msg = format!("diff: {}", self.base().label());
    }

    fn open_at_cursor(&mut self, start_edit: bool) {
        let Some(f) = self.cur_diff() else { return };
        let path = f.path.clone();
        let line = self.rows[self.scroll.min(self.rows.len().saturating_sub(1))..]
            .iter()
            .find_map(|r| match r {
                Row::Line(h, l) => f.hunks[*h].lines[*l].new,
                Row::Pair(_, Some((h, l))) | Row::Pair(Some((h, l)), _) => {
                    f.hunks[*h].lines[*l].new
                }
                _ => None,
            })
            .unwrap_or(1);
        if !self.root.join(&path).is_file() {
            self.msg = "file no longer exists (deleted)".into();
            return;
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

    fn ensure_cursor_visible(&mut self) {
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
                self.trust_ask = Some((what, false));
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
                    self.trust_ask = Some((what, true));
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

    fn edit_key(&mut self, k: KeyEvent) {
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
                    o.buf.newline();
                }
                self.rehighlight_open();
            }
            KeyCode::Tab => {
                if let Some(o) = &mut self.open {
                    o.buf.insert_tab(tab_w);
                }
                self.rehighlight_open();
            }
            KeyCode::Backspace => {
                if let Some(o) = &mut self.open {
                    o.buf.backspace();
                }
                self.rehighlight_open();
            }
            KeyCode::Delete => {
                if let Some(o) = &mut self.open {
                    o.buf.delete();
                }
                self.rehighlight_open();
            }
            KeyCode::Char(c) if !ctrl => {
                if let Some(o) = &mut self.open {
                    o.buf.insert_char(c);
                }
                self.rehighlight_open();
            }
            _ => {}
        }
        self.ensure_cursor_visible();
    }

    fn toggle_viewed(&mut self) {
        let Some(f) = self.cur_diff() else { return };
        let (p, h) = (f.path.clone(), f.hash);
        if self.viewed.get(&p) == Some(&h) {
            self.viewed.remove(&p);
        } else {
            self.viewed.insert(p, h);
            // advance to the next file that is not yet viewed
            let vis = self.visible_diff();
            let next =
                (self.sel_diff + 1..vis.len()).find(|&k| !self.is_viewed(&self.files[vis[k]]));
            if let Some(k) = next {
                self.select(k);
            }
        }
        if let Err(e) = git::save_viewed(&self.root, &self.viewed) {
            self.msg = format!("could not save reviewed marks: {e}");
        }
    }

    /// Hunk under the top of the diff view (same rule as `open_at_cursor`).
    /// The hunk keys act on: the one in line mode, else the one at the top.
    pub fn active_hunk(&self) -> Option<usize> {
        if self.line_mode {
            Some(self.line_hunk)
        } else {
            self.cur_hunk()
        }
    }

    fn start_line_mode(&mut self) {
        let Some(h) = self.cur_hunk() else {
            self.msg = "no hunk here".into();
            return;
        };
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

    fn keep_line_cursor_visible(&mut self) {
        let h = self.view_h.max(1);
        if self.line_cursor < self.scroll {
            self.scroll = self.line_cursor;
        } else if self.line_cursor >= self.scroll + h {
            self.scroll = self.line_cursor + 1 - h;
        }
    }

    fn line_key(&mut self, k: KeyEvent) {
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

    fn hunk_action(&mut self, act: HunkAct) {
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
        let (args, done): (&[&str], &str) = match act {
            HunkAct::Stage => (&["--cached"], "staged"),
            HunkAct::Unstage => (&["--cached", "-R"], "unstaged"),
            HunkAct::Discard => (&["-R"], "discarded"),
        };
        match git::apply(&self.root, &patch, args) {
            Ok(()) => {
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

    fn untracked_action(&mut self, act: HunkAct, path: String) {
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

    /// First call arms the confirm and returns false; a second call on the same target returns true.
    fn confirmed(&mut self, path: &str, header: &str, what: &str) -> bool {
        let target = (path.to_string(), header.to_string());
        if self.confirm.as_ref() == Some(&target) {
            self.confirm = None;
            return true;
        }
        self.confirm = Some(target);
        self.msg = format!("press x again to discard {what} — cannot be undone");
        false
    }

    fn reload_keep_scroll(&mut self) {
        let scroll = self.scroll;
        self.reload(true);
        self.scroll = scroll;
        self.clamp();
    }

    /// Diff line under the top of the view: (line, old side only, code).
    fn line_at_top(&self) -> Option<(u32, bool, String)> {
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

    fn start_note(&mut self) {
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

    fn note_key(&mut self, k: KeyEvent) {
        match k.code {
            KeyCode::Esc => self.noting = None,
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
            KeyCode::Char(c) if !k.modifiers.contains(KeyModifiers::CONTROL) => {
                self.note_input.push(c)
            }
            _ => {}
        }
    }

    fn export_notes(&mut self) {
        if self.notes.is_empty() {
            self.msg = "no notes yet — m adds one on the line at the top".into();
            return;
        }
        if self.export_armed {
            self.export_armed = false;
            self.notes.clear();
            self.msg = match notes::save(&self.root, &self.notes) {
                Ok(()) => "cleared all notes".into(),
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
        if !cfg!(test) {
            use std::io::Write;
            let mut out = std::io::stdout();
            let _ = out.write_all(notes::osc52(&text).as_bytes());
            let _ = out.flush();
        }
        let n = self.notes.len();
        self.msg = match (saved, file) {
            (true, Some(f)) => format!(
                "copied {n} notes to clipboard and {} — M again clears them",
                f.display()
            ),
            _ => format!("copied {n} notes to clipboard — M again clears them"),
        };
        self.export_armed = true;
    }

    fn open_commit(&mut self) {
        if !git::has_staged(&self.root) {
            self.msg = "nothing staged — y stages the hunk at the top".into();
            return;
        }
        self.commit_stat = git::staged_stat(&self.root);
        self.committing = true;
    }

    fn commit_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Esc => {
                self.committing = false;
                if self.drafting {
                    self.chat.cancel.store(true, Ordering::Relaxed);
                }
            }
            KeyCode::Char('s') if ctrl => {
                let message = self.commit_input.trim().to_string();
                if message.is_empty() {
                    self.msg = "write a message first, or Tab for an AI draft".into();
                    return;
                }
                match git::commit(&self.root, &format!("{message}\n")) {
                    Ok(done) => {
                        self.committing = false;
                        self.commit_input.clear();
                        self.msg = format!("committed {done}");
                        self.reload(true);
                    }
                    Err(e) => self.msg = e,
                }
            }
            KeyCode::Tab if !self.drafting => self.draft_commit(),
            KeyCode::Enter => self.commit_input.push('\n'),
            KeyCode::Backspace => {
                self.commit_input.pop();
            }
            KeyCode::Char(c) if !ctrl => self.commit_input.push(c),
            _ => {}
        }
    }

    /// Ask the AI for a commit message for the staged changes; it fills the commit box.
    fn draft_commit(&mut self) {
        if self.chat.busy {
            self.msg = "AI is working — wait for it, or Ctrl-C cancels".into();
            return;
        }
        let prompt = "Write a git commit message for the staged changes. Read them with git_diff using base \"staged\". \
Reply with only the message inside a ```commit fenced block: a subject line in the imperative, at most 72 characters, \
then a blank line and a short body only if it helps explain why. Follow the style of recent commits (git_log). No notes, edits or other text outside the block."
            .to_string();
        self.chat_request("draft a commit message".into(), prompt);
        if self.chat.busy {
            self.drafting = true;
            self.msg = "AI is drafting a message…".into();
        }
    }
    fn gate(&self, path: &str) -> Gate {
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

    fn trust_key(&mut self, k: KeyEvent) {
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

    fn notes_key(&mut self, k: KeyEvent) {
        let n = self.notes.len();
        match k.code {
            KeyCode::Esc | KeyCode::Char('L') | KeyCode::Char('q') => self.notes_open = false,
            KeyCode::Char('j') | KeyCode::Down if n > 0 => {
                self.notes_sel = (self.notes_sel + 1).min(n - 1)
            }
            KeyCode::Char('k') | KeyCode::Up => self.notes_sel = self.notes_sel.saturating_sub(1),
            KeyCode::Char(' ') if n > 0 => {
                if !self.notes_picked.remove(&self.notes_sel) {
                    self.notes_picked.insert(self.notes_sel);
                }
                self.notes_sel = (self.notes_sel + 1).min(n - 1);
            }
            KeyCode::Char('d') if n > 0 => {
                self.notes.remove(self.notes_sel);
                self.notes_picked.clear();
                self.notes_sel = self.notes_sel.min(self.notes.len().saturating_sub(1));
                if let Err(e) = notes::save(&self.root, &self.notes) {
                    self.msg = format!("could not save notes: {e}");
                }
            }
            KeyCode::Enter if n > 0 => {
                let note = self.notes[self.notes_sel].clone();
                self.notes_open = false;
                self.jump_to_note(&note);
            }
            KeyCode::Char('a') if n > 0 => self.ask_fix(),
            _ => {}
        }
    }

    fn jump_to_note(&mut self, note: &Note) {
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
    fn ask_fix(&mut self) {
        if self.chat.busy {
            self.msg = "AI is working — Ctrl-C cancels".into();
            return;
        }
        let mut idx: Vec<usize> = self.notes_picked.iter().copied().collect();
        if idx.is_empty() {
            idx.push(self.notes_sel);
        }
        idx.sort_unstable();
        let sent: Vec<Note> = idx
            .iter()
            .filter_map(|&i| self.notes.get(i).cloned())
            .collect();
        let shown = format!("fix {} review note(s)", sent.len());
        self.notes_open = false;
        self.notes_picked.clear();
        self.fixing = Some(sent.clone());
        self.chat_request(shown, propose::prompt(&sent));
        if !self.chat.busy {
            self.fixing = None;
        } else {
            self.msg = "AI is reading the code — its edits will show here for y / n".into();
        }
    }

    /// When an AI run ends: queue any edit blocks for y / n, and turn `@@@ NOTE`
    /// lines into AI notes (only for normal chat, not note fixes).
    fn finish_fix(&mut self, ok: bool) {
        let sent = self.fixing.take();
        let text = std::mem::take(&mut self.run_text);
        if std::mem::take(&mut self.drafting) {
            match (ok, commit_draft(&text)) {
                (true, Some(draft)) if self.committing => {
                    self.commit_input = draft;
                    self.msg = "AI draft ready — edit it, then Ctrl+S commits".into();
                }
                (true, None) => self.msg = "AI gave no message — see the AI panel (A)".into(),
                _ => {}
            }
            return;
        }
        if !ok {
            return;
        }
        let root = self.root.clone();
        self.proposals = propose::parse(&text)
            .into_iter()
            .filter(|p| tools::safe_path(&root, &p.path).is_ok_and(|f| f.is_file()))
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
        if edits > 0 {
            self.msg = format!("AI proposed {edits} edit(s) — y applies, n skips");
        } else if added > 0 {
            self.msg = format!("AI added {added} note(s) — L to pick what it should fix");
        } else if sent.is_some() {
            self.msg = "AI proposed no edits — see the AI panel (A)".into();
        }
    }

    fn add_ai_notes(&mut self, text: &str) -> usize {
        let mut added = 0;
        for (path, line, msg) in notes::parse_ai(text) {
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

    fn proposal_key(&mut self, k: KeyEvent) {
        match k.code {
            KeyCode::Char('y') => {
                let (p, note) = self.proposals.remove(0);
                self.msg = match self.apply_proposal(&p) {
                    Ok((before, after)) => {
                        if self.ai_undo.len() >= 10 {
                            self.ai_undo.remove(0);
                        }
                        self.ai_undo
                            .push((p.path.clone(), before, after, note.clone()));
                        if let Some(n) = note {
                            self.notes.retain(|x| x.path != n.path || x.text != n.text);
                            if let Err(e) = notes::save(&self.root, &self.notes) {
                                self.msg = format!("could not save notes: {e}");
                            }
                        }
                        self.reload_keep_scroll();
                        format!("applied edit to {} — U undoes it", p.path)
                    }
                    Err(e) => e,
                };
            }
            KeyCode::Char('n') => {
                self.proposals.remove(0);
            }
            KeyCode::Esc => self.proposals.clear(),
            _ => {}
        }
    }

    /// Undo the last applied AI edit, if the file has not changed since.
    fn undo_ai_edit(&mut self) {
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
        if let Err(e) = std::fs::write(&full, before) {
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
        self.msg = format!("undid the AI edit to {path}");
    }

    /// Write one AI edit; returns the file's text before and after.
    fn apply_proposal(&self, p: &Proposal) -> Result<(String, String), String> {
        if self.is_dirty() && self.open.as_ref().is_some_and(|o| o.path == p.path) {
            return Err(format!("{} has unsaved edits — save first", p.path));
        }
        let full = tools::safe_path(&self.root, &p.path)?;
        let bytes = std::fs::read(&full).map_err(|e| e.to_string())?;
        let content = String::from_utf8(bytes).map_err(|_| format!("{} is not UTF-8", p.path))?;
        let updated = propose::apply_to(&content, p)?;
        std::fs::write(&full, &updated).map_err(|e| format!("could not write {}: {e}", p.path))?;
        Ok((content, updated))
    }

    fn search_key(&mut self, k: KeyEvent) {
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
    fn jump_match(&mut self, forward: bool, here: bool) {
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

    fn compare_key(&mut self, k: KeyEvent) {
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
    fn complete_ref(&mut self) {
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

    fn switch_view(&mut self) {
        self.editing = false;
        self.view = if self.view == View::Diff {
            View::Files
        } else {
            View::Diff
        };
        self.filter.clear();
        self.scroll = 0;
        match self.view {
            View::Diff => self.build_rows(),
            View::Files => {
                if let Some(p) = self.cur_diff().map(|f| f.path.clone())
                    && let Some(i) = self.visible_all().iter().position(|&i| self.all[i] == p)
                {
                    self.sel_files = i;
                }
                self.load_open(false);
            }
        }
    }

    pub fn key(&mut self, k: KeyEvent) {
        self.msg.clear();
        if k.code != KeyCode::Char('x') {
            self.confirm = None;
        }
        if k.code != KeyCode::Char('M') {
            self.export_armed = false;
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if self.help {
            self.help = false;
            return;
        }
        if self.trust_ask.is_some() {
            self.trust_key(k);
            return;
        }
        if self.chat.typing {
            self.chat_key(k);
            return;
        }
        if self.editing {
            self.edit_key(k);
            return;
        }
        if self.committing {
            self.commit_key(k);
            return;
        }
        if !self.proposals.is_empty() {
            self.proposal_key(k);
            return;
        }
        if self.notes_open {
            self.notes_key(k);
            return;
        }
        if self.comparing {
            self.compare_key(k);
            return;
        }
        if self.searching {
            self.search_key(k);
            return;
        }
        if self.line_mode && self.view == View::Diff {
            self.line_key(k);
            return;
        }
        if self.noting.is_some() {
            self.note_key(k);
            return;
        }
        if self.filtering {
            match k.code {
                KeyCode::Esc => {
                    self.filter.clear();
                    self.filtering = false;
                }
                KeyCode::Enter => self.filtering = false,
                KeyCode::Backspace => {
                    self.filter.pop();
                }
                KeyCode::Char(c) if !ctrl => self.filter.push(c),
                _ => {}
            }
            self.select(0);
            return;
        }
        let page = self.view_h.max(2) as isize;
        match k.code {
            KeyCode::Char('c') if ctrl => self.quit = true,
            KeyCode::Char('Q') => self.quit = true,
            KeyCode::Char('q') => {
                if self.is_dirty() {
                    self.msg = "unsaved changes — Ctrl-S to save, Q to quit without saving".into();
                } else {
                    self.quit = true;
                }
            }
            KeyCode::Char('s') if ctrl && self.view == View::Files => self.save_open(),
            KeyCode::Char('f') if ctrl && self.view == View::Files => {
                self.format_open();
            }
            KeyCode::Char('i') => self.enter_edit(),
            KeyCode::Char('F') if self.view == View::Files => {
                self.format_open();
            }
            KeyCode::Esc if !self.search.is_empty() => {
                self.search.clear();
                self.msg = "search cleared — n / p move between hunks again".into();
            }
            KeyCode::Char('S') => {
                self.searching = true;
                self.search_input = self.search.clone();
            }
            KeyCode::Esc if !self.filter.is_empty() => {
                self.filter.clear();
                self.select(0);
            }
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char('a') => {
                self.chat.open = true;
                self.chat.typing = true;
            }
            KeyCode::Char('A') => {
                self.chat.open = !self.chat.open;
                self.chat.typing = false;
            }
            KeyCode::Char('e') if self.view == View::Diff => self.chat_send("/explain".into()),
            KeyCode::Char('R') => self.chat_send("/review".into()),
            KeyCode::Char(c @ '1'..='9') if self.chat.open && !self.chat.refs.is_empty() => {
                self.open_ref(c as usize - '1' as usize)
            }
            KeyCode::Esc if self.chat.busy => self.chat.cancel.store(true, Ordering::Relaxed),
            KeyCode::Char('/') => {
                self.filtering = true;
                self.focus = Focus::List;
            }
            KeyCode::Tab => {
                self.focus = if self.focus == Focus::List {
                    Focus::Content
                } else {
                    Focus::List
                }
            }
            KeyCode::Char('f') => self.switch_view(),
            KeyCode::Char('t') => self.toggle_theme(),
            KeyCode::Char('b') => self.set_base(self.base_idx + 1),
            KeyCode::Char('B') => self.set_base(self.base_idx + Base::ALL.len() - 1),
            KeyCode::Char('s') if self.view == View::Diff => {
                let keep = self.cur_hunk();
                self.split = !self.split;
                self.build_rows();
                self.scroll = keep
                    .and_then(|h| {
                        self.rows
                            .iter()
                            .position(|r| matches!(r, Row::Hunk(x) if *x == h))
                    })
                    .unwrap_or(0);
                self.clamp();
                self.msg = if self.split {
                    "side-by-side".into()
                } else {
                    "unified".into()
                };
            }
            KeyCode::Char('r') => {
                self.cfg = AppConfig::load(&self.root);
                self.chat.cfg = self.cfg.ai.clone();
                self.reload(true);
                self.msg = "refreshed".into();
            }
            KeyCode::Char('v') if self.view == View::Diff => self.toggle_viewed(),
            KeyCode::Char('C') => self.open_commit(),
            KeyCode::Char('U') => self.undo_ai_edit(),
            KeyCode::Char('V') if self.view == View::Diff => self.start_line_mode(),
            KeyCode::Char('m') if self.view == View::Diff && !ctrl => self.start_note(),
            KeyCode::Char('M') if self.view == View::Diff => self.export_notes(),
            KeyCode::Char('L') if self.view == View::Diff => {
                self.notes_open = true;
                self.notes_sel = self.notes_sel.min(self.notes.len().saturating_sub(1));
            }
            KeyCode::Char('c') if self.view == View::Diff && !ctrl => {
                self.comparing = true;
                self.compare_input = self.compare.clone().unwrap_or_default();
                self.refs = git::refs(&self.root);
            }
            KeyCode::Char('y') if self.view == View::Diff && !ctrl => {
                self.hunk_action(HunkAct::Stage)
            }
            KeyCode::Char('u') if self.view == View::Diff && !ctrl => {
                self.hunk_action(HunkAct::Unstage)
            }
            KeyCode::Char('x') if self.view == View::Diff && !ctrl => {
                self.hunk_action(HunkAct::Discard)
            }
            KeyCode::Char(']') | KeyCode::Char('J') => self.select_delta(1),
            KeyCode::Char('[') | KeyCode::Char('K') => self.select_delta(-1),
            KeyCode::Char('n') if !self.search.is_empty() => self.jump_match(true, false),
            KeyCode::Char('N') if !self.search.is_empty() => self.jump_match(false, false),
            KeyCode::Char('n') => self.jump_change(true),
            KeyCode::Char('p') | KeyCode::Char('N') => self.jump_change(false),
            KeyCode::Enter => {
                if self.view == View::Diff && self.focus == Focus::Content {
                    self.open_at_cursor(false);
                } else {
                    self.focus = Focus::Content;
                }
            }
            KeyCode::Char('d') if ctrl => self.scroll_by(page / 2),
            KeyCode::Char('u') if ctrl => self.scroll_by(-page / 2),
            KeyCode::PageDown | KeyCode::Char(' ') => self.scroll_by(page - 2),
            KeyCode::PageUp => self.scroll_by(-(page - 2)),
            KeyCode::Char('h') | KeyCode::Left => self.hscroll = self.hscroll.saturating_sub(8),
            KeyCode::Char('l') | KeyCode::Right => self.hscroll += 8,
            KeyCode::Char('0') => self.hscroll = 0,
            KeyCode::Char('g') | KeyCode::Home => {
                if self.focus == Focus::List {
                    self.select(0)
                } else {
                    self.scroll = 0
                }
            }
            KeyCode::Char('G') | KeyCode::End => {
                if self.focus == Focus::List {
                    self.select(usize::MAX)
                } else {
                    self.scroll = self.content_len().saturating_sub(1)
                }
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if self.focus == Focus::List {
                    self.select_delta(1)
                } else {
                    self.scroll_by(1)
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if self.focus == Focus::List {
                    self.select_delta(-1)
                } else {
                    self.scroll_by(-1)
                }
            }
            _ => {}
        }
    }

    pub fn mouse(&mut self, m: MouseEvent) {
        let c = self.chat.rect;
        let in_chat = self.chat.open
            && m.column >= c.x
            && m.column < c.x + c.width
            && m.row >= c.y
            && m.row < c.y + c.height;
        match m.kind {
            MouseEventKind::ScrollDown if in_chat => {
                self.chat.scroll = self.chat.scroll.saturating_sub(3)
            }
            MouseEventKind::ScrollUp if in_chat => self.chat.scroll += 3,
            MouseEventKind::ScrollDown => self.scroll_by(3),
            MouseEventKind::ScrollUp => self.scroll_by(-3),
            MouseEventKind::Down(_) => {
                let r = self.list_rect;
                if m.column >= r.x
                    && m.column < r.x + r.width
                    && m.row > r.y
                    && m.row < r.y + r.height
                {
                    let i = self.list_state.offset() + (m.row - r.y - 1) as usize;
                    if i < self.list_len() {
                        self.select(i);
                        self.focus = Focus::List;
                    }
                } else if self.view == View::Files {
                    let cr = self.content_rect;
                    if m.column >= cr.x
                        && m.column < cr.x + cr.width
                        && m.row >= cr.y
                        && m.row < cr.y + cr.height
                    {
                        let target_row = self.scroll + (m.row - cr.y) as usize;
                        let vis_col = (m.column - cr.x).saturating_sub(8) as usize + self.hscroll;
                        if let Some(o) = &mut self.open
                            && !o.binary
                        {
                            o.buf.row = target_row.min(o.buf.lines.len().saturating_sub(1));
                            o.buf.col = o.buf.char_col_from_visual(o.buf.row, vis_col);
                            self.focus = Focus::Content;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    pub fn totals(&self) -> (usize, usize, usize) {
        let a = self.files.iter().map(|f| f.adds).sum();
        let d = self.files.iter().map(|f| f.dels).sum();
        let v = self.files.iter().filter(|f| self.is_viewed(f)).count();
        (a, d, v)
    }

    pub fn paste(&mut self, s: &str) {
        if self.chat.typing {
            self.chat.input.push_str(&s.replace(['\r', '\n'], " "));
        } else if self.editing {
            if let Some(o) = &mut self.open {
                o.buf.insert_str(s);
            }
            self.rehighlight_open();
            self.ensure_cursor_visible();
        }
    }

    fn chat_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Esc => self.chat.typing = false,
            KeyCode::Char('c') if ctrl => {
                if self.chat.busy {
                    self.chat.cancel.store(true, Ordering::Relaxed);
                } else {
                    self.chat.typing = false;
                }
            }
            KeyCode::Char('u') if ctrl => self.chat.input.clear(),
            KeyCode::Char('w') if ctrl => {
                let t = self.chat.input.trim_end().len();
                let cut = self.chat.input[..t].rfind(' ').map_or(0, |i| i + 1);
                self.chat.input.truncate(cut);
            }
            KeyCode::Backspace => {
                self.chat.input.pop();
            }
            KeyCode::PageUp => self.chat.scroll += 8,
            KeyCode::PageDown => self.chat.scroll = self.chat.scroll.saturating_sub(8),
            KeyCode::Enter => {
                if self.chat.busy {
                    self.msg = "AI is working — Ctrl-C cancels".into();
                } else if !self.chat.input.trim().is_empty() {
                    let t = std::mem::take(&mut self.chat.input);
                    self.chat_send(t);
                }
            }
            KeyCode::Char(c) if !ctrl => self.chat.input.push(c),
            _ => {}
        }
    }

    fn cursor_line(&self) -> Option<u32> {
        let f = self.cur_diff()?;
        self.rows.get(self.scroll..)?.iter().find_map(|r| match r {
            Row::Line(h, l) => f.hunks[*h].lines[*l].new,
            Row::Pair(_, Some((h, l))) | Row::Pair(Some((h, l)), _) => f.hunks[*h].lines[*l].new,
            _ => None,
        })
    }

    /// Describe what the user is looking at, attached to each question.
    fn chat_context(&self) -> String {
        let allow = self.chat.cfg.as_ref().is_some_and(|c| c.read_secrets);
        let hidden = |p: &str| !allow && tools::looks_secret(p);
        let mut s = String::from("\n\n[IDE context]\n");
        let list: Vec<String> = self
            .files
            .iter()
            .take(40)
            .map(|f| format!("{} {} (+{} -{})", f.status.letter(), f.path, f.adds, f.dels))
            .collect();
        s.push_str(&format!(
            "Diff base: {}. Changed files ({}): {}\n",
            self.base().label(),
            self.files.len(),
            list.join(", ")
        ));
        match self.view {
            View::Diff => {
                let Some(f) = self.cur_diff() else { return s };
                if hidden(&f.path) {
                    s.push_str(&format!(
                        "User is viewing {} (contents hidden: looks like a secret)\n",
                        f.path
                    ));
                    return s;
                }
                s.push_str(&format!("User is viewing the diff of {}", f.path));
                if let Some(n) = self.cursor_line() {
                    s.push_str(&format!(", cursor near new line {n}"));
                }
                s.push_str(":\n");
                let mut d = String::new();
                for h in &f.hunks {
                    d.push_str(&format!("{}\n", h.header));
                    for l in &h.lines {
                        let sign = match l.kind {
                            Kind::Add => '+',
                            Kind::Del => '-',
                            Kind::Ctx => ' ',
                        };
                        d.push_str(&format!("{sign}{}\n", l.text));
                    }
                    if d.len() > 10_000 {
                        d.push_str("…[truncated; use git_diff for the rest]\n");
                        break;
                    }
                }
                s.push_str(&d);
            }
            View::Files => {
                if let Some(o) = &self.open {
                    if hidden(&o.path) {
                        s.push_str(&format!(
                            "User is reading {} (contents hidden: looks like a secret)\n",
                            o.path
                        ));
                        return s;
                    }
                    let end = (self.scroll + self.view_h).min(o.lines.len());
                    s.push_str(&format!(
                        "User is reading {} lines {}-{}:\n",
                        o.path,
                        self.scroll + 1,
                        end
                    ));
                    for (i, segs) in o.lines.iter().enumerate().take(end).skip(self.scroll) {
                        let text: String = segs.iter().map(|(_, t)| t.as_str()).collect();
                        s.push_str(&format!("{:>5}| {text}\n", i + 1));
                    }
                }
            }
        }
        s
    }

    pub fn chat_send(&mut self, text: String) {
        self.chat.open = true;
        let text = text.trim().to_string();
        let prompt = match text.as_str() {
            "/clear" => {
                self.chat.items.clear();
                self.chat.msgs.clear();
                self.chat.refs.clear();
                return;
            }
            "/review" => "Review the current changes. Use git_diff and read surrounding code where needed. Report real bugs, regressions, missed edge cases and risky changes, most severe first. Put each finding on its own line as `@@@ NOTE path:line short description` (path:line in the new file) so the user can pick which ones you fix. Say so plainly if it looks fine.".to_string(),
            "/explain" => "Explain what the change I'm looking at does and why it likely was made, then point out anything suspicious. Keep it short.".to_string(),
            "/summary" => "Summarize all current changes in plain words: what was done, grouped by intent, and which files matter most.".to_string(),
            _ => text.clone(),
        };
        self.chat_request(text, prompt);
    }

    /// Send `prompt` to the AI; the chat shows `text` as the user's message.
    fn chat_request(&mut self, text: String, prompt: String) {
        if !self.chat.busy {
            self.run_text.clear();
        }
        let Some(cfg) = self.chat.cfg.clone() else {
            self.chat.items.push(Item::Info(llm::setup_help()));
            return;
        };
        if self.chat.busy {
            self.msg = "AI is working — Ctrl-C cancels".into();
            return;
        }
        let mut msgs = self.chat.msgs.clone();
        if msgs.is_empty() {
            let repo = self
                .root
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            msgs.push(
                json!({"role": "system", "content": llm::system_prompt(&repo, &self.branch)}),
            );
        }
        msgs.push(json!({"role": "user", "content": format!("{prompt}{}", self.chat_context())}));
        self.chat.items.push(Item::User(text));
        self.chat.refs.clear();
        self.chat.scroll = 0;
        self.chat.busy = true;
        self.chat.started = Instant::now();
        self.chat.cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        self.chat.rx = Some(rx);
        llm::spawn(
            cfg,
            self.root.clone(),
            self.base(),
            msgs,
            tx,
            self.chat.cancel.clone(),
        );
    }

    pub fn chat_poll(&mut self) {
        let Some(rx) = &self.chat.rx else { return };
        let evs: Vec<Ev> = rx.try_iter().collect();
        for ev in evs {
            match ev {
                Ev::Delta(piece) => match self.chat.items.last_mut() {
                    Some(Item::Assistant(t)) if self.chat.live => t.push_str(&piece),
                    _ => {
                        self.chat.items.push(Item::Assistant(piece));
                        self.chat.live = true;
                    }
                },
                Ev::Text(t) => {
                    self.run_text.push_str(&t);
                    self.run_text.push('\n');
                    self.chat.refs = chat::extract_refs(&t, &self.all);
                    match self.chat.items.last_mut() {
                        Some(Item::Assistant(last)) if self.chat.live => *last = t,
                        _ => self.chat.items.push(Item::Assistant(t)),
                    }
                    self.chat.live = false;
                }
                Ev::Tool(l) => {
                    self.chat.live = false;
                    self.chat.items.push(Item::Tool(l));
                }
                Ev::Done(m) => {
                    self.chat.msgs = m;
                    self.chat.live = false;
                    self.chat.busy = false;
                    self.chat.rx = None;
                    self.finish_fix(true);
                }
                Ev::Err(e) => {
                    self.chat.live = false;
                    self.chat.items.push(Item::Error(e));
                    self.chat.busy = false;
                    self.chat.rx = None;
                    self.finish_fix(false);
                }
            }
        }
    }

    fn open_ref(&mut self, n: usize) {
        let Some((path, line)) = self.chat.refs.get(n).cloned() else {
            return;
        };
        self.filter.clear();
        self.view = View::Files;
        let Some(i) = self.visible_all().iter().position(|&i| self.all[i] == path) else {
            self.view = View::Diff;
            return;
        };
        self.select(i);
        self.scroll = (line as usize).saturating_sub(4);
        self.focus = Focus::Content;
        self.clamp();
    }
}

/// The commit message in an AI answer. Takes a ```commit block (also written as ``` with
/// `commit` on the next line), else the first fenced block, else the answer without
/// `@@@` lines.
fn commit_draft(text: &str) -> Option<String> {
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
    fn commit_draft_reads_the_forms_models_write() {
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
