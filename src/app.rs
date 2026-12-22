use crate::chat::{self, Chat, Item};
use crate::config::{self, AppConfig};
use crate::editor::EditorBuf;
use crate::fmt;
use crate::git::{self, Base, FileDiff, Kind, Seg};
use crate::hl::Highlighter;
use crate::llm::{self, Ev};
use crate::memory::{self, Memory};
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

mod ai;
mod files;
mod mouse;

pub use mouse::Drag;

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

/// Line mode (`V`): pick single lines of one hunk to stage, unstage or discard.
#[derive(Default)]
pub struct LineMode {
    pub on: bool,
    pub hunk: usize,
    pub cursor: usize,
    pub picked: HashSet<usize>,
}

/// The notes list popup (`L`).
#[derive(Default)]
pub struct NotesList {
    pub open: bool,
    pub sel: usize,
    pub top: usize,
    pub picked: HashSet<usize>,
}

/// The commit box (`C`): message being written, staged summary, AI drafting.
#[derive(Default)]
pub struct CommitBox {
    pub open: bool,
    pub input: String,
    pub stat: String,
    pub drafting: bool,
}

/// The commit log picker (`H`).
#[derive(Default)]
pub struct CommitLog {
    pub open: bool,
    pub list: Vec<git::CommitEntry>,
    pub sel: usize,
    pub top: usize,
    pub base: Option<usize>,
}

/// Trust for programs a repository's `.ezcode` asks to run.
#[derive(Default)]
pub struct Trust {
    /// repository program waiting for y / n before it runs; true = save after
    pub ask: Option<(String, bool)>,
    /// "not now" or session-only trust, tied to `cfg.repo_sig`
    skip: Option<u64>,
    session: Option<u64>,
    /// where trust is saved (`None` keeps it for this session only)
    pub path: Option<PathBuf>,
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
    /// outer content pane rect (for scrollbar hit testing)
    pub content_area: Rect,
    /// the notes list or AI edit popup, as last drawn (for clicks)
    pub popup_rect: Rect,
    /// a mouse selection being dragged, or the last one, shown until the next key or click
    pub drag: Option<Drag>,
    /// last left click (col, row, time), to spot a double-click
    pub last_click: Option<(u16, u16, std::time::Instant)>,
    /// the screen as last drawn while a selection is active, to copy text from
    pub screen: Option<ratatui::buffer::Buffer>,
    /// the last text copied by a mouse selection
    pub copied: String,
    /// lines picked by a mouse selection in Files, for AI context: (path, first line index, lines)
    pub picked_lines: Option<(String, usize, Vec<String>)>,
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
    pub memory: Memory,
    shown_memory_notes: Option<Vec<String>>,
    last_check: Instant,
    /// target armed by `confirm_twice`, waiting for the same key again
    /// (any other key, Esc included, disarms it — see `App::key`)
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
    pub notes_list: NotesList,
    /// notes sent to the AI for a fix, while it works
    fixing: Option<Vec<Note>>,
    /// all assistant text of the current AI run, scanned for edits and notes when it ends
    run_text: String,
    /// AI edits waiting for y / n; the first one is shown
    pub proposals: Vec<(Proposal, Option<Note>)>,
    /// what became of each AI edit since the last request, told to the AI with the next one
    pub edit_results: Vec<String>,
    /// the AI's `@@@ PROGRESS` note from an unfinished task, sent with the next request
    pub progress: Option<String>,
    /// a command the AI wants to run, waiting for y / n; the sender answers the AI thread
    pub run_ask: Option<llm::RunAsk>,
    pub proposal_scroll: u16,
    pub proposal_scrollable: bool,
    pub trust: Trust,
    pub commit_box: CommitBox,
    /// active search in the content; while set, N / P move between matches
    pub search: String,
    pub searching: bool,
    pub search_input: String,
    /// applied AI edits, newest last, for `U`: (path, before, after, note it resolved)
    /// (path, text before — None when the AI created the file, text after, note)
    ai_undo: Vec<(String, Option<String>, String, Option<Note>)>,
    pub line: LineMode,
    /// hide whitespace-only changes in Diff view (`git diff -w`)
    pub ignore_ws: bool,
    /// folded hunks in Diff view, keyed by `(path, trimmed_hunk_header)`
    pub folded: HashSet<(String, String)>,
    pub log: CommitLog,
    /// last seen `.git/index` mtime so idle ticks skip `git::all_files`
    index_mtime: Option<SystemTime>,
}

enum Gate {
    Run,
    Ask(String),
    Skip,
}

/// `confirm` target armed by a first Ctrl-C while edits are unsaved
const QUIT: &str = "\u{3}\0quit";

/// Ctrl keys that have a job of their own in normal mode; any other is ignored.
fn ctrl_key(c: char, view: View) -> bool {
    match c {
        'c' | 'd' | 'u' | 'e' | 't' | 'r' => true,
        's' | 'f' | 'z' | 'y' => view == View::Files,
        _ => false,
    }
}

/// Asks in the background whether the endpoint is ezllm, so the first question doesn't
/// wait for the answer.
fn detect_ezllm(ai: &Option<crate::config::AiConfig>) {
    if let Some(ai) = ai.clone() {
        std::thread::spawn(move || crate::ezllm::found(&ai));
    }
}

impl App {
    pub fn new(root: PathBuf) -> Self {
        let cfg = AppConfig::load(&root);
        let ai_cfg = cfg.ai.clone();
        detect_ezllm(&ai_cfg);
        let theme = cfg.theme;
        let viewed = git::load_viewed(&root);
        let saved_notes = notes::load(&root);
        let (saved_memory, raw_chat, state_error) = match memory::load_chat(&root) {
            Ok((memory, raw)) => (memory, raw, None),
            Err(error) => (Memory::default(), None, Some(error)),
        };
        let mut saved_chat = Chat::from_saved(ai_cfg, raw_chat.as_deref());
        if let Some(error) = state_error {
            saved_chat.items.push(chat::Item::Error(format!(
                "could not load AI state: {error}"
            )));
        }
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
            content_area: Rect::default(),
            popup_rect: Rect::default(),
            drag: None,
            screen: None,
            copied: String::new(),
            picked_lines: None,
            last_click: None,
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
            memory: saved_memory,
            shown_memory_notes: None,
            last_check: Instant::now(),
            confirm: None,
            compare: None,
            comparing: false,
            compare_input: String::new(),
            refs: vec![],
            notes: vec![],
            noting: None,
            note_input: String::new(),
            notes_list: NotesList::default(),
            fixing: None,
            run_text: String::new(),
            proposals: vec![],
            edit_results: vec![],
            progress: None,
            run_ask: None,
            proposal_scroll: 0,
            proposal_scrollable: false,
            trust: Trust {
                path: config::trust_file(),
                ..Trust::default()
            },
            commit_box: CommitBox::default(),
            search: String::new(),
            searching: false,
            search_input: String::new(),
            ai_undo: vec![],
            line: LineMode::default(),
            ignore_ws: false,
            folded: HashSet::new(),
            log: CommitLog::default(),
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
            self.line = LineMode::default();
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
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        // only the key that armed `confirm_twice` keeps it armed (Ctrl-C arms as '\u{3}')
        let rearm = match k.code {
            KeyCode::Char('c') if ctrl => self.confirm.as_ref().is_some_and(|(t, _)| t == QUIT),
            KeyCode::Char(c) => self
                .confirm
                .as_ref()
                .is_some_and(|(t, _)| t.strip_prefix(c).is_some_and(|r| r.starts_with('\0'))),
            _ => false,
        };
        if !rearm {
            self.confirm = None;
        }
        // a command the AI asked to run waits for y / n before anything else
        if self.run_ask.is_some() {
            self.run_ask_key(k);
            return;
        }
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
        if self.trust.ask.is_some() {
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
        if self.commit_box.open {
            self.commit_key(k);
            return;
        }
        if self.notes_list.open {
            self.notes_key(k);
            return;
        }
        if self.log.open {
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
        if self.line.on && self.view == View::Diff {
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
            // Ctrl-C stops a running AI answer first, as the thinking line says
            KeyCode::Char('c') if ctrl && self.chat.busy => self.cancel_ai(),
            // Ctrl-C quits at once unless edits are unsaved; then it asks for a second press
            KeyCode::Char('c') if ctrl => {
                if self.is_dirty() && self.confirm.as_ref().is_none_or(|(t, _)| t != QUIT) {
                    self.confirm = Some((QUIT.into(), String::new()));
                    self.msg =
                        "unsaved changes — Ctrl-S to save, Ctrl-C again or Q to quit without saving"
                            .into();
                } else {
                    self.quit = true;
                }
            }
            // a Ctrl key with no job of its own does nothing, never its plain letter's job
            KeyCode::Char(c) if ctrl && !ctrl_key(c, self.view) => {}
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
            KeyCode::Esc if self.chat.open && !self.chat.busy => {
                self.chat.open = false;
                self.chat.typing = false;
            }
            KeyCode::Char('?') => {
                self.help = true;
                self.help_scroll = 0;
                self.popup_rect = Rect::default();
            }
            KeyCode::Char('a') => {
                self.chat.open = true;
                self.chat.typing = true;
            }
            KeyCode::Char('E') => {
                self.chat.open = true;
                self.cycle_effort();
            }
            KeyCode::Char('e') if ctrl => {
                self.chat.open = true;
                self.cycle_effort();
            }
            KeyCode::Char('R') => self.chat_send("/review".into()),
            KeyCode::Char('e') if self.view == View::Diff || self.view == View::Files => {
                self.chat_send("/explain".into())
            }
            KeyCode::Char(c @ '1'..='9') if self.chat.open && !self.chat.refs.is_empty() => {
                self.open_ref(c as usize - '1' as usize)
            }
            KeyCode::Esc if self.chat.busy => self.cancel_ai(),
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
            KeyCode::Char('t') if ctrl => self.toggle_theme(),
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
            KeyCode::Char('r') if ctrl => {
                let old_theme = self.theme;
                let prev_cfg_theme = self.cfg.theme;
                let cur_effort = self
                    .chat
                    .cfg
                    .as_ref()
                    .and_then(|c| c.reasoning_effort.clone());
                let prev_cfg_effort = self
                    .cfg
                    .ai
                    .as_ref()
                    .and_then(|c| c.reasoning_effort.clone());
                self.cfg = AppConfig::load(&self.root);
                if self.theme == prev_cfg_theme {
                    self.theme = self.cfg.theme;
                }
                let mut next_ai = self.cfg.ai.clone();
                if let Some(ai) = &mut next_ai
                    && ai.reasoning_effort == prev_cfg_effort
                {
                    ai.reasoning_effort = cur_effort;
                }
                detect_ezllm(&next_ai);
                self.chat.cfg = next_ai;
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
                    self.line = LineMode::default();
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
                self.notes_list.open = true;
                self.notes_list.sel = self.notes_list.sel.min(self.notes.len().saturating_sub(1));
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
                let action = format!("discard unsaved edits in {path}");
                if self.confirm_twice('x', (&path, "\0unsaved"), &action) {
                    if let Some(o) = &mut self.open {
                        o.buf.dirty = false;
                    }
                    self.load_open(true);
                    self.msg = format!("discarded unsaved edits in {path}");
                }
            }
            KeyCode::Char(']') => self.select_delta(1),
            KeyCode::Char('[') => self.select_delta(-1),
            KeyCode::Char('}') if self.view == View::Diff => self.jump_unreviewed(true),
            KeyCode::Char('{') if self.view == View::Diff => self.jump_unreviewed(false),
            KeyCode::Char('N') if !self.search.is_empty() => self.jump_match(true, false),
            KeyCode::Char('P') if !self.search.is_empty() => self.jump_match(false, false),
            KeyCode::Char('n') => self.jump_change(true),
            KeyCode::Char('p') => self.jump_change(false),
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

    pub fn totals(&self) -> (usize, usize, usize) {
        let a = self.files.iter().map(|f| f.adds).sum();
        let d = self.files.iter().map(|f| f.dels).sum();
        let v = self.files.iter().filter(|f| self.is_viewed(f)).count();
        (a, d, v)
    }

    pub fn paste(&mut self, s: &str) {
        if self.help
            || self.trust.ask.is_some()
            || self.run_ask.is_some()
            || !self.proposals.is_empty()
        {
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
        } else if self.commit_box.open {
            self.commit_box
                .input
                .push_str(&s.replace("\r\n", "\n").replace('\r', "\n"));
        } else if self.notes_list.open || self.log.open {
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
}
