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

mod commit;
mod compare;
mod hunks;
mod review;
mod search;
mod trust;

/// A mouse text selection inside one pane, from where the drag began to where it is now.
#[derive(Clone, Copy, PartialEq)]
pub struct Drag {
    pub area: Rect,
    pub from: (u16, u16),
    pub to: (u16, u16),
    /// cells of line-number gutter to leave out on code rows (0 for none)
    pub gutter: u16,
}

impl Drag {
    /// (row, first col, last col) for each selected row, in reading order
    pub fn rows(&self) -> Vec<(u16, u16, u16)> {
        let (a, b) = if (self.from.1, self.from.0) <= (self.to.1, self.to.0) {
            (self.from, self.to)
        } else {
            (self.to, self.from)
        };
        let right = self.area.x + self.area.width.saturating_sub(1);
        (a.1..=b.1)
            .map(|r| {
                let c0 = if r == a.1 { a.0 } else { self.area.x };
                let c1 = if r == b.1 { b.0 } else { right };
                (r, c0, c1)
            })
            .collect()
    }

    /// the selected text, without trailing spaces or the gutter of code rows
    pub fn text(&self, buf: &ratatui::buffer::Buffer) -> String {
        let cell = |c: u16, r: u16| buf.cell((c, r)).map_or(" ", |x| x.symbol()).to_string();
        let right = self.area.x + self.area.width;
        let mut out: Vec<String> = vec![];
        for (r, c0, c1) in self.rows() {
            let whole: String = (self.area.x..right).map(|c| cell(c, r)).collect();
            let start = if self.gutter > 0 && is_gutter(&whole, self.gutter) {
                c0.max(self.area.x + self.gutter)
            } else {
                c0
            };
            let line: String = (start..=c1.max(start))
                .filter(|&c| c <= c1)
                .map(|c| cell(c, r))
                .collect();
            out.push(line.trim_end().to_string());
        }
        out.join("\n")
    }
}

/// a row that starts with line numbers: `▎  12    13 + ` (diff, 14 wide, the first cell may
/// hold the hunk mark) or `   12 ▎ ` (file, 8 wide)
fn is_gutter(row: &str, gutter: u16) -> bool {
    let c: Vec<char> = row.chars().collect();
    let nums = |r: std::ops::Range<usize>| {
        r.clone()
            .all(|i| c.get(i).is_some_and(|x| x.is_ascii_digit() || *x == ' '))
    };
    match gutter {
        14 => {
            nums(1..11)
                && c.get(12).is_some_and(|x| "+- ".contains(*x))
                && c[1..11].iter().any(char::is_ascii_digit)
        }
        8 => nums(0..6) && c[..6].iter().any(char::is_ascii_digit),
        _ => false,
    }
}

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
    /// the notes list or AI edit popup, as last drawn (for clicks)
    pub popup_rect: Rect,
    /// a mouse selection being dragged, or the last one, shown until the next key or click
    pub drag: Option<Drag>,
    /// the screen as last drawn while a selection is active, to copy text from
    pub screen: Option<ratatui::buffer::Buffer>,
    /// the last text copied by a mouse selection
    pub copied: String,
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
    pub help_scroll: u16,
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
            popup_rect: Rect::default(),
            drag: None,
            screen: None,
            copied: String::new(),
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
            help_scroll: 0,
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
        self.drag = None;
        self.screen = None;
        if k.code != KeyCode::Char('x') {
            self.confirm = None;
        }
        if k.code != KeyCode::Char('M') {
            self.export_armed = false;
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if self.help {
            // j / k scroll a help window taller than the screen; any other key closes it
            match k.code {
                KeyCode::Char('j') | KeyCode::Down => self.help_scroll += 1,
                KeyCode::Char('k') | KeyCode::Up => {
                    self.help_scroll = self.help_scroll.saturating_sub(1)
                }
                KeyCode::PageDown | KeyCode::Char(' ') => self.help_scroll += 10,
                KeyCode::PageUp => self.help_scroll = self.help_scroll.saturating_sub(10),
                _ => self.help = false,
            }
            return;
        }
        if self.trust_ask.is_some() {
            self.trust_key(k);
            return;
        }
        // the y / n edit popup sits on top, so it gets keys before the chat input
        if !self.proposals.is_empty() {
            self.proposal_key(k);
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
            KeyCode::Char('?') => {
                self.help = true;
                self.help_scroll = 0;
            }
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

    /// Drag to select text in the content or the AI answer; letting go copies it.
    /// Returns true when the event was part of a drag and needs nothing else.
    fn mouse_select(&mut self, m: MouseEvent) -> bool {
        use ratatui::crossterm::event::MouseButton;
        let inside = |r: Rect| {
            m.column >= r.x && m.column < r.x + r.width && m.row >= r.y && m.row < r.y + r.height
        };
        let c = self.chat.rect;
        // the answer log: inside the border, above the input separator
        let log = Rect::new(
            c.x + 1,
            c.y + 1,
            c.width.saturating_sub(2),
            self.chat.input_row.saturating_sub(c.y + 2),
        );
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.screen = None;
                self.drag = None;
                let gutter = match self.view {
                    View::Files => 8,
                    View::Diff if !self.split => 14,
                    View::Diff => 0,
                };
                let area = if self.chat.open && inside(log) {
                    Some((log, 0))
                } else if inside(self.content_rect) {
                    Some((self.content_rect, gutter))
                } else {
                    None
                };
                if let Some((area, gutter)) = area {
                    let at = (m.column, m.row);
                    self.drag = Some(Drag {
                        area,
                        from: at,
                        to: at,
                        gutter,
                    });
                }
                false
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if let Some(d) = &mut self.drag {
                    let a = d.area;
                    d.to = (
                        m.column.clamp(a.x, a.x + a.width.saturating_sub(1)),
                        m.row.clamp(a.y, a.y + a.height.saturating_sub(1)),
                    );
                }
                true
            }
            MouseEventKind::Up(MouseButton::Left) => {
                match (self.drag, &self.screen) {
                    (Some(d), Some(buf)) if d.from != d.to => {
                        let text = d.text(buf);
                        let lines = text.lines().count();
                        crate::notes::copy(&text);
                        self.msg = format!(
                            "copied {lines} line{} to the clipboard",
                            if lines == 1 { "" } else { "s" }
                        );
                        self.copied = text;
                    }
                    _ => {
                        self.drag = None;
                        self.screen = None;
                    }
                }
                true
            }
            _ => false,
        }
    }

    pub fn mouse(&mut self, m: MouseEvent) {
        let down = matches!(m.kind, MouseEventKind::Down(_));
        let wheel = match m.kind {
            MouseEventKind::ScrollDown => 1,
            MouseEventKind::ScrollUp => -1,
            _ => 0,
        };
        if self.help {
            match wheel {
                1 => self.help_scroll += 3,
                -1 => self.help_scroll = self.help_scroll.saturating_sub(3),
                _ if down => self.help = false,
                _ => {}
            }
            return;
        }
        // a stray click must never commit or run a formatter
        if self.committing || self.trust_ask.is_some() {
            return;
        }
        let pr = self.popup_rect;
        let in_popup = m.column >= pr.x
            && m.column < pr.x + pr.width
            && m.row > pr.y
            && m.row + 1 < pr.y + pr.height;
        if !self.proposals.is_empty() {
            // the hint row " y apply · n skip · Esc stop" is the last line inside the border
            if down && in_popup && m.row + 2 == pr.y + pr.height {
                let key = match m.column - pr.x {
                    1..=9 => Some('y'),
                    10..=18 => Some('n'),
                    _ => None,
                };
                if let Some(c) = key {
                    self.proposal_key(KeyCode::Char(c).into());
                }
            }
            return;
        }
        if self.notes_open {
            let n = self.notes.len();
            match wheel {
                1 => self.notes_key(KeyCode::Down.into()),
                -1 => self.notes_key(KeyCode::Up.into()),
                _ if down && in_popup && n > 0 => {
                    let i = (m.row - pr.y - 1) as usize;
                    if i < n {
                        self.notes_sel = i;
                        // the [ ] box picks; the rest of the row just selects
                        if (1..5).contains(&(m.column - pr.x)) {
                            self.notes_key(KeyCode::Char(' ').into());
                            self.notes_sel = i;
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        if self.mouse_select(m) {
            return;
        }
        let r = self.list_rect;
        let in_list =
            m.column >= r.x && m.column < r.x + r.width && m.row >= r.y && m.row < r.y + r.height;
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
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp if in_list => {
                self.select_delta(wheel)
            }
            MouseEventKind::ScrollDown => self.scroll_by(3),
            MouseEventKind::ScrollUp => self.scroll_by(-3),
            MouseEventKind::Down(_) if in_chat => {
                if m.row == self.chat.input_row {
                    self.chat.typing = true;
                } else if let Some(&(_, i)) =
                    self.chat.ref_rows.iter().find(|(row, _)| *row == m.row)
                {
                    self.chat.typing = false;
                    self.open_ref(i);
                }
            }
            MouseEventKind::Down(_) => {
                self.chat.typing = false;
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
                if self.chat.busy && self.chat.input.trim().is_empty() {
                    self.chat.wrap.store(true, Ordering::Relaxed);
                    self.msg = "the AI will answer with what it has after this step".into();
                } else if self.chat.busy {
                    self.msg = "AI is working — Enter on an empty line makes it answer now".into();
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
            "/review" => llm::REVIEW_PROMPT.to_string(),
            "/explain" => "Explain what the change I'm looking at does and why it likely was made, then point out anything suspicious. Keep it short.".to_string(),
            "/summary" => "Summarize all current changes in plain words: what was done, grouped by intent, and which files matter most.".to_string(),
            _ => text.clone(),
        };
        // tool-round budgets by task; ai_max_steps is the ceiling
        let steps = match text.as_str() {
            "/review" => usize::MAX,
            "/explain" | "/summary" => 12,
            _ => 16,
        };
        let fast = matches!(text.as_str(), "/explain" | "/summary");
        self.chat_request(text, prompt, steps, fast);
    }

    /// Send `prompt` to the AI; the chat shows `text` as the user's message.
    /// `fast` uses `model_fast` when it is set, for light tasks.
    fn chat_request(&mut self, text: String, prompt: String, steps: usize, fast: bool) {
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
                json!({"role": "system", "content": llm::system_prompt(&repo, &self.branch, cfg.max_steps)}),
            );
        }
        let budget = steps.min(cfg.max_steps).max(1);
        let ask = format!(
            "{prompt}\n\n(Budget for this request: {budget} rounds of tool calls.){}",
            self.chat_context()
        );
        msgs.push(json!({"role": "user", "content": ask}));
        let mut cfg = cfg;
        cfg.max_steps = budget;
        if fast && let Some(m) = cfg.model_fast.clone() {
            cfg.model = m;
        }
        llm::compact(&mut msgs);
        self.chat.items.push(Item::User(text));
        self.chat.refs.clear();
        self.chat.scroll = 0;
        self.chat.busy = true;
        self.chat.started = Instant::now();
        self.chat.cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.chat.wrap = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        self.chat.rx = Some(rx);
        llm::spawn(
            cfg,
            self.root.clone(),
            self.base(),
            msgs,
            tx,
            self.chat.cancel.clone(),
            self.chat.wrap.clone(),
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
                Ev::Stats(s) => self.chat.items.push(Item::Info(s)),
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
