//! Mouse: clicks, scrolling and drag-to-copy selections.

use super::*;

/// A mouse text selection inside one pane, from where the drag began to where it is now.
#[derive(Clone, Copy, PartialEq)]
pub struct Drag {
    pub area: Rect,
    pub from: (u16, u16),
    pub to: (u16, u16),
    /// true while the left mouse button is still held down
    pub active: bool,
    /// scrollbar drag offset (click row minus thumb top)
    pub sb_grab: u16,
    /// true if this drag is a scrollbar drag (not a text selection)
    pub scrollbar: bool,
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

/// A code row that starts with line-number cells. The first diff cell may hold the hunk mark.
fn is_gutter(row: &str, gutter: u16) -> bool {
    let c: Vec<char> = row.chars().collect();
    let nums = |r: std::ops::Range<usize>| {
        r.clone()
            .all(|i| c.get(i).is_some_and(|x| x.is_ascii_digit() || *x == ' '))
    };
    match gutter {
        16 => {
            nums(1..14)
                && c.get(14).is_some_and(|x| "+- ".contains(*x))
                && c[1..14].iter().any(char::is_ascii_digit)
        }
        8 => nums(0..6) && c[..6].iter().any(char::is_ascii_digit),
        _ => false,
    }
}

impl App {
    /// Drag to select text in the content or the AI answer; letting go copies it.
    /// Returns true when the event was part of a drag and needs nothing else.
    pub(super) fn mouse_select(&mut self, m: MouseEvent) -> bool {
        // scrollbar drag takes priority over text selection
        if self.drag.as_ref().is_some_and(|d| d.scrollbar) {
            match m.kind {
                MouseEventKind::Drag(MouseButton::Left) => {
                    let a = self.content_area;
                    let h = self.view_h.max(1);
                    let total = self.content_len().max(h);
                    let thumb_h = ((h * h) / total).max(1);
                    let track = h - thumb_h;
                    let grab = self.drag.as_ref().map_or(0, |d| d.sb_grab);
                    let row = (m.row.saturating_sub(a.y + 1)).saturating_sub(grab);
                    if track > 0 && total > 1 {
                        let scroll = (row as usize) * (total - 1) / track;
                        self.scroll_by(scroll as isize - self.scroll as isize);
                    }
                    return true;
                }
                MouseEventKind::Up(MouseButton::Left) => {
                    self.drag = None;
                    self.screen = None;
                    return true;
                }
                // a missed mouse-up: drop the scrollbar drag and handle the event normally
                _ => {
                    self.drag = None;
                    self.screen = None;
                }
            }
        }
        use ratatui::crossterm::event::MouseButton;
        let inside = |r: Rect| {
            m.column >= r.x && m.column < r.x + r.width && m.row >= r.y && m.row < r.y + r.height
        };
        let c = self.chat.rect;
        // the answer log: inside the border, above the slash menu or input separator
        let log_bottom = self
            .chat
            .slash_rows
            .first()
            .map_or(self.chat.input_row.saturating_sub(1), |(r, _)| {
                r.saturating_sub(1)
            });
        let log = Rect::new(
            c.x + 1,
            c.y + 1,
            c.width.saturating_sub(2),
            log_bottom.saturating_sub(c.y + 1),
        );
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.screen = None;
                self.drag = None;
                // scrollbar hit: right border column of the content pane
                if !self.content_area.is_empty()
                    && m.column == self.content_area.x + self.content_area.width - 1
                    && m.row > self.content_area.y
                    && m.row < self.content_area.y + self.content_area.height - 1
                {
                    let h = self.view_h.max(1);
                    let total = self.content_len().max(h);
                    if total > h {
                        let thumb_h = ((h * h) / total).max(1);
                        let track = h - thumb_h;
                        let thumb_y = if track == 0 {
                            0
                        } else {
                            self.scroll.min(total - 1) * track / (total - 1)
                        };
                        let click_row = (m.row - (self.content_area.y + 1)) as usize;
                        let sb_grab = click_row.saturating_sub(thumb_y) as u16;
                        let grab = if click_row < thumb_y {
                            0
                        } else if click_row >= thumb_y + thumb_h {
                            thumb_h as u16 / 2
                        } else {
                            sb_grab
                        };
                        self.drag = Some(Drag {
                            area: self.content_area,
                            from: (m.column, m.row),
                            to: (m.column, m.row),
                            gutter: 0,
                            active: true,
                            sb_grab: grab,
                            scrollbar: true,
                        });
                        self.focus = Focus::Content;
                        return true;
                    }
                }
                let gutter = match self.view {
                    View::Files => crate::ui::FILE_GUTTER as u16,
                    View::Diff if !self.split => crate::ui::DIFF_GUTTER as u16,
                    View::Diff => 0,
                };
                let area = if self.chat.open && inside(log) {
                    Some((log, 0))
                } else if !self.popup_rect.is_empty()
                    && inside(Rect::new(
                        self.popup_rect.x + 1,
                        self.popup_rect.y + 1,
                        self.popup_rect.width.saturating_sub(2),
                        self.popup_rect.height.saturating_sub(2),
                    ))
                {
                    Some((
                        Rect::new(
                            self.popup_rect.x + 1,
                            self.popup_rect.y + 1,
                            self.popup_rect.width.saturating_sub(2),
                            self.popup_rect.height.saturating_sub(2),
                        ),
                        0,
                    ))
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
                        sb_grab: 0,
                        scrollbar: false,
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
                    (Some(d), Some(buf)) if d.from != d.to => {
                        let text = d.text(buf);
                        let lines = text.lines().count();
                        crate::notes::copy(&text);
                        self.msg = format!(
                            "copied {lines} line{} to the clipboard",
                            if lines == 1 { "" } else { "s" }
                        );
                        self.copied = text.clone();
                        // Files content: remember the whole lines picked, for AI context
                        if self.view == View::Files
                            && d.area == self.content_rect
                            && let Some(o) = &self.open
                        {
                            let rows = d.rows();
                            let first = rows.first().map_or(0, |r| r.0);
                            let last = rows.last().map_or(0, |r| r.0);
                            let start = self.scroll + (first - d.area.y) as usize;
                            let end = (self.scroll + (last - d.area.y) as usize + 1)
                                .min(o.buf.lines.len());
                            self.picked_lines = (start < end)
                                .then(|| (o.path.clone(), start, o.buf.lines[start..end].to_vec()));
                        }
                        // remove highlight on copy
                        self.drag = None;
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
            let pr = self.popup_rect;
            let in_help = pr.is_empty()
                || (m.column >= pr.x
                    && m.column < pr.x + pr.width
                    && m.row > pr.y
                    && m.row + 1 < pr.y + pr.height);
            match wheel {
                1 if in_help => self.help_scroll += 3,
                -1 if in_help => self.help_scroll = self.help_scroll.saturating_sub(3),
                _ if down && in_help => self.help = false,
                _ => {}
            }
            return;
        }
        // a stray click must never commit, run a formatter or answer a command request
        if self.commit_box.open || self.trust.ask.is_some() || self.run_ask.is_some() {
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
                    let hint = if self.proposal_scrollable {
                        " j/k scroll · y apply · n skip · Esc stop"
                    } else {
                        " y apply · n skip · Esc stop"
                    };
                    let key = {
                        let y = hint.find("y apply").map(|i| i as u16);
                        let n = hint.find("n skip").map(|i| i as u16);
                        match (y, n) {
                            (Some(y0), Some(_n0)) if col >= y0 && col < y0 + 7 => Some('y'),
                            (Some(_), Some(n0)) if col >= n0 && col < n0 + 6 => Some('n'),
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
        if self.notes_list.open {
            let n = self.notes.len();
            match wheel {
                1 => self.notes_key(KeyCode::Down.into()),
                -1 => self.notes_key(KeyCode::Up.into()),
                _ if down && in_popup && n > 0 => {
                    let row_in_body = (m.row - pr.y - 1) as usize;
                    let body_rows = pr.height.saturating_sub(4) as usize;
                    if row_in_body < body_rows {
                        let i = self.notes_list.top + row_in_body;
                        if i < n {
                            self.notes_list.sel = i;
                            // the [ ] box picks; the rest of the row just selects
                            if (1..5).contains(&(m.column - pr.x)) {
                                self.notes_key(KeyCode::Char(' ').into());
                                self.notes_list.sel = i;
                            }
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        if self.log.open {
            let n = self.log.list.len();
            match wheel {
                1 => self.commits_key(KeyCode::Down.into()),
                -1 => self.commits_key(KeyCode::Up.into()),
                _ if down && in_popup && n > 0 => {
                    let row_in_body = (m.row - pr.y - 1) as usize;
                    let body_rows = pr.height.saturating_sub(4) as usize;
                    if row_in_body < body_rows {
                        let i = self.log.top + row_in_body;
                        if i < n {
                            if (1..5).contains(&(m.column - pr.x)) {
                                self.log.sel = i;
                                self.commits_key(KeyCode::Char(' ').into());
                            } else if self.log.sel == i {
                                self.commits_key(KeyCode::Enter.into());
                            } else {
                                self.log.sel = i;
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
                if let Some(&(first_row, _)) = self.chat.slash_rows.first()
                    && m.row >= first_row.saturating_sub(1)
                {
                    let len = chat::slash_matches(&self.chat.input).len();
                    if len > 0 {
                        self.chat.slash_sel = (self.chat.slash_sel + 1) % len;
                    }
                } else {
                    self.chat.scroll = self.chat.scroll.saturating_sub(3);
                }
            }
            MouseEventKind::ScrollUp if in_chat => {
                if let Some(&(first_row, _)) = self.chat.slash_rows.first()
                    && m.row >= first_row.saturating_sub(1)
                {
                    let len = chat::slash_matches(&self.chat.input).len();
                    if len > 0 {
                        self.chat.slash_sel = (self.chat.slash_sel + len - 1) % len;
                    }
                } else {
                    self.chat.scroll += 3;
                }
            }
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp if in_list => {
                self.select_delta(wheel)
            }
            MouseEventKind::ScrollDown => self.scroll_by(3),
            MouseEventKind::ScrollUp => self.scroll_by(-3),
            MouseEventKind::Down(MouseButton::Left) if in_chat => {
                if m.row == c.y
                    && self
                        .chat
                        .effort_cols
                        .is_some_and(|(x0, x1)| (x0..x1).contains(&m.column))
                {
                    self.cycle_effort();
                } else if m.row == self.chat.input_row {
                    self.chat.typing = true;
                } else if let Some(&(_, idx)) =
                    self.chat.slash_rows.iter().find(|(row, _)| *row == m.row)
                {
                    self.slash_pick(idx);
                } else if let Some(&(_, id)) =
                    self.chat.folds.rows.iter().find(|(row, _)| *row == m.row)
                {
                    self.chat.folds.toggle(id);
                } else if let Some(&(_, i)) =
                    self.chat.ref_rows.iter().find(|(row, _)| *row == m.row)
                {
                    self.chat.typing = false;
                    self.open_ref(i);
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                self.chat.typing = false;
                let double = self.double_click(m.column, m.row);
                if m.column > r.x
                    && m.column + 1 < r.x + r.width
                    && m.row > r.y
                    && m.row + 1 < r.y + r.height
                {
                    let i = self.list_state.offset() + (m.row - r.y - 1) as usize;
                    if i < self.list_len() {
                        self.select(i);
                        self.focus = Focus::List;
                        // clicking the ✓ column toggles reviewed
                        if self.view == View::Diff && m.column == r.x + 1 {
                            self.toggle_viewed();
                        } else if double {
                            // double-click a file: show it, like Enter
                            self.focus = Focus::Content;
                        }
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
                        } else if self.line.on {
                            let target_row = self.scroll + (m.row - cr.y) as usize;
                            if let Some(Row::Line(h, l)) = self.rows.get(target_row)
                                && *h == self.line.hunk
                                && self
                                    .cur_diff()
                                    .is_some_and(|fd| fd.hunks[*h].lines[*l].kind != Kind::Ctx)
                            {
                                self.line.cursor = target_row;
                            }
                        }
                        if double {
                            // double-click: Files edits at that spot, Diff opens that line in Files
                            match self.view {
                                View::Files => self.enter_edit(),
                                View::Diff if !self.line.on => {
                                    self.open_at_row(self.scroll + (m.row - cr.y) as usize, false)
                                }
                                View::Diff => {}
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// True when this left click is the second one on the same cell within 400 ms.
    /// A third click starts over, so a triple-click is never a second double-click.
    fn double_click(&mut self, col: u16, row: u16) -> bool {
        let now = std::time::Instant::now();
        let double = self.last_click.is_some_and(|(c, r, t)| {
            c == col && r == row && now.duration_since(t) < std::time::Duration::from_millis(400)
        });
        self.last_click = if double { None } else { Some((col, row, now)) };
        double
    }
}
