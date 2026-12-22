use crate::app::{App, Focus, Row, View};
use crate::chat::{self, Item};
use crate::git::{DLine, Kind, Seg, Status};
use crate::theme::{Palette, ThemeMode};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, List, ListItem, Paragraph, Wrap};

pub fn draw(f: &mut Frame, app: &mut App) {
    let p = app.palette();
    // Fill canvas with semantic bg so there are no terminal-default gaps.
    f.render_widget(
        Block::new().style(Style::new().bg(p.bg).fg(p.ink)),
        f.area(),
    );

    let [head, body, foot] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .areas(f.area());
    draw_header(f, app, head);
    let total_w = f.area().width;
    let lw = (total_w / 4)
        .clamp(18, 48)
        .min(total_w.saturating_sub(14) / 2);
    if app.chat.open {
        let cw = (total_w * 2 / 5)
            .clamp(28, 80)
            .min(total_w.saturating_sub(lw + 12));
        let [list, content, chat] = Layout::horizontal([
            Constraint::Length(lw),
            Constraint::Min(20),
            Constraint::Length(cw),
        ])
        .areas(body);
        draw_list(f, app, list);
        draw_content(f, app, content);
        draw_chat(f, app, chat);
    } else {
        let [list, content] =
            Layout::horizontal([Constraint::Length(lw), Constraint::Min(20)]).areas(body);
        draw_list(f, app, list);
        draw_content(f, app, content);
    }
    draw_footer(f, app, foot);
    if let Some(ask) = &mut app.run_ask {
        app.popup_rect = draw_run_ask(f, ask, p);
    } else if app.commit_box.open {
        app.popup_rect = draw_commit(f, app, p);
    } else if let Some((what, _)) = &app.trust.ask {
        app.popup_rect = draw_trust(f, what, p);
    } else if !app.proposals.is_empty() {
        app.popup_rect = draw_proposal(f, app, p);
    } else if app.notes_list.open {
        app.popup_rect = draw_notes(f, app, p);
    } else if app.log.open {
        app.popup_rect = draw_commits(f, app, p);
    } else {
        // no popup this frame: reset so the rect can't point at one that closed
        app.popup_rect = Rect::default();
    }
    if app.help && app.run_ask.is_none() {
        app.popup_rect = draw_help(f, &mut app.help_scroll, p);
    }
    // Show that other popups are waiting behind the active one.
    let open = [
        app.run_ask.is_some(),
        app.commit_box.open,
        app.trust.ask.is_some(),
        !app.proposals.is_empty(),
        app.notes_list.open,
        app.log.open,
        app.help,
    ]
    .iter()
    .filter(|&&b| b)
    .count();
    let hidden = open.saturating_sub(1);
    if hidden > 0 && f.area().height > 3 {
        let fa = f.area();
        let r = Rect::new(fa.width.saturating_sub(18), 1, 16.min(fa.width), 3);
        f.render_widget(Clear, r);
        f.render_widget(
            Paragraph::new(format!(" +{hidden} more \n close one to see it "))
                .block(
                    Block::bordered()
                        .border_type(BorderType::Rounded)
                        .border_style(Style::new().fg(p.accent))
                        .style(Style::new().bg(p.raised).fg(p.dim)),
                )
                .wrap(Wrap { trim: true }),
            r,
        );
    }
    if let Some(d) = app.drag {
        if d.active {
            // keep the plain screen while dragging so mouse-up can copy from it
            app.screen = Some(f.buffer_mut().clone());
        }
        if d.from != d.to {
            let sel = Style::new().bg(p.accent).fg(p.bg);
            for (r, c0, c1) in d.rows() {
                for c in c0..=c1 {
                    if let Some(cell) = f.buffer_mut().cell_mut((c, r)) {
                        cell.set_style(sel);
                    }
                }
            }
        }
    }
}

fn draw_header(f: &mut Frame, app: &App, area: Rect) {
    let p = app.palette();
    let (a, d, v) = app.totals();
    let tab = |label: &'static str, on: bool| {
        if on {
            Span::styled(
                format!(" {label} "),
                Style::new()
                    .fg(p.ink)
                    .bg(p.raised)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                    .underline_color(p.accent),
            )
        } else {
            Span::styled(format!(" {label} "), Style::new().fg(p.mute).bg(p.raised))
        }
    };
    let name = app
        .root
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut header_spans = vec![
        Span::styled(" ez ", Style::new().bg(p.accent).fg(p.accent_fg).bold()),
        Span::styled(" ezcode", Style::new().fg(p.ink).bold()),
        Span::styled(
            format!(" v{} ", env!("CARGO_PKG_VERSION")),
            Style::new().fg(p.mute),
        ),
        Span::styled("│", Style::new().fg(p.line_focus)),
        tab("Diff", app.view == View::Diff),
        tab("Files", app.view == View::Files),
    ];
    if app.editing {
        header_spans.push(Span::styled(" · ", Style::new().fg(p.line_focus)));
        header_spans.push(Span::styled("EDIT", Style::new().fg(p.ok).bold()));
    }
    header_spans.extend([
        Span::styled("  │  ", Style::new().fg(p.line_focus)),
        Span::styled(name, Style::new().fg(p.ink).bold()),
        Span::styled(format!("  {}  ", app.branch), Style::new().fg(p.mute)),
        Span::styled(
            format!("[{}]", app.base().label()),
            Style::new().fg(p.accent),
        ),
        Span::styled(
            if app.ignore_ws { " [-w]" } else { "" },
            Style::new().fg(p.warn),
        ),
        Span::styled(
            format!("  {} files ", app.files.len()),
            Style::new().fg(p.dim),
        ),
        Span::styled(format!("+{a}"), Style::new().fg(p.ok)),
        Span::raw(" "),
        Span::styled(format!("-{d}"), Style::new().fg(p.bad)),
        Span::styled(
            format!("  reviewed {v}/{}", app.files.len()),
            Style::new().fg(p.mute),
        ),
        Span::styled(
            if app.notes.is_empty() {
                String::new()
            } else {
                format!("  notes {}", app.notes.len())
            },
            Style::new().fg(p.accent),
        ),
    ]);
    let line = Line::from(header_spans);
    f.render_widget(
        Paragraph::new(line).style(Style::new().bg(p.raised).fg(p.ink)),
        area,
    );
}

/// Key hints that fit in `width`. The last `pinned` pairs (help, quit) always show;
/// the others are kept in order while they fit.
fn key_hints<'a>(pairs: &[(&'a str, &'a str)], pinned: usize, width: u16, p: &Palette) -> Line<'a> {
    let len = |(k, l): &(&str, &str)| k.chars().count() + 1 + l.chars().count() + 2;
    let split = pairs.len().saturating_sub(pinned);
    let mut room =
        (width as usize).saturating_sub(1 + pairs[split..].iter().map(len).sum::<usize>());
    let mut shown: Vec<(&str, &str)> = vec![];
    let mut truncated = false;
    for pair in &pairs[..split] {
        if len(pair) > room {
            truncated = true;
            break;
        }
        room -= len(pair);
        shown.push(*pair);
    }
    let shown_count = shown.len();
    shown.extend_from_slice(&pairs[split..]);
    let mut out = vec![Span::raw(" ")];
    for (i, (k, label)) in shown.iter().enumerate() {
        if i > 0 {
            out.push(Span::styled("  ", Style::new().fg(p.mute)));
        }
        if truncated && i == shown_count {
            out.push(Span::styled("…", Style::new().fg(p.mute)));
            out.push(Span::styled("  ", Style::new().fg(p.mute)));
        }
        out.push(Span::styled(*k, Style::new().fg(p.dim).bold()));
        out.push(Span::styled(format!(" {label}"), Style::new().fg(p.mute)));
    }
    Line::from(out)
}

/// Width of one line-number column. A number longer than this is printed in full
/// instead of being truncated, so the marker cell that follows it must not depend on
/// reclaiming a leading space.
const NUM_W: usize = 6;
/// Columns a unified diff row spends before the code: two number columns, spaces, the
/// sign and the note mark. `diff_lines` reserves exactly this much for them.
/// (`NUM_W` + 1 + `NUM_W` + 1 + 1 + 1 = 16; when a marker is present it replaces one
/// leading space, so the code span never runs off the row.)
pub(crate) const DIFF_GUTTER: usize = 16;
/// Same, for one side of the side-by-side view: one number, a space, the sign, the mark.
/// `side()` formats the number at `NUM_W`, so this is `NUM_W + 1 + 1 + 1`.
const SIDE_GUTTER: usize = 9;
/// Same, for the file view: a 5-wide number, a space, the changed-line bar, a space.
pub(crate) const FILE_GUTTER: usize = 8;

fn disp_width(s: &str) -> usize {
    s.chars().map(crate::editor::char_display_width).sum()
}

/// Keep the trailing suffix of `s` that fits within `max_cols` display cells.
fn tail_fit(s: &str, max_cols: usize) -> String {
    if max_cols == 0 {
        return String::new();
    }
    let mut cols = 0usize;
    let mut start = s.len();
    for (idx, ch) in s.char_indices().rev() {
        let cw = crate::editor::char_display_width(ch);
        if cols + cw > max_cols {
            break;
        }
        cols += cw;
        start = idx;
    }
    s[start..].to_string()
}

fn draw_footer(f: &mut Frame, app: &App, area: Rect) {
    let p = app.palette();
    let aw = area.width as usize;
    let line = if let Some(n) = &app.noting {
        let prefix = format!(" note {}:{} ", n.path, n.line);
        let hint = "   Enter saves · empty removes · Esc";
        let cap = aw
            .saturating_sub(disp_width(&prefix) + 1 + disp_width(hint))
            .max(8);
        Line::from(vec![
            Span::styled(prefix, Style::new().fg(p.accent).bold()),
            Span::styled(tail_fit(&app.note_input, cap), Style::new().fg(p.ink)),
            Span::styled("█", Style::new().fg(p.accent)),
            Span::styled(hint, Style::new().fg(p.dim)),
        ])
    } else if app.searching {
        let hint = "   in this file · Enter finds · Esc";
        let cap = aw
            .saturating_sub(disp_width(" search ") + 1 + disp_width(hint))
            .max(8);
        Line::from(vec![
            Span::styled(" search ", Style::new().fg(p.accent).bold()),
            Span::styled(tail_fit(&app.search_input, cap), Style::new().fg(p.ink)),
            Span::styled("█", Style::new().fg(p.accent)),
            Span::styled(hint, Style::new().fg(p.dim)),
        ])
    } else if app.comparing {
        let (hint, color) = if app.msg.is_empty() {
            (
                "   branch, tag or A..B · Tab completes · Enter · Esc".to_string(),
                p.dim,
            )
        } else {
            (format!("   {}", app.msg), p.warn)
        };
        let cap = aw
            .saturating_sub(disp_width(" compare ") + 1 + disp_width(&hint))
            .max(8);
        Line::from(vec![
            Span::styled(" compare ", Style::new().fg(p.accent).bold()),
            Span::styled(tail_fit(&app.compare_input, cap), Style::new().fg(p.ink)),
            Span::styled("█", Style::new().fg(p.accent)),
            Span::styled(hint, Style::new().fg(color)),
        ])
    } else if app.filtering {
        let cap = aw.saturating_sub(3).max(4);
        Line::from(vec![
            Span::styled(" /", Style::new().fg(p.accent).bold()),
            Span::styled(tail_fit(&app.filter, cap), Style::new().fg(p.ink)),
            Span::styled("█", Style::new().fg(p.accent)),
        ])
    } else if !app.msg.is_empty() {
        Line::styled(format!(" {}", app.msg), Style::new().fg(p.warn))
    } else if app.line.on {
        key_hints(
            &[
                ("j/k", "move"),
                ("Space", "pick"),
                ("y", "stage"),
                ("u", "unstage"),
                ("x", "discard"),
                ("Esc", "done"),
            ],
            0,
            area.width,
            p,
        )
    } else if !app.search.is_empty() {
        Line::from(vec![
            Span::styled(" search ", Style::new().fg(p.accent).bold()),
            Span::styled(app.search.clone(), Style::new().fg(p.ink)),
            Span::styled(
                "   N / P next / previous match · Esc clears",
                Style::new().fg(p.mute),
            ),
        ])
    } else if app.editing {
        key_hints(
            &[
                ("Esc", "normal"),
                ("Ctrl-S", "save"),
                ("Ctrl-F", "format"),
                ("Ctrl-Z", "undo"),
                ("Ctrl-Y", "redo"),
            ],
            0,
            area.width,
            p,
        )
    } else {
        let theme_lbl = match app.theme {
            ThemeMode::Dark => "light",
            ThemeMode::Light => "dark",
        };
        match app.view {
            View::Diff => key_hints(
                &[
                    ("n/p", "hunk"),
                    ("[/]", "file"),
                    ("y/x", "stage/discard"),
                    ("V", "lines"),
                    ("z", "fold"),
                    ("w", "-w"),
                    ("v", "reviewed"),
                    ("m", "note"),
                    ("S", "search"),
                    ("b/c/H", "view/compare/log"),
                    ("L", "notes"),
                    ("s", "split"),
                    ("C", "commit"),
                    ("i", "edit"),
                    ("a", "AI"),
                    ("Ctrl-T", theme_lbl),
                    ("?", "help"),
                    ("q", "quit"),
                ],
                2,
                area.width,
                p,
            ),
            View::Files => key_hints(
                &[
                    ("j/k", "scroll"),
                    ("i", "edit"),
                    ("Ctrl-S", "save"),
                    ("n/p", "change"),
                    ("[/]", "file"),
                    ("f", "diff"),
                    ("a", "AI"),
                    ("Ctrl-T", theme_lbl),
                    ("?", "help"),
                    ("q", "quit"),
                ],
                2,
                area.width,
                p,
            ),
        }
    };
    f.render_widget(
        Paragraph::new(line).style(Style::new().bg(p.raised).fg(p.dim)),
        area,
    );
}

fn border_style(focused: bool, p: &Palette) -> Style {
    Style::new().fg(if focused { p.accent } else { p.line_focus })
}

fn pane_block<'a>(title: impl Into<Line<'a>>, focused: bool, bg: Color, p: &Palette) -> Block<'a> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(border_style(focused, p))
        .style(Style::new().bg(bg).fg(p.ink))
        .title(title)
}

fn draw_list(f: &mut Frame, app: &mut App, area: Rect) {
    let p = app.palette();
    let focused = app.focus == Focus::List;
    let w = area.width.saturating_sub(2) as usize;
    let mut items: Vec<ListItem> = vec![];
    let title;
    if app.view == View::Diff {
        title = format!(
            " Changes{} ",
            if app.filter.is_empty() {
                String::new()
            } else {
                format!(" /{}", app.filter)
            }
        );
        for i in app.visible_diff() {
            let fd = &app.files[i];
            let (sc, col) = match fd.status {
                Status::Added | Status::Untracked => (fd.status.letter(), p.ok),
                Status::Deleted => ('D', p.bad),
                Status::Renamed => ('R', p.accent),
                Status::Modified => ('M', p.warn),
            };
            let stat = format!(" +{} -{}", fd.adds, fd.dels);
            let seen = app.is_viewed(fd);
            let avail = w.saturating_sub(stat.len() + 4);
            let path = fit_path(&fd.path, avail);
            let pad = avail.saturating_sub(disp_width(&path));
            let (dir, base) = match path.rsplit_once('/') {
                Some((d, b)) => (format!("{d}/"), b.to_string()),
                None => (String::new(), path.clone()),
            };
            let tone = if seen {
                Style::new().fg(p.dim)
            } else {
                Style::new().fg(p.ink)
            };
            items.push(ListItem::new(Line::from(vec![
                Span::styled(format!("{sc} "), Style::new().fg(col).bold()),
                Span::styled(if seen { "✓ " } else { "  " }, Style::new().fg(p.ok)),
                Span::styled(dir, Style::new().fg(p.mute)),
                Span::styled(base, tone),
                Span::raw(" ".repeat(pad)),
                Span::styled(format!(" +{}", fd.adds), Style::new().fg(p.ok)),
                Span::styled(format!(" -{}", fd.dels), Style::new().fg(p.bad)),
            ])));
        }
    } else {
        title = format!(
            " Files{} ",
            if app.filter.is_empty() {
                String::new()
            } else {
                format!(" /{}", app.filter)
            }
        );
        let changed_set: std::collections::HashSet<&str> =
            app.files.iter().map(|f| f.path.as_str()).collect();
        for i in app.visible_all() {
            let path_str = &app.all[i];
            let changed = changed_set.contains(path_str.as_str());
            let path = fit_path(path_str, w.saturating_sub(2));
            let (dir, base) = match path.rsplit_once('/') {
                Some((d, b)) => (format!("{d}/"), b.to_string()),
                None => (String::new(), path.clone()),
            };
            items.push(ListItem::new(Line::from(vec![
                Span::styled(if changed { "● " } else { "  " }, Style::new().fg(p.warn)),
                Span::styled(dir, Style::new().fg(p.mute)),
                Span::styled(base, Style::new().fg(p.ink)),
            ])));
        }
    }
    let n = items.len();
    let title_line = Line::styled(
        title,
        Style::new().fg(if focused { p.ink } else { p.dim }).bold(),
    );
    let block = pane_block(title_line, focused, p.bg, p);
    app.list_rect = area;
    app.list_state.select(if n == 0 {
        None
    } else {
        Some(app.sel().min(n - 1))
    });
    let list = List::new(items).block(block).highlight_style(
        Style::new()
            .bg(p.hover)
            .fg(p.ink)
            .add_modifier(Modifier::BOLD),
    );
    f.render_stateful_widget(list, area, &mut app.list_state);
}

fn fit_path(p: &str, max: usize) -> String {
    if disp_width(p) <= max || max < 4 {
        return p.to_string();
    }
    format!("…{}", tail_fit(p, max - 1))
}

fn draw_content(f: &mut Frame, app: &mut App, area: Rect) {
    let p = app.palette();
    let focused = app.focus == Focus::Content;
    let inner = area.inner(Margin::new(1, 1));
    app.content_rect = inner;
    app.content_area = area;
    app.view_h = inner.height as usize;
    app.view_w = inner.width as usize;
    let title = content_title(app, p, focused);
    let bstyle = if app.editing {
        Style::new().fg(p.ok)
    } else {
        border_style(focused, p)
    };
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(bstyle)
        .style(Style::new().bg(p.surface).fg(p.ink))
        .title(title);
    if let Some(pos) = content_pos(app, p) {
        block = block.title_top(pos.right_aligned());
    }
    f.render_widget(block, area);
    let (h, w) = (inner.height as usize, inner.width as usize);
    let lines = match app.view {
        View::Diff => diff_lines(app, h, w, p),
        View::Files => file_lines(app, h, w, p),
    };
    f.render_widget(
        Paragraph::new(lines).style(Style::new().bg(p.surface).fg(p.ink)),
        inner,
    );
    // Right-border scrollbar: thumb sized/positioned by scroll fraction.
    if h > 0 && app.content_len() > h {
        let total = app.content_len();
        let thumb_h = ((h * h) / total).max(1);
        let track = h - thumb_h;
        let thumb_y = if track == 0 {
            0
        } else {
            app.scroll.min(total.saturating_sub(1)) * track / (total - 1)
        };
        let sx = area.x + area.width - 1;
        for row in 0..h {
            if let Some(cell) = f.buffer_mut().cell_mut((sx, inner.y + row as u16)) {
                let thumb = row >= thumb_y && row < thumb_y + thumb_h;
                cell.set_char(if thumb { '█' } else { '│' });
                cell.set_style(Style::new().fg(p.mute).bg(p.surface));
            }
        }
    }
    if app.editing
        && app.view == View::Files
        && let Some(o) = &app.open
        && o.buf.row >= app.scroll
        && o.buf.row < app.scroll + h
    {
        let vcol = o.buf.visual_col();
        if vcol >= app.hscroll {
            let cx = inner.x + FILE_GUTTER as u16 + (vcol - app.hscroll) as u16;
            let cy = inner.y + (o.buf.row - app.scroll) as u16;
            if cx < inner.x + inner.width && cy < inner.y + inner.height {
                f.set_cursor_position((cx, cy));
            }
        }
    }
    if app.content_len() == 0 {
        let m = if app.view == View::Diff && app.ignore_ws {
            "No non-whitespace changes in this view. w shows whitespace, b switches view, f shows all files."
        } else if app.view == View::Diff {
            "No changes in this view. b switches view, c compares a branch, f shows all files."
        } else {
            "No file"
        };
        let rows = 3.min(inner.height);
        let r = Rect::new(
            inner.x,
            inner.y + (inner.height - rows) / 2,
            inner.width,
            rows,
        );
        f.render_widget(
            Paragraph::new(m)
                .style(Style::new().fg(p.mute).bg(p.surface))
                .alignment(Alignment::Center)
                .wrap(Wrap { trim: true }),
            r,
        );
    }
}

fn content_pos(app: &App, p: &Palette) -> Option<Line<'static>> {
    let total = app.content_len();
    if total == 0 {
        return None;
    }
    let pct = if total <= 1 {
        100
    } else {
        app.scroll.min(total - 1) * 100 / (total - 1)
    };
    Some(Line::styled(format!(" {pct}% "), Style::new().fg(p.mute)))
}

fn content_title(app: &App, p: &Palette, focused: bool) -> Line<'static> {
    match app.view {
        View::Diff => match app.cur_diff() {
            Some(fd) => {
                let mut s = vec![Span::styled(
                    format!(" {} ", fd.path),
                    Style::new().fg(if focused { p.ink } else { p.dim }).bold(),
                )];
                if let Some(o) = &fd.old_path {
                    s.push(Span::styled(
                        format!("(from {o}) "),
                        Style::new().fg(p.mute),
                    ));
                }
                s.push(Span::styled(
                    format!("+{} ", fd.adds),
                    Style::new().fg(p.ok),
                ));
                s.push(Span::styled(
                    format!("-{} ", fd.dels),
                    Style::new().fg(p.bad),
                ));
                if app.split {
                    s.push(Span::styled("split ", Style::new().fg(p.mute)));
                }
                if app.ignore_ws {
                    s.push(Span::styled("-w ", Style::new().fg(p.warn)));
                }
                if let Some(h) = app.active_hunk() {
                    s.push(Span::styled(
                        format!("· hunk {}/{} ", h + 1, fd.hunks.len()),
                        Style::new().fg(p.accent),
                    ));
                }
                Line::from(s)
            }
            None => Line::styled(" Diff ", Style::new().fg(p.dim)),
        },
        View::Files => match &app.open {
            Some(o) => {
                let mut s = vec![Span::styled(
                    format!(" {} ", o.path),
                    Style::new().fg(if focused { p.ink } else { p.dim }).bold(),
                )];
                if o.buf.dirty {
                    s.push(Span::styled("[+] ", Style::new().fg(p.warn).bold()));
                }
                if app.editing {
                    s.push(Span::styled(
                        format!("Ln {}, Col {} ", o.buf.row + 1, o.buf.col + 1),
                        Style::new().fg(p.ok),
                    ));
                } else {
                    s.push(Span::styled(
                        format!("{}/{} ", (app.scroll + 1).min(o.lines.len()), o.lines.len()),
                        Style::new().fg(p.mute),
                    ));
                }
                if o.formatter != "none" {
                    s.push(Span::styled(
                        format!("fmt:{} ", o.formatter),
                        Style::new().fg(p.mute),
                    ));
                }
                Line::from(s)
            }
            None => Line::styled(" File ", Style::new().fg(p.dim)),
        },
    }
}

/// Horizontal slice of highlighted segments, with intra-line emphasis and padded background.
/// `skip` and `width` are measured in display cells; `emph` is measured in character indices.
fn spans(
    segs: &[Seg],
    text: &str,
    emph: Option<(usize, usize)>,
    skip: usize,
    width: usize,
    bgs: (Color, Color),
    fallback_fg: Color,
) -> Vec<Span<'static>> {
    let (bg, ebg) = bgs;
    let fallback = [(fallback_fg, text.to_string())];
    let segs = if segs.is_empty() { &fallback[..] } else { segs };
    let mut out: Vec<Span> = vec![];
    let mut run = String::new();
    let mut run_key: Option<(Color, bool)> = None;
    let mut char_idx = 0usize;
    let mut vis_col = 0usize;
    let mut taken = 0usize;
    let style = |fg: Color, em: bool| Style::new().fg(fg).bg(if em { ebg } else { bg });
    'outer: for (fg, t) in segs {
        for ch in t.chars() {
            let cw = crate::editor::char_display_width(ch);
            if vis_col + cw <= skip {
                vis_col += cw;
                char_idx += 1;
                continue;
            }
            let em = emph.is_some_and(|(a, b)| char_idx >= a && char_idx < b);
            // Wide character straddling the left `skip` boundary: pad its visible tail with spaces
            if vis_col < skip {
                let tail_w = (vis_col + cw - skip).min(width.saturating_sub(taken));
                if tail_w > 0 {
                    if run_key != Some((*fg, em)) {
                        if let Some((c, e)) = run_key {
                            out.push(Span::styled(std::mem::take(&mut run), style(c, e)));
                        }
                        run_key = Some((*fg, em));
                    }
                    for _ in 0..tail_w {
                        run.push(' ');
                    }
                    taken += tail_w;
                }
                vis_col += cw;
                char_idx += 1;
                if taken >= width {
                    break 'outer;
                }
                continue;
            }
            if cw > 0 && taken + cw > width {
                break 'outer;
            }
            if run_key != Some((*fg, em)) {
                if let Some((c, e)) = run_key {
                    out.push(Span::styled(std::mem::take(&mut run), style(c, e)));
                }
                run_key = Some((*fg, em));
            }
            run.push(ch);
            taken += cw;
            vis_col += cw;
            char_idx += 1;
            if taken >= width {
                break 'outer;
            }
        }
    }
    if let Some((c, e)) = run_key {
        out.push(Span::styled(run, style(c, e)));
    }
    let truncated = width > 0
        && segs
            .iter()
            .flat_map(|(_, t)| t.chars())
            .map(crate::editor::char_display_width)
            .sum::<usize>()
            > skip + width;
    if truncated {
        if taken < width {
            out.push(Span::styled("…", Style::new().fg(fallback_fg).bg(bg)));
        } else if let Some(last) = out.last_mut() {
            let mut s = last.content.to_string();
            if s.pop().is_some() {
                s.push('…');
                last.content = s.into();
            }
        }
    }
    if taken < width {
        out.push(Span::styled(" ".repeat(width - taken), Style::new().bg(bg)));
    }
    out
}

fn bg_for(k: Kind, p: &Palette) -> (Color, Color) {
    match k {
        Kind::Add => (p.ok_dim, p.ok_emph),
        Kind::Del => (p.bad_dim, p.bad_emph),
        Kind::Ctx => (p.surface, p.surface),
    }
}

fn num(n: Option<u32>) -> String {
    n.map_or(" ".repeat(NUM_W), |n| format!("{n:>NUM_W$}"))
}

fn diff_lines(app: &App, h: usize, w: usize, p: &Palette) -> Vec<Line<'static>> {
    let Some(fd) = app.cur_diff() else {
        return vec![];
    };
    let sq = app.search_query();
    let active = app.active_hunk();
    let mut out = vec![];
    for (i, row) in app.rows.iter().enumerate().skip(app.scroll).take(h) {
        let num_fg = if sq.as_ref().is_some_and(|q| q.matches_row(app, i)) {
            p.accent
        } else {
            p.mute
        };
        let row_hunk = match row {
            Row::Hunk(h) | Row::Line(h, _) => Some(*h),
            Row::Pair(a, b) => a.or(*b).map(|(h, _)| h),
            Row::Msg(_) => None,
        };
        let on = row_hunk.is_some() && row_hunk == active;
        out.push(match row {
            Row::Msg(m) => Line::styled(format!(" {m}"), Style::new().fg(p.mute).bg(p.surface)),
            Row::Hunk(hi) => {
                let hunk = &fd.hunks[*hi];
                let t = &hunk.header;
                let folded = app.is_hunk_folded(&fd.path, t);
                let mut s = if folded {
                    format!(
                        "{}{t}  ··· {} lines folded (z unfolds)",
                        if on { '▶' } else { '▸' },
                        hunk.lines.len()
                    )
                } else {
                    format!("{}{t}", if on { '▶' } else { ' ' })
                };
                let sw = Span::raw(s.as_str()).width();
                s.push_str(&" ".repeat(w.saturating_sub(sw)));
                let style = Style::new().fg(p.accent).bg(p.hunk_bg);
                Line::styled(s, if on { style.bold() } else { style })
            }
            Row::Line(hi, li) => {
                let l = &fd.hunks[*hi].lines[*li];
                let (bg, ebg) = bg_for(l.kind, p);
                let sign = match l.kind {
                    Kind::Add => ('+', p.ok),
                    Kind::Del => ('-', p.bad),
                    Kind::Ctx => (' ', p.mute),
                };
                let mut v = vec![
                    Span::styled(
                        format!("{} {} ", num(l.old), num(l.new)),
                        Style::new().fg(num_fg).bg(bg),
                    ),
                    Span::styled(sign.0.to_string(), Style::new().fg(sign.1).bg(bg).bold()),
                    note_mark(app.noted(&fd.path, l), bg, p),
                ];
                v.extend(spans(
                    &l.hl,
                    &l.text,
                    l.emph,
                    app.hscroll,
                    w.saturating_sub(DIFF_GUTTER),
                    (bg, ebg),
                    p.dim,
                ));
                let picked = app.line.on && on && app.line.picked.contains(li);
                let mark = match (picked, on) {
                    (true, _) => Some(("✓", p.ok)),
                    (false, true) => Some(("▎", p.accent)),
                    _ => None,
                };
                let mut v = with_mark(v, mark);
                if app.line.on && i == app.line.cursor {
                    for s in &mut v {
                        s.style = s
                            .style
                            .bg(p.hover)
                            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
                    }
                }
                Line::from(v)
            }
            Row::Pair(a, b) => {
                let half = w.saturating_sub(1) / 2;
                let mut v = side(app, fd, *a, half, true, num_fg, p);
                v.push(Span::styled("│", Style::new().fg(p.line).bg(p.surface)));
                v.extend(side(
                    app,
                    fd,
                    *b,
                    w.saturating_sub(1) - half,
                    false,
                    num_fg,
                    p,
                ));
                Line::from(with_mark(v, on.then_some(("▎", p.accent))))
            }
        });
    }
    out
}

fn note_mark(on: bool, bg: Color, p: &Palette) -> Span<'static> {
    if on {
        Span::styled("●", Style::new().fg(p.accent).bg(bg))
    } else {
        Span::styled(" ", Style::new().bg(bg))
    }
}

/// Put a one-character mark in a row's leading blank: the bar on the hunk keys act on,
/// or a tick on a line picked in line mode.
fn with_mark(mut v: Vec<Span<'static>>, mark: Option<(&'static str, Color)>) -> Vec<Span<'static>> {
    let Some((m, fg)) = mark else { return v };
    let Some(first) = v.first_mut().filter(|s| s.content.starts_with(' ')) else {
        return v;
    };
    let style = first.style;
    first.content = first.content[1..].to_string().into();
    v.insert(0, Span::styled(m, style.fg(fg)));
    v
}

fn side(
    app: &App,
    fd: &crate::git::FileDiff,
    pos: Option<(usize, usize)>,
    width: usize,
    left: bool,
    num_fg: Color,
    p: &Palette,
) -> Vec<Span<'static>> {
    let hs = app.hscroll;
    let code_w = width.saturating_sub(SIDE_GUTTER);
    let Some((h, l)) = pos else {
        return vec![Span::styled(" ".repeat(width), Style::new().bg(p.empty_bg))];
    };
    let l: &DLine = &fd.hunks[h].lines[l];
    let (bg, ebg) = bg_for(l.kind, p);
    let n = if left { l.old } else { l.new };
    let sign = match l.kind {
        Kind::Add => '+',
        Kind::Del => '-',
        Kind::Ctx => ' ',
    };
    let marked = if left {
        l.new.is_none() && app.noted(&fd.path, l)
    } else {
        app.noted(&fd.path, l)
    };
    let mut v = vec![
        Span::styled(format!("{} {sign}", num(n)), Style::new().fg(num_fg).bg(bg)),
        note_mark(marked, bg, p),
    ];
    v.extend(spans(&l.hl, &l.text, l.emph, hs, code_w, (bg, ebg), p.dim));
    v
}

fn file_lines(app: &App, h: usize, w: usize, p: &Palette) -> Vec<Line<'static>> {
    let Some(o) = &app.open else { return vec![] };
    let sq = app.search_query();
    let mut out = vec![];
    for (i, segs) in o.lines.iter().enumerate().skip(app.scroll).take(h) {
        let num_fg = if sq.as_ref().is_some_and(|q| q.matches_row(app, i)) {
            p.accent
        } else {
            p.mute
        };
        let n = i as u32 + 1;
        let ch = o.changed.contains(&n);
        let bg = if ch { p.ok_dim } else { p.surface };
        let mut v = vec![
            Span::styled(format!("{n:>5} "), Style::new().fg(num_fg).bg(p.surface)),
            Span::styled(
                if ch { "▎" } else { " " },
                Style::new().fg(p.ok).bg(p.surface),
            ),
            Span::styled(" ", Style::new().bg(bg)),
        ];
        v.extend(spans(
            segs,
            "",
            None,
            app.hscroll,
            w.saturating_sub(8),
            (bg, p.ok_dim),
            p.dim,
        ));
        out.push(Line::from(v));
    }
    out
}

/// Width of a popup, shared with callers that wrap text to fit inside one.
fn popup_width(area: Rect) -> u16 {
    100.min(area.width.saturating_sub(4))
        .max(20.min(area.width))
}

fn popup(f: &mut Frame, title: String, lines: Vec<Line<'static>>, p: &Palette) -> Rect {
    let area = f.area();
    let w = popup_width(area);
    let inner_w = w.saturating_sub(2).max(1) as usize;
    let rows: usize = lines
        .iter()
        .map(|line| {
            let width: usize = line
                .spans
                .iter()
                .map(|span| disp_width(&span.content))
                .sum();
            width.div_ceil(inner_w).max(1)
        })
        .sum();
    let h = (rows as u16 + 2)
        .min(area.height.saturating_sub(2))
        .max(3.min(area.height));
    let r = Rect::new((area.width - w) / 2, (area.height - h) / 2, w, h);
    f.render_widget(Clear, r);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .title(Line::styled(title, Style::new().fg(p.ink).bold()))
        .border_style(Style::new().fg(p.accent))
        .style(Style::new().bg(p.raised).fg(p.dim));
    f.render_widget(
        Paragraph::new(lines)
            .block(block)
            .wrap(Wrap { trim: false }),
        r,
    );
    r
}

fn draw_notes(f: &mut Frame, app: &mut App, p: &Palette) -> Rect {
    let max_inner_h = f.area().height.saturating_sub(4) as usize;
    let body_cap = max_inner_h.saturating_sub(2).max(1);
    let total = app.notes.len();
    let sel = app.notes_list.sel.min(total.saturating_sub(1));
    let mut top = app.notes_list.top.min(sel);
    if sel >= top + body_cap {
        top = sel + 1 - body_cap;
    }
    top = top.min(total.saturating_sub(body_cap));
    app.notes_list.top = top;

    let mut lines: Vec<Line<'static>> = vec![];
    if app.notes.is_empty() {
        lines.push(Line::styled(
            " no notes yet — m adds one on the line at the top",
            Style::new().fg(p.mute),
        ));
    }
    for (i, n) in app.notes.iter().enumerate().skip(top).take(body_cap) {
        let cur = i == app.notes_list.sel;
        let pick = if app.notes_list.picked.contains(&i) {
            "[x]"
        } else {
            "[ ]"
        };
        let side = if n.old { " (removed)" } else { "" };
        let mut style = Style::new().fg(if cur { p.ink } else { p.dim });
        if cur {
            style = style.add_modifier(Modifier::UNDERLINED);
        }
        lines.push(Line::from(vec![
            Span::styled(format!(" {pick} "), Style::new().fg(p.accent)),
            Span::styled(
                if n.ai { "AI " } else { "" },
                Style::new().fg(p.accent).bold(),
            ),
            Span::styled(if n.stale { "stale " } else { "" }, Style::new().fg(p.warn)),
            Span::styled(
                format!("{}:{}{side}  ", n.path, n.line),
                Style::new().fg(p.mute),
            ),
            Span::styled(n.text.clone(), style),
        ]));
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(
        " j/k move · Space pick · a ask AI to fix (picked, or this one) · Enter jump · d delete · Esc",
        Style::new().fg(p.mute),
    ));
    let picked = app.notes_list.picked.len();
    let title = if picked > 0 {
        format!(" Notes {} · {picked} picked ", app.notes.len())
    } else {
        format!(" Notes {} ", app.notes.len())
    };
    popup(f, title, lines, p)
}

fn draw_commits(f: &mut Frame, app: &mut App, p: &Palette) -> Rect {
    let max_inner_h = f.area().height.saturating_sub(4) as usize;
    let body_cap = max_inner_h.saturating_sub(2).max(1);
    let total = app.log.list.len();
    let sel = app.log.sel.min(total.saturating_sub(1));
    let mut top = app.log.top.min(sel);
    if sel >= top + body_cap {
        top = sel + 1 - body_cap;
    }
    top = top.min(total.saturating_sub(body_cap));
    app.log.top = top;

    let mut lines: Vec<Line<'static>> = vec![];
    for (i, c) in app.log.list.iter().enumerate().skip(top).take(body_cap) {
        let cur = i == app.log.sel;
        let pick = if app.log.base == Some(i) {
            "[x]"
        } else {
            "[ ]"
        };
        let mut style = Style::new().fg(if cur { p.ink } else { p.dim });
        if cur {
            style = style.add_modifier(Modifier::UNDERLINED);
        }
        lines.push(Line::from(vec![
            Span::styled(format!(" {pick} "), Style::new().fg(p.accent)),
            Span::styled(format!("{}  ", c.short), Style::new().fg(p.accent).bold()),
            Span::styled(format!("{}  ", c.date), Style::new().fg(p.mute)),
            Span::styled(c.subject.clone(), style),
            Span::styled(format!("  {}", c.author), Style::new().fg(p.mute)),
        ]));
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(
        " j/k move · Enter inspect commit (or compare marked) · Space mark base · c since commit · Esc",
        Style::new().fg(p.mute),
    ));
    let title = match app.log.base.and_then(|b| app.log.list.get(b)) {
        Some(base) => format!(" Commits {} · base {} ", total, base.short),
        None => format!(" Commits {} ", total),
    };
    popup(f, title, lines, p)
}

fn draw_commit(f: &mut Frame, app: &App, p: &Palette) -> Rect {
    let max_inner_h = f.area().height.saturating_sub(4) as usize;
    let footer_rows = 2 + usize::from(app.commit_box.drafting);
    let input_cap = max_inner_h.saturating_sub(footer_rows).max(1);
    let mut lines: Vec<Line<'static>> = vec![];
    let input: Vec<&str> = app.commit_box.input.split('\n').collect();
    let skip = input.len().saturating_sub(input_cap);
    for (i, l) in input.iter().enumerate().skip(skip) {
        let mut v = vec![Span::styled(format!(" {l}"), Style::new().fg(p.ink))];
        if i == input.len() - 1 {
            v.push(Span::styled("█", Style::new().fg(p.accent)));
        }
        lines.push(Line::from(v));
    }
    lines.push(Line::raw(""));
    if app.commit_box.drafting {
        lines.push(Line::styled(
            " AI is drafting a message…",
            Style::new().fg(p.accent),
        ));
    }
    lines.push(Line::styled(
        " Enter new line · Ctrl+S commit · Tab AI draft · Esc cancel",
        Style::new().fg(p.mute),
    ));
    popup(f, format!(" Commit · {} ", app.commit_box.stat), lines, p)
}

fn draw_trust(f: &mut Frame, what: &str, p: &Palette) -> Rect {
    let lines = vec![
        Line::styled(
            " This repository wants ezcode to run:",
            Style::new().fg(p.ink),
        ),
        Line::raw(""),
        Line::styled(format!("   {what}"), Style::new().fg(p.accent)),
        Line::raw(""),
        Line::styled(
            " It runs as you, with access to your files. Say yes only if you trust this repository.",
            Style::new().fg(p.dim),
        ),
        Line::styled(
            " ezcode asks again if the repository's .ezcode changes.",
            Style::new().fg(p.dim),
        ),
        Line::raw(""),
        Line::styled(
            " y trust this repository · n not now (format is skipped this session)",
            Style::new().fg(p.mute),
        ),
    ];
    popup(f, " Run the repository's formatter? ".into(), lines, p)
}

/// Keep approval disabled until the command and warnings have been paged to the end.
fn draw_run_ask(f: &mut Frame, ask: &mut crate::llm::RunAsk, p: &Palette) -> Rect {
    let width = popup_width(f.area()).saturating_sub(2) as usize;
    let room = width.saturating_sub(2).max(1);
    let folder = ask.read.as_deref().map(crate::tools::show_path);
    let place = match (&folder, ask.place.as_deref()) {
        (Some(f), _) => format!("Read outside the repository, in {f}"),
        (None, Some(place)) => place.to_string(),
        (None, None) => "Run in the repository root".to_string(),
    };
    let place = place.as_str();
    let mut body: Vec<_> = crate::chat::wrap(place, room)
        .into_iter()
        .map(|s| Line::styled(s, Style::new().fg(p.ink)))
        .collect();
    body.push(Line::raw(""));
    let mut row = String::new();
    let mut used = 0;
    for c in ask.cmd.chars() {
        let w = crate::editor::char_display_width(c);
        if used > 0 && used + w > room {
            body.push(Line::styled(
                std::mem::take(&mut row),
                Style::new().fg(p.accent),
            ));
            used = 0;
        }
        row.push(c);
        used += w;
    }
    body.push(Line::styled(row, Style::new().fg(p.accent)));
    for warning in &ask.warnings {
        body.extend(
            crate::chat::wrap(&format!("! {warning}"), room)
                .into_iter()
                .map(|s| Line::styled(s, Style::new().fg(p.bad))),
        );
    }
    let note = if folder.is_some() {
        "What it reads goes to your AI provider. Secret-looking files stay hidden."
    } else {
        "Runs as you, with access to your files and network. Tests and builds run repository code."
    };
    body.extend(
        crate::chat::wrap(note, room)
            .into_iter()
            .map(|s| Line::styled(s, Style::new().fg(p.dim))),
    );
    if let Some(prefix) = &ask.allow_all {
        let line = if folder.is_some() {
            format!("a also lets it read anything in {prefix} without asking until ezcode closes.")
        } else {
            format!("a also runs every `{prefix}` command without asking until ezcode closes.")
        };
        body.extend(
            crate::chat::wrap(&line, room)
                .into_iter()
                .map(|s| Line::styled(s, Style::new().fg(p.dim))),
        );
    }

    let footer = match (room >= 32, ask.allow_all.is_some()) {
        (true, true) if folder.is_some() => "↑/↓ scroll · n decline · y read · a allow folder",
        (true, true) => "↑/↓ scroll · n decline · y run · a allow all",
        (true, false) => "↑/↓ scroll · n decline · y run",
        (false, true) => "↑/↓ · n · y · a",
        (false, false) => "↑/↓ · n · y",
    };
    let pending = if room >= 32 {
        "↓ more · n decline · Ctrl-C stop"
    } else {
        "↓ more · n"
    };
    let footer_rows = crate::chat::wrap(footer, room)
        .len()
        .max(crate::chat::wrap(pending, room).len());
    let visible = usize::from(f.area().height.saturating_sub(4)).saturating_sub(footer_rows);
    ask.page_rows = visible;
    ask.max_scroll = body.len().saturating_sub(visible);
    ask.scroll = ask.scroll.min(ask.max_scroll);
    ask.can_approve = visible > 0 && width >= 8 && ask.scroll == ask.max_scroll;
    let mut lines: Vec<_> = body.into_iter().skip(ask.scroll).take(visible).collect();
    let footer = if ask.can_approve { footer } else { pending };
    lines.extend(
        crate::chat::wrap(footer, room)
            .into_iter()
            .map(|s| Line::styled(s, Style::new().fg(p.mute))),
    );
    let title = if folder.is_some() {
        " Read this file? "
    } else {
        " Run this command? "
    };
    popup(f, title.into(), lines, p)
}

fn draw_proposal(f: &mut Frame, app: &mut App, p: &Palette) -> Rect {
    let (prop, note) = &app.proposals[0];
    let mut body: Vec<Line<'static>> = vec![];
    if let Some(n) = note {
        body.push(Line::from(vec![
            Span::styled(" note  ", Style::new().fg(p.mute)),
            Span::styled(format!("{}:{}  ", n.path, n.line), Style::new().fg(p.mute)),
            Span::styled(n.text.clone(), Style::new().fg(p.ink)),
        ]));
        body.push(Line::raw(""));
    }
    for l in prop.old.lines() {
        body.push(Line::styled(
            format!(" - {}", crate::git::clean(l)),
            Style::new().fg(p.bad),
        ));
    }
    for l in prop.new.lines() {
        body.push(Line::styled(
            format!(" + {}", crate::git::clean(l)),
            Style::new().fg(p.ok),
        ));
    }
    let max_inner_h = f.area().height.saturating_sub(4) as usize;
    let body_cap = max_inner_h.saturating_sub(2).max(1);
    let scrollable = body.len() > body_cap;
    app.proposal_scrollable = scrollable;
    let max_scroll = body.len().saturating_sub(body_cap) as u16;
    app.proposal_scroll = app.proposal_scroll.min(max_scroll);
    let mut lines: Vec<Line<'static>> = body
        .into_iter()
        .skip(app.proposal_scroll as usize)
        .take(body_cap)
        .collect();
    lines.push(Line::raw(""));
    lines.push(Line::styled(
        if scrollable {
            " j/k scroll · y apply · n skip · Esc stop"
        } else {
            " y apply · n skip · Esc stop"
        },
        Style::new().fg(p.mute),
    ));
    let what = if prop.is_new_file() {
        "new file"
    } else {
        "edit"
    };
    let title = format!(" AI {what} 1 of {} — {} ", app.proposals.len(), prop.path);
    popup(f, title, lines, p)
}

/// Help sections: a title, then (keys, what they do). One key per row keeps it scannable.
const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "Move around",
        &[
            ("j k  ↑ ↓", "scroll, or move in the list"),
            ("Ctrl-d  Ctrl-u", "half a page down / up"),
            ("Space  PgDn  PgUp", "a page down / up"),
            ("g  G", "top / bottom"),
            ("h  l", "scroll sideways"),
            ("n  p", "next / previous hunk or change"),
            ("]  [", "next / previous file"),
            ("}  {", "next / previous unreviewed file"),
            ("Tab", "switch focus: list ↔ content"),
            ("f", "switch Diff ↔ Files"),
            ("/", "filter the file list"),
            ("S", "search changes / file (N / P, Esc clears)"),
        ],
    ),
    (
        "Review the diff",
        &[
            ("b  B", "change base: all, staged, unstaged, …"),
            ("c", "compare to a branch, tag or A..B"),
            ("H", "pick a commit or range from the log"),
            ("s", "unified ↔ side-by-side"),
            ("w", "ignore / show whitespace changes (-w)"),
            ("z  Z", "fold / unfold hunk, or all in file"),
            ("v", "mark the file reviewed"),
            ("y  u", "stage / unstage the hunk at the top"),
            ("Y", "stage / unstage the whole file"),
            ("V", "line mode: Space picks, y / u / x act"),
            ("x  X", "discard hunk / whole file (twice)"),
            ("Enter", "open the file at this line"),
        ],
    ),
    (
        "Notes and commit",
        &[
            ("m", "note on the line at the top"),
            ("M", "copy all notes (twice: clear them)"),
            (
                "L",
                "notes list: Space picks, a asks for edits, d deletes (twice)",
            ),
            ("C", "commit staged (Tab AI draft, Ctrl-S)"),
        ],
    ),
    (
        "AI",
        &[
            ("a", "ask the AI in the chat panel"),
            (
                "e",
                "explain diff / selected file lines / visible file window",
            ),
            ("Esc", "hide the AI panel"),
            ("E  Ctrl-E", "cycle AI reasoning effort"),
            ("R", "review: findings become notes"),
            ("y  n  Esc", "apply / skip / stop an AI edit"),
            ("U", "undo the last AI edit you applied"),
            ("1-9", "jump to a path:line in the answer"),
            ("Esc  Ctrl-C", "leave the input / cancel a run"),
            ("/review  /explain", "chat commands, plus /summary /clear"),
        ],
    ),
    (
        "Edit files",
        &[
            ("i", "edit at the current line"),
            ("Ctrl-S", "save (runs the formatter if set)"),
            ("Ctrl-F", "format with the repo's formatter"),
            ("Ctrl-Z  Ctrl-Y", "undo / redo"),
            ("x", "Files: discard unsaved edits (twice)"),
            ("Esc", "leave Edit mode"),
        ],
    ),
    (
        "App",
        &[
            ("Ctrl-T", "dark ↔ light theme"),
            ("Ctrl-R", "refresh"),
            ("?", "this help"),
            ("q  Q", "quit / quit without saving"),
            ("Ctrl-C", "quit (twice with unsaved edits), or stop the AI"),
        ],
    ),
];

const HELP_KEYS: usize = 19;

fn help_lines(sections: &[(&str, &[(&str, &str)])], p: &Palette) -> Vec<Line<'static>> {
    let mut out = vec![];
    for (i, (title, rows)) in sections.iter().enumerate() {
        if i > 0 {
            out.push(Line::raw(""));
        }
        out.push(Line::styled(
            format!(" {title}"),
            Style::new().fg(p.accent).bold(),
        ));
        for (keys, what) in rows.iter() {
            out.push(Line::from(vec![
                Span::styled(format!("   {keys:<HELP_KEYS$}"), Style::new().fg(p.ink)),
                Span::styled(what.to_string(), Style::new().fg(p.dim)),
            ]));
        }
    }
    out
}

fn draw_help(f: &mut Frame, scroll: &mut u16, p: &Palette) -> Rect {
    let area = f.area();
    // two columns when they fit side by side, else one that scrolls with j / k
    let split = 3;
    let (left, right) = (help_lines(&HELP[..split], p), help_lines(&HELP[split..], p));
    let col = 3 + HELP_KEYS as u16 + 44;
    let two = area.width >= col * 2 + 4;
    let body_h = if two {
        left.len().max(right.len())
    } else {
        left.len() + 1 + right.len()
    } as u16;
    let w = if two { col * 2 + 2 } else { col + 2 }.min(area.width);
    // border, a blank line above and below the body, then the hint
    let h = (body_h + 5).min(area.height);
    let r = Rect::new((area.width - w) / 2, (area.height - h) / 2, w, h);
    f.render_widget(Clear, r);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .title(Line::styled(" ezcode keys ", Style::new().fg(p.ink).bold()))
        .border_style(Style::new().fg(p.accent))
        .style(Style::new().bg(p.raised).fg(p.dim));
    let inner = block.inner(r);
    f.render_widget(block, r);
    let [_, body, _, hint] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(inner);
    let max = body_h.saturating_sub(body.height);
    *scroll = (*scroll).min(max);
    let more = if max > 0 {
        "j / k scroll · any other key closes"
    } else {
        "press any key to close"
    };
    f.render_widget(
        Paragraph::new(Line::styled(format!(" {more}"), Style::new().fg(p.mute))),
        hint,
    );
    if two {
        let [a, b] = Layout::horizontal([Constraint::Length(col), Constraint::Min(1)]).areas(body);
        f.render_widget(Paragraph::new(left).scroll((*scroll, 0)), a);
        f.render_widget(Paragraph::new(right).scroll((*scroll, 0)), b);
    } else {
        let mut all = left;
        all.push(Line::raw(""));
        all.extend(right);
        f.render_widget(Paragraph::new(all).scroll((*scroll, 0)), body);
    }
    r
}

fn md_line(l: &str, in_code: bool, p: &Palette) -> Line<'static> {
    if in_code {
        return Line::styled(format!(" {l}"), Style::new().fg(p.ink).bg(p.raised));
    }
    let t = l.trim_start();
    if t.starts_with('#') {
        return Line::styled(
            l.trim_start_matches('#').trim().to_string(),
            Style::new().fg(p.accent).bold(),
        );
    }
    let mut spans = vec![];
    for (i, part) in l.split('`').enumerate() {
        if i % 2 == 1 {
            spans.push(Span::styled(
                part.to_string(),
                Style::new().fg(p.accent).bg(p.raised),
            ));
        } else {
            spans.push(Span::styled(part.to_string(), Style::new().fg(p.ink)));
        }
    }
    Line::from(spans)
}

fn draw_reply(
    text: &str,
    item_index: usize,
    folds: &chat::CodeFolds,
    w: usize,
    p: &Palette,
    lines: &mut Vec<Line<'static>>,
    headers: &mut Vec<(usize, chat::BlockId)>,
) {
    let mut source = text.lines().enumerate();
    while let Some((line_no, raw)) = source.next() {
        let trimmed = raw.trim_start();
        let fence = trimmed.chars().next().filter(|c| matches!(c, '`' | '~'));
        let fence_len = trimmed.chars().take_while(|c| Some(*c) == fence).count();
        let proposal = trimmed.starts_with("@@@ EDIT ");
        if !proposal && fence_len < 3 {
            for l in chat::wrap(raw, w) {
                lines.push(md_line(&l, false, p));
            }
            continue;
        }
        let marker = &trimmed[..fence_len];
        let mut block = Vec::new();
        let mut closing = None;
        for (_, line) in source.by_ref() {
            let ends_block = if proposal {
                line.trim() == "@@@ END"
            } else {
                let end = line.trim();
                end.starts_with(marker) && end.chars().all(|c| Some(c) == fence)
            };
            if ends_block {
                closing = Some(line);
                break;
            }
            block.push(line);
        }
        let id = (item_index, line_no);
        let large = block.len() > 8
            || block
                .iter()
                .map(|l| {
                    l.chars()
                        .map(|c| {
                            if c == '\t' {
                                4
                            } else {
                                crate::editor::char_display_width(c)
                            }
                        })
                        .sum::<usize>()
                        .div_ceil(w.saturating_sub(1).max(8))
                        .max(1)
                })
                .sum::<usize>()
                > 8;
        if large {
            headers.push((lines.len(), id));
            let expanded = folds.expanded.contains(&id);
            let action = if expanded { "Hide" } else { "Show" };
            let label = if proposal {
                trimmed.trim_start_matches("@@@ EDIT ")
            } else {
                trimmed[fence_len..]
                    .split_whitespace()
                    .next()
                    .unwrap_or("code")
            };
            let prefix = if folds.selected == Some(id) { "> " } else { "" };
            lines.push(Line::styled(
                format!("{prefix}{action} {label} · {} lines", block.len()),
                Style::new().fg(p.accent).underlined(),
            ));
            if !expanded {
                continue;
            }
        }
        if proposal {
            lines.push(md_line(raw, true, p));
        }
        for line in block {
            for l in chat::wrap_code(line, w.saturating_sub(1)) {
                lines.push(md_line(&l, true, p));
            }
        }
        if proposal && let Some(end) = closing {
            lines.push(md_line(end, true, p));
        }
    }
}

fn draw_chat(f: &mut Frame, app: &mut App, area: Rect) {
    let p = app.palette();
    let c = &app.chat;
    let model = c
        .cfg
        .as_ref()
        .map(|c| c.model.clone())
        .unwrap_or_else(|| "not configured".into());
    let (effort_title, effort_cols) = if let Some(cfg) = &c.cfg
        && area.width >= 26
    {
        let (eff_name, filled) = chat::effort_meter(cfg.reasoning_effort.as_deref());
        let label = if area.width >= 48 { " effort " } else { " " };
        let lit = "━".repeat(filled);
        let unlit = "─".repeat(4 - filled);
        let val = format!(" {eff_name} ");
        let w = (label.len() + 4 + val.len()) as u16;
        let x1 = area.right().saturating_sub(1);
        let x0 = x1.saturating_sub(w);
        let lit_style = if filled == 4 {
            Style::new().fg(p.accent).bold()
        } else {
            Style::new().fg(p.accent)
        };
        let val_style = if filled == 0 {
            Style::new().fg(p.mute)
        } else if filled == 4 {
            Style::new().fg(p.accent).bold()
        } else {
            Style::new().fg(p.accent)
        };
        let line = Line::from(vec![
            Span::styled(label, Style::new().fg(p.mute)),
            Span::styled(lit, lit_style),
            Span::styled(unlit, Style::new().fg(p.mute)),
            Span::styled(val, val_style),
        ]);
        (Some(line), Some((x0, x1)))
    } else {
        (None, None)
    };
    let max_model_w = (area.width as usize)
        .saturating_sub(10 + effort_cols.map_or(0, |(x0, x1)| (x1 - x0) as usize))
        .max(4);
    let model_fit: String = model.chars().take(max_model_w).collect();
    let mut title = Line::from(vec![
        Span::styled(" AI ", Style::new().fg(p.ink).bold()),
        Span::styled(format!("· {model_fit} "), Style::new().fg(p.mute)),
    ]);
    // on an ezllm gateway: say so, with what this run of ezcode has cost
    if let Some(ez) = c.cfg.as_ref().and_then(crate::ezllm::label)
        && area.width as usize >= 26 + model_fit.chars().count() + ez.len()
    {
        title.push_span(Span::styled(format!("· {ez} "), Style::new().fg(p.mute)));
    }
    let mut block = pane_block(title, c.typing, p.surface, p);
    if let Some(et) = effort_title {
        block = block.title_top(et.right_aligned());
    }
    // context gauge: how full the model's window was on the newest request (`~` estimates
    // it from the history). Past `ai_compact_at`, where ezcode compacts, it turns to a
    // warning.
    if let Some(cfg) = &c.cfg
        && area.width >= 30
    {
        const CELLS: u64 = 8;
        let (used, estimated) = chat::context_use(c);
        let context = crate::ezllm::context(cfg);
        let window = (context as u64).max(1);
        let filled = used.saturating_mul(CELLS).div_ceil(window).min(CELLS) as usize;
        let color = if used >= window {
            p.bad
        } else if used.saturating_mul(100) > window.saturating_mul(cfg.compact_at as u64) {
            p.warn
        } else {
            p.accent
        };
        let label = if area.width >= 48 { " context " } else { " " };
        let val = format!(
            " {}{}/{} ",
            if estimated { "~" } else { "" },
            crate::llm::tokens_short(used),
            crate::llm::context_label(context)
        );
        let gauge = Line::from(vec![
            Span::styled(label, Style::new().fg(p.mute)),
            Span::styled("━".repeat(filled), Style::new().fg(color)),
            Span::styled("─".repeat(CELLS as usize - filled), Style::new().fg(p.mute)),
            Span::styled(val, Style::new().fg(if used == 0 { p.mute } else { color })),
        ]);
        block = block.title_bottom(gauge.right_aligned());
    }
    let inner = area.inner(Margin::new(1, 1));
    f.render_widget(block, area);
    app.chat.effort_cols = effort_cols;
    let slash = if app.chat.typing && !app.chat.busy {
        chat::slash_matches(&app.chat.input)
    } else {
        Vec::new()
    };
    let max_menu_rows = inner.height.saturating_sub(4) as usize;
    let menu_rows = if max_menu_rows == 0 {
        0
    } else {
        slash.len().min(max_menu_rows)
    };
    let (log, menu, input) = if menu_rows > 0 {
        let [log, menu, input] = Layout::vertical([
            Constraint::Min(1),
            Constraint::Length(menu_rows as u16 + 1),
            Constraint::Length(2),
        ])
        .areas(inner);
        (log, Some(menu), input)
    } else {
        let [log, input] =
            Layout::vertical([Constraint::Min(1), Constraint::Length(2)]).areas(inner);
        (log, None, input)
    };
    app.chat.rect = area;
    let c = &app.chat;
    let w = log.width as usize;
    let mut lines: Vec<Line<'static>> = vec![];
    let mut ref_start = None;
    if c.items.is_empty() {
        let can_run = c.cfg.as_ref().is_some_and(|a| a.run_commands);
        let hint = if can_run {
            "Ask about the code or the diff. Try /review, /explain, /summary, and /clear to start over. The AI can read files, search and inspect git history, and run commands such as tests after you press y."
        } else {
            "Ask about the code or the diff. Try /review, /explain, /summary, and /clear to start over. The AI can read files, search and inspect git history (read-only)."
        };
        for l in chat::wrap(hint, w) {
            lines.push(Line::styled(l, Style::new().fg(p.mute)));
        }
    }
    let mut headers = Vec::new();
    for (item_index, it) in c.items.iter().enumerate() {
        if !lines.is_empty() {
            lines.push(Line::raw(""));
        }
        match it {
            Item::User(t) => {
                for (i, l) in chat::wrap(t, w.saturating_sub(2)).into_iter().enumerate() {
                    lines.push(Line::styled(
                        format!("{}{l}", if i == 0 { "› " } else { "  " }),
                        Style::new().fg(p.accent).bold(),
                    ));
                }
            }
            Item::Assistant(t) => {
                draw_reply(t, item_index, &c.folds, w, p, &mut lines, &mut headers);
            }
            Item::Tool(t) => {
                lines.pop();
                for l in chat::wrap(&format!("⚙ {t}"), w) {
                    lines.push(Line::styled(l, Style::new().fg(p.mute)));
                }
            }
            Item::Error(t) => {
                for l in chat::wrap(&format!("✗ {t}"), w) {
                    lines.push(Line::styled(l, Style::new().fg(p.bad)));
                }
            }
            Item::Info(t) => {
                for l in t.lines() {
                    for l in chat::wrap(l, w) {
                        lines.push(Line::styled(l, Style::new().fg(p.warn)));
                    }
                }
            }
        }
    }
    if c.busy {
        let frames = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        let i = (c.started.elapsed().as_millis() / 100) as usize % frames.len();
        // after a few quiet seconds, show how long this wait has lasted, so a model that
        // thinks for minutes does not look frozen
        let quiet = c.last_ev.elapsed().as_secs();
        let waited = match quiet {
            0..5 => String::new(),
            5..60 => format!(" {quiet}s"),
            _ => format!(" {}m {:02}s", quiet / 60, quiet % 60),
        };
        lines.push(Line::styled(
            format!(
                "{} thinking…{waited} · Enter answers now · Ctrl-C cancels",
                frames[i]
            ),
            Style::new().fg(p.warn),
        ));
    } else if !c.refs.is_empty() {
        lines.push(Line::raw(""));
        ref_start = Some(lines.len());
        for (i, (path, n)) in c.refs.iter().enumerate() {
            lines.push(Line::from(vec![
                Span::styled(format!("[{}] ", i + 1), Style::new().fg(p.warn).bold()),
                Span::styled(
                    format!("{path}:{n}"),
                    Style::new().fg(p.accent).underlined(),
                ),
            ]));
        }
    }
    let h = log.height as usize;
    let max_up = lines.len().saturating_sub(h);
    let up = c
        .folds
        .reveal
        .and_then(|id| headers.iter().find(|h| h.1 == id))
        .map_or(c.scroll.min(max_up), |(row, _)| max_up.saturating_sub(*row));
    app.chat.folds.reveal = None;
    app.chat.folds.blocks = headers.iter().map(|h| h.1).collect();
    app.chat.scroll = up;
    let start = lines.len().saturating_sub(h + up);
    app.chat.folds.rows = headers
        .iter()
        .filter(|(row, _)| (start..start + h).contains(row))
        .map(|(row, id)| (log.y + (row - start) as u16, *id))
        .collect();
    let shown: Vec<Line> = lines.into_iter().skip(start).take(h).collect();
    app.chat.ref_rows = ref_start
        .map(|r0| {
            (0..app.chat.refs.len())
                .filter(|i| (start..start + h).contains(&(r0 + i)))
                .map(|i| (log.y + (r0 + i - start) as u16, i))
                .collect()
        })
        .unwrap_or_default();
    f.render_widget(
        Paragraph::new(shown).style(Style::new().bg(p.surface).fg(p.ink)),
        log,
    );

    if let Some(menu_area) = menu {
        let sel = app.chat.slash_sel.min(slash.len() - 1);
        app.chat.slash_sel = sel;
        let top = sel
            .saturating_sub(menu_rows - 1)
            .min(slash.len() - menu_rows);
        let mw = menu_area.width as usize;
        let mut menu_lines = Vec::with_capacity(menu_rows + 1);
        let title = "─ commands · ↑↓ move · Tab fill · Enter ";
        let title_fit: String = title.chars().take(mw).collect();
        let pad = mw.saturating_sub(disp_width(&title_fit));
        menu_lines.push(Line::styled(
            format!("{title_fit}{}", "─".repeat(pad)),
            Style::new().fg(p.mute).bg(p.surface),
        ));
        let mut rows = Vec::with_capacity(menu_rows);
        let show_arg = mw >= 44;
        let col_w: usize = if show_arg { 18 } else { 15 };
        for (off, (idx, cmd)) in slash
            .iter()
            .enumerate()
            .skip(top)
            .take(menu_rows)
            .enumerate()
        {
            rows.push((menu_area.y + 1 + off as u16, idx));
            let cur = idx == sel;
            let mark = if cur { " ▸ " } else { "   " };
            let mut cmd_style = Style::new().fg(p.accent).bold();
            let mut arg_style = Style::new().fg(p.mute);
            let mut desc_style = Style::new().fg(if cur { p.ink } else { p.dim });
            if cur {
                cmd_style = cmd_style.add_modifier(Modifier::UNDERLINED);
                arg_style = arg_style.add_modifier(Modifier::UNDERLINED);
                desc_style = desc_style.add_modifier(Modifier::UNDERLINED);
            }
            let arg_part = if show_arg && !cmd.arg.is_empty() {
                format!(" {}", cmd.arg)
            } else {
                String::new()
            };
            let used_left = cmd.name.len() + arg_part.len();
            let gap = " ".repeat(col_w.saturating_sub(used_left).max(1));
            let desc_cap = mw.saturating_sub(3 + used_left + gap.len());
            let desc: String = cmd.desc.chars().take(desc_cap).collect();
            let mut spans = vec![
                Span::styled(mark, Style::new().fg(p.accent).bold()),
                Span::styled(cmd.name, cmd_style),
            ];
            if !arg_part.is_empty() {
                spans.push(Span::styled(arg_part, arg_style));
            }
            spans.push(Span::raw(gap));
            spans.push(Span::styled(desc, desc_style));
            menu_lines.push(Line::from(spans));
        }
        app.chat.slash_rows = rows;
        f.render_widget(
            Paragraph::new(menu_lines).style(Style::new().bg(p.raised).fg(p.ink)),
            menu_area,
        );
    } else {
        app.chat.slash_rows.clear();
    }

    app.chat.input_row = input.y + 1;
    let c = &app.chat;
    let [sep, line] = Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(input);
    f.render_widget(
        Paragraph::new(if menu.is_some() || c.folds.blocks.is_empty() {
            "─".repeat(sep.width as usize)
        } else if c.typing {
            "Ctrl-O show/hide · Tab next block".into()
        } else {
            "Click code or press a for keys".into()
        })
        .style(Style::new().fg(p.mute).bg(if menu.is_some() {
            p.raised
        } else {
            p.surface
        })),
        sep,
    );
    let cap = line.width.saturating_sub(3) as usize;
    let tail = tail_fit(&c.input, cap);
    let l = if c.typing {
        Line::from(vec![
            Span::styled("› ", Style::new().fg(p.accent).bold()),
            Span::styled(tail, Style::new().fg(p.ink)),
            Span::styled("█", Style::new().fg(p.accent)),
        ])
    } else {
        Line::styled("  press a to ask", Style::new().fg(p.mute))
    };
    f.render_widget(
        Paragraph::new(l).style(Style::new().bg(p.raised).fg(p.ink)),
        line,
    );
}

#[cfg(test)]
mod tests;
