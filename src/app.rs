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
    /// true while the left mouse button is still held down
    pub active: bool,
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
        let cell = |c: u16, r: u16| buf.cell((c, r)).map_or(" ", |x| x.symbol());
        let step_of = |sym: &str| {
            sym.chars()
                .map(crate::editor::char_display_width)
                .sum::<usize>()
                .max(1) as u16
        };
        let right = self.area.x + self.area.width;
        let mut out: Vec<String> = vec![];
        for (r, c0, c1) in self.rows() {
            let mut whole = String::new();
            let mut wc = self.area.x;
            while wc < right {
                let sym = cell(wc, r);
                whole.push_str(sym);
                wc += step_of(sym);
            }
            let start = if self.gutter > 0 && is_gutter(&whole, self.gutter) {
                c0.max(self.area.x + self.gutter)
            } else {
                c0
            };
            let mut line = String::new();
            let mut c = start;
            while c <= c1 {
                let sym = cell(c, r);
                line.push_str(sym);
                c += step_of(sym);
            }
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
    hl_states: Vec<crate::hl::LineState>,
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
    pub notes_top: usize,
    pub notes_picked: HashSet<usize>,
    /// notes sent to the AI for a fix, while it works
    fixing: Option<Vec<Note>>,
    /// all assistant text of the current AI run, scanned for edits and notes when it ends
    run_text: String,
    /// AI edits waiting for y / n; the first one is shown
    pub proposals: Vec<(Proposal, Option<Note>)>,
    pub proposal_scroll: u16,
    pub proposal_scrollable: bool,
    /// repository program waiting for y / n before it runs; true = save after
    pub trust_ask: Option<(String, bool)>,
    /// "not now" or session-only trust, tied to `cfg.repo_sig`
    trust_skip: Option<u64>,
    trust_session: Option<u64>,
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
    /// hide whitespace-only changes in Diff view (`git diff -w`)
    pub ignore_ws: bool,
    /// folded hunks in Diff view, keyed by `(path, trimmed_hunk_header)`
    pub folded: HashSet<(String, String)>,
    /// interactive commit log picker (`H`)
    pub commits_open: bool,
    pub commits: Vec<git::CommitEntry>,
    pub commits_sel: usize,
    pub commits_top: usize,
    pub commits_base: Option<usize>,
    /// last seen `.git/index` mtime so idle ticks skip `git::all_files`
    index_mtime: Option<SystemTime>,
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
        let saved_chat = Chat::load(&root, ai_cfg);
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
            chat: saved_chat,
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
            notes_top: 0,
            notes_picked: HashSet::new(),
            fixing: None,
            run_text: String::new(),
            proposals: vec![],
            proposal_scroll: 0,
            proposal_scrollable: false,
            trust_ask: None,
            trust_skip: None,
            trust_session: None,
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
            ignore_ws: false,
            folded: HashSet::new(),
            commits_open: false,
            commits: vec![],
            commits_sel: 0,
            commits_top: 0,
            commits_base: None,
            index_mtime: None,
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

    pub fn visible_diff(&self) -> Vec<usize> {
        let q = search::SearchQuery::new_case_insensitive(&self.filter);
        (0..self.files.len())
            .filter(|&i| q.as_ref().is_none_or(|sq| sq.matches(&self.files[i].path)))
            .collect()
    }

    pub fn visible_all(&self) -> Vec<usize> {
        let q = search::SearchQuery::new_case_insensitive(&self.filter);
        (0..self.all.len())
            .filter(|&i| q.as_ref().is_none_or(|sq| sq.matches(&self.all[i])))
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
        let prev = (!force).then_some(self.fp);
        let base = self.base();
        let diff_update = git::load_if_changed(&self.root, &base, self.ignore_ws, prev);
        let idx_mtime = git::git_dir_file(&self.root, "index")
            .and_then(|p| std::fs::metadata(p).ok())
            .and_then(|m| m.modified().ok());
        let need_all = force
            || diff_update.is_some()
            || self.all.is_empty()
            || idx_mtime != self.index_mtime
            || (self.view == View::Files && !base.has_untracked());
        let new_all = need_all.then(|| git::all_files(&self.root));
        if !force && diff_update.is_none() && new_all.as_ref().is_none_or(|a| *a == self.all) {
            self.index_mtime = idx_mtime;
            return;
        }
        let keep = self.cur_diff().map(|f| (f.path.clone(), f.hash));
        if let Some((mut files, fp)) = diff_update {
            let prev_files = std::mem::take(&mut self.files);
            self.hl.diff_reuse(&mut files, prev_files, self.theme);
            self.files = files;
            self.fp = fp;
        }
        if let Some(all) = new_all {
            self.all = all;
            self.index_mtime = idx_mtime;
        }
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
            if self.is_hunk_folded(&f.path, &h.header) {
                continue;
            }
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

    fn highlight_buf(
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

    fn rehighlight_open(&mut self) {
        let Some(o) = &self.open else { return };
        let (hl, states) = self.highlight_buf(&o.path, &o.buf, o.binary);
        if let Some(o) = &mut self.open {
            o.lines = hl;
            o.hl_states = states;
        }
    }

    fn rehighlight_open_from(&mut self, from_row: usize) {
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
    fn guard_dirty_switch(&mut self, target_path: Option<&str>) -> bool {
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

    fn diff_chunks_for(&self, path: &str) -> (HashSet<u32>, Vec<usize>) {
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
        (changed, chunks)
    }

    fn load_open(&mut self, keep_scroll: bool) {
        let Some(path) = self.cur_path() else {
            if !self.is_dirty() {
                self.open = None;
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
        let n = self.list_len();
        let i = i.min(n.saturating_sub(1));
        if self.view == View::Files {
            let v = self.visible_all();
            let target = v.get(i).map(|&idx| self.all[idx].clone());
            if self.guard_dirty_switch(target.as_deref()) {
                if let Some(dirty) = self.open.as_ref().map(|o| o.path.clone())
                    && let Some(pos) = v.iter().position(|&idx| self.all[idx] == dirty)
                {
                    self.sel_files = pos;
                }
                return;
            }
        }
        self.editing = false;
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
            None if forward => self.msg = "last change in file — ] for next file".into(),
            None => self.msg = "first change".into(),
        }
        self.clamp();
    }

    fn jump_unreviewed(&mut self, forward: bool) {
        let vis = self.visible_diff();
        if vis.is_empty() {
            self.msg = "no changed files".into();
            return;
        }
        let n = vis.len();
        let rem = vis
            .iter()
            .filter(|&&i| !self.is_viewed(&self.files[i]))
            .count();
        if rem == 0 {
            self.msg = format!("all {n} file(s) reviewed");
            return;
        }
        let cur = self.sel_diff.min(n - 1);
        let mut found = None;
        for step in 1..=n {
            let pos = if forward {
                (cur + step) % n
            } else {
                (cur + n - (step % n)) % n
            };
            if !self.is_viewed(&self.files[vis[pos]]) {
                let wrapped = if step == n {
                    false
                } else if forward {
                    pos <= cur
                } else {
                    pos >= cur
                };
                found = Some((pos, wrapped));
                break;
            }
        }
        if let Some((pos, wrapped)) = found {
            self.select(pos);
            let path = self.files[vis[pos]].path.clone();
            let wrap_note = if wrapped { " · wrapped" } else { "" };
            self.msg = format!("unreviewed: {path} ({rem} left{wrap_note})");
        }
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
        let at = self.scroll.min(self.rows.len().saturating_sub(1));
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

    fn toggle_viewed(&mut self) {
        let Some(f) = self.cur_diff() else { return };
        let (p, h) = (f.path.clone(), f.hash);
        if self.viewed.get(&p) == Some(&h) {
            self.viewed.remove(&p);
        } else {
            self.viewed.insert(p, h);
            // advance to the next file that is not yet viewed (wrapping if needed)
            let vis = self.visible_diff();
            let next = (self.sel_diff + 1..vis.len())
                .chain(0..self.sel_diff)
                .find(|&k| !self.is_viewed(&self.files[vis[k]]));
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
                self.all = git::all_files(&self.root);
                let target = if self.is_dirty() {
                    self.open.as_ref().map(|o| o.path.clone())
                } else {
                    self.cur_diff().map(|f| f.path.clone())
                };
                if let Some(p) = target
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
        if !matches!(k.code, KeyCode::Char('x' | 'X')) {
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
        if self.commits_open {
            self.commits_key(k);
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
                KeyCode::Char('u') if ctrl => self.filter.clear(),
                KeyCode::Char('w') if ctrl => {
                    let t = self.filter.trim_end().len();
                    let cut = self.filter[..t].rfind(' ').map_or(0, |i| i + 1);
                    self.filter.truncate(cut);
                }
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
            KeyCode::Char('z') if ctrl && self.view == View::Files => {
                if let Some(o) = &mut self.open
                    && o.buf.undo()
                {
                    self.rehighlight_open();
                    self.ensure_cursor_visible();
                }
            }
            KeyCode::Char('y') if ctrl && self.view == View::Files => {
                if let Some(o) = &mut self.open
                    && o.buf.redo()
                {
                    self.rehighlight_open();
                    self.ensure_cursor_visible();
                }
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
                if self.view == View::Files && self.guard_dirty_switch(None) {
                    return;
                }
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
                let old_theme = self.theme;
                let prev_cfg_theme = self.cfg.theme;
                self.cfg = AppConfig::load(&self.root);
                if self.theme == prev_cfg_theme {
                    self.theme = self.cfg.theme;
                }
                self.chat.cfg = self.cfg.ai.clone();
                self.reload(true);
                if self.theme != old_theme {
                    self.hl.diff(&mut self.files, self.theme);
                    self.rehighlight_open();
                }
                self.msg = "refreshed".into();
            }
            KeyCode::Char('v') if self.view == View::Diff => self.toggle_viewed(),
            KeyCode::Char('w') if self.view == View::Diff && !ctrl => {
                self.ignore_ws = !self.ignore_ws;
                if self.ignore_ws {
                    self.line_mode = false;
                    self.line_picked.clear();
                }
                self.reload(true);
                self.msg = if self.ignore_ws {
                    "ignoring whitespace (-w)".into()
                } else {
                    "showing whitespace".into()
                };
            }
            KeyCode::Char('z') if self.view == View::Diff && !ctrl => self.toggle_fold_hunk(),
            KeyCode::Char('Z') if self.view == View::Diff => self.toggle_fold_all(),
            KeyCode::Char('H') => self.open_commits(),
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
            KeyCode::Char('Y') if self.view == View::Diff => self.file_stage_or_unstage(),
            KeyCode::Char('X') if self.view == View::Diff => self.file_discard(),
            KeyCode::Char('x') if self.view == View::Files && !ctrl && self.is_dirty() => {
                let path = self
                    .open
                    .as_ref()
                    .map(|o| o.path.clone())
                    .unwrap_or_default();
                let key = (path.clone(), String::new());
                if self.confirm.as_ref() == Some(&key) {
                    self.confirm = None;
                    if let Some(o) = &mut self.open {
                        o.buf.dirty = false;
                    }
                    self.load_open(true);
                    self.msg = format!("discarded unsaved edits in {path}");
                } else {
                    self.confirm = Some(key);
                    self.msg = format!("press x again to discard unsaved edits in {path}");
                }
            }
            KeyCode::Char(']') | KeyCode::Char('J') => self.select_delta(1),
            KeyCode::Char('[') | KeyCode::Char('K') => self.select_delta(-1),
            KeyCode::Char('}') if self.view == View::Diff => self.jump_unreviewed(true),
            KeyCode::Char('{') if self.view == View::Diff => self.jump_unreviewed(false),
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
                        active: true,
                    });
                }
                false
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if let Some(d) = &mut self.drag
                    && d.area.width > 0
                    && d.area.height > 0
                {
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
                    (Some(mut d), Some(buf)) if d.from != d.to => {
                        let text = d.text(buf);
                        let lines = text.lines().count();
                        crate::notes::copy(&text);
                        self.msg = format!(
                            "copied {lines} line{} to the clipboard",
                            if lines == 1 { "" } else { "s" }
                        );
                        self.copied = text;
                        d.active = false;
                        self.drag = Some(d);
                        self.screen = None;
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
        use ratatui::crossterm::event::MouseButton;
        let down = matches!(m.kind, MouseEventKind::Down(MouseButton::Left));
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
            match wheel {
                1 => self.proposal_scroll = self.proposal_scroll.saturating_add(3),
                -1 => self.proposal_scroll = self.proposal_scroll.saturating_sub(3),
                // the hint row " y apply · n skip · Esc stop" is the last line inside the border
                _ if down && in_popup && m.row + 2 == pr.y + pr.height => {
                    let col = m.column - pr.x;
                    let key = if self.proposal_scrollable {
                        match col {
                            14..=22 => Some('y'),
                            23..=31 => Some('n'),
                            _ => None,
                        }
                    } else {
                        match col {
                            1..=9 => Some('y'),
                            10..=18 => Some('n'),
                            _ => None,
                        }
                    };
                    if let Some(c) = key {
                        self.proposal_key(KeyCode::Char(c).into());
                    }
                }
                _ => {}
            }
            return;
        }
        if self.notes_open {
            let n = self.notes.len();
            match wheel {
                1 => self.notes_key(KeyCode::Down.into()),
                -1 => self.notes_key(KeyCode::Up.into()),
                _ if down && in_popup && n > 0 => {
                    let row_in_body = (m.row - pr.y - 1) as usize;
                    let body_rows = pr.height.saturating_sub(4) as usize;
                    if row_in_body < body_rows {
                        let i = self.notes_top + row_in_body;
                        if i < n {
                            self.notes_sel = i;
                            // the [ ] box picks; the rest of the row just selects
                            if (1..5).contains(&(m.column - pr.x)) {
                                self.notes_key(KeyCode::Char(' ').into());
                                self.notes_sel = i;
                            }
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        if self.commits_open {
            let n = self.commits.len();
            match wheel {
                1 => self.commits_key(KeyCode::Down.into()),
                -1 => self.commits_key(KeyCode::Up.into()),
                _ if down && in_popup && n > 0 => {
                    let row_in_body = (m.row - pr.y - 1) as usize;
                    let body_rows = pr.height.saturating_sub(4) as usize;
                    if row_in_body < body_rows {
                        let i = self.commits_top + row_in_body;
                        if i < n {
                            if (1..5).contains(&(m.column - pr.x)) {
                                self.commits_sel = i;
                                self.commits_key(KeyCode::Char(' ').into());
                            } else if self.commits_sel == i {
                                self.commits_key(KeyCode::Enter.into());
                            } else {
                                self.commits_sel = i;
                            }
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
            MouseEventKind::Down(MouseButton::Left) if in_chat => {
                if m.row == self.chat.input_row {
                    self.chat.typing = true;
                } else if let Some(&(_, i)) =
                    self.chat.ref_rows.iter().find(|(row, _)| *row == m.row)
                {
                    self.chat.typing = false;
                    self.open_ref(i);
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                self.chat.typing = false;
                if m.column > r.x
                    && m.column + 1 < r.x + r.width
                    && m.row > r.y
                    && m.row + 1 < r.y + r.height
                {
                    let i = self.list_state.offset() + (m.row - r.y - 1) as usize;
                    if i < self.list_len() {
                        self.select(i);
                        self.focus = Focus::List;
                    }
                } else {
                    let cr = self.content_rect;
                    if m.column >= cr.x
                        && m.column < cr.x + cr.width
                        && m.row >= cr.y
                        && m.row < cr.y + cr.height
                    {
                        self.focus = Focus::Content;
                        if self.view == View::Files {
                            let target_row = self.scroll + (m.row - cr.y) as usize;
                            let vis_col =
                                (m.column - cr.x).saturating_sub(8) as usize + self.hscroll;
                            if let Some(o) = &mut self.open
                                && !o.binary
                            {
                                o.buf.row = target_row.min(o.buf.lines.len().saturating_sub(1));
                                o.buf.col = o.buf.char_col_from_visual(o.buf.row, vis_col);
                            }
                        } else if self.line_mode {
                            let target_row = self.scroll + (m.row - cr.y) as usize;
                            if let Some(Row::Line(h, l)) = self.rows.get(target_row)
                                && *h == self.line_hunk
                                && self
                                    .cur_diff()
                                    .is_some_and(|fd| fd.hunks[*h].lines[*l].kind != Kind::Ctx)
                            {
                                self.line_cursor = target_row;
                            }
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
        if self.help || self.trust_ask.is_some() || !self.proposals.is_empty() {
            return;
        }
        let one_line = || s.trim_matches(['\r', '\n']).replace(['\r', '\n'], " ");
        if self.chat.typing {
            self.chat.input.push_str(&one_line());
        } else if self.editing {
            if let Some(o) = &mut self.open {
                let r = o.buf.row;
                o.buf.insert_str(s);
                self.rehighlight_open_from(r);
            }
            self.ensure_cursor_visible();
        } else if self.committing {
            self.commit_input
                .push_str(&s.replace("\r\n", "\n").replace('\r', "\n"));
        } else if self.notes_open || self.commits_open {
            // read-only list popup
        } else if self.noting.is_some() {
            self.note_input.push_str(&one_line());
        } else if self.searching {
            self.search_input.push_str(&one_line());
        } else if self.comparing {
            self.compare_input.push_str(one_line().trim());
        } else if self.filtering {
            self.filter.push_str(&one_line());
            self.select(0);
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
        let hidden =
            |p: &str, old: Option<&str>| tools::is_hidden_from_ai(&self.root, p, old, allow);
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
                if hidden(&f.path, f.old_path.as_deref()) {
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
                    if hidden(&o.path, None) {
                        s.push_str(&format!(
                            "User is reading {} (contents hidden: looks like a secret)\n",
                            o.path
                        ));
                        return s;
                    }
                    let end = (self.scroll + self.view_h).min(o.buf.lines.len());
                    s.push_str(&format!(
                        "User is reading {} lines {}-{}:\n",
                        o.path,
                        (self.scroll + 1).min(end.max(1)),
                        end
                    ));
                    for (i, line) in o.buf.lines.iter().enumerate().take(end).skip(self.scroll) {
                        s.push_str(&format!("{:>5}| {}\n", i + 1, git::clean(line)));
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
                chat::clear_saved(&self.root);
                self.msg = "chat cleared".into();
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
        let repo = self
            .root
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let sys = llm::system_prompt(&repo, &self.branch, cfg.max_steps);
        if msgs.is_empty() {
            msgs.push(json!({"role": "system", "content": sys}));
        } else if msgs[0].get("role").and_then(|r| r.as_str()) == Some("system") {
            msgs[0]["content"] = json!(sys);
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
                    chat::save(&self.root, &self.chat);
                    self.finish_fix(true);
                }
                Ev::Err(e) => {
                    self.chat.live = false;
                    self.chat.items.push(Item::Error(e));
                    self.chat.busy = false;
                    self.chat.rx = None;
                    chat::save(&self.root, &self.chat);
                    self.finish_fix(false);
                }
            }
        }
    }

    fn open_ref(&mut self, n: usize) {
        let Some((path, line)) = self.chat.refs.get(n).cloned() else {
            return;
        };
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
        self.scroll = (line as usize).saturating_sub(4);
        self.focus = Focus::Content;
        self.clamp();
    }
}
