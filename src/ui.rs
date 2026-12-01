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
    let lw = (f.area().width / 4).clamp(26, 48);
    if app.chat.open {
        let cw = (f.area().width * 2 / 5).clamp(36, 80);
        let [list, content, chat] = Layout::horizontal([
            Constraint::Length(lw),
            Constraint::Min(10),
            Constraint::Length(cw),
        ])
        .areas(body);
        draw_list(f, app, list);
        draw_content(f, app, content);
        draw_chat(f, app, chat);
    } else {
        let [list, content] =
            Layout::horizontal([Constraint::Length(lw), Constraint::Min(10)]).areas(body);
        draw_list(f, app, list);
        draw_content(f, app, content);
    }
    draw_footer(f, app, foot);
    if app.committing {
        draw_commit(f, app, p);
    } else if let Some((what, _)) = &app.trust_ask {
        draw_trust(f, what, p);
    } else if !app.proposals.is_empty() {
        draw_proposal(f, app, p);
    } else if app.notes_open {
        draw_notes(f, app, p);
    }
    if app.help {
        draw_help(f, p);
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
    for pair in &pairs[..split] {
        if len(pair) > room {
            break;
        }
        room -= len(pair);
        shown.push(*pair);
    }
    shown.extend_from_slice(&pairs[split..]);
    let mut out = vec![Span::raw(" ")];
    for (i, (k, label)) in shown.iter().enumerate() {
        if i > 0 {
            out.push(Span::styled("  ", Style::new().fg(p.mute)));
        }
        out.push(Span::styled(*k, Style::new().fg(p.dim).bold()));
        out.push(Span::styled(format!(" {label}"), Style::new().fg(p.mute)));
    }
    Line::from(out)
}

fn draw_footer(f: &mut Frame, app: &App, area: Rect) {
    let p = app.palette();
    let line = if let Some(n) = &app.noting {
        Line::from(vec![
            Span::styled(
                format!(" note {}:{} ", n.path, n.line),
                Style::new().fg(p.accent).bold(),
            ),
            Span::styled(app.note_input.clone(), Style::new().fg(p.ink)),
            Span::styled("█", Style::new().fg(p.accent)),
            Span::styled(
                "   Enter saves · empty removes · Esc",
                Style::new().fg(p.dim),
            ),
        ])
    } else if app.searching {
        Line::from(vec![
            Span::styled(" search ", Style::new().fg(p.accent).bold()),
            Span::styled(app.search_input.clone(), Style::new().fg(p.ink)),
            Span::styled("█", Style::new().fg(p.accent)),
            Span::styled(
                "   in this file · Enter finds · Esc",
                Style::new().fg(p.dim),
            ),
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
        Line::from(vec![
            Span::styled(" compare ", Style::new().fg(p.accent).bold()),
            Span::styled(app.compare_input.clone(), Style::new().fg(p.ink)),
            Span::styled("█", Style::new().fg(p.accent)),
            Span::styled(hint, Style::new().fg(color)),
        ])
    } else if app.filtering {
        Line::from(vec![
            Span::styled(" /", Style::new().fg(p.accent).bold()),
            Span::styled(app.filter.clone(), Style::new().fg(p.ink)),
            Span::styled("█", Style::new().fg(p.accent)),
        ])
    } else if !app.msg.is_empty() {
        Line::styled(format!(" {}", app.msg), Style::new().fg(p.warn))
    } else if app.line_mode {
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
                "   n / N next / previous match · Esc clears",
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
                    ("v", "reviewed"),
                    ("m", "note"),
                    ("S", "search"),
                    ("b/c", "view/compare"),
                    ("L", "notes"),
                    ("s", "split"),
                    ("C", "commit"),
                    ("i", "edit"),
                    ("a", "AI"),
                    ("t", theme_lbl),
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
                    ("F", "format"),
                    ("Ctrl-S", "save"),
                    ("n/p", "change"),
                    ("[/]", "file"),
                    ("f", "diff"),
                    ("a", "AI"),
                    ("t", theme_lbl),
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
            let avail = w.saturating_sub(stat.chars().count() + 4);
            let path = fit_path(&fd.path, avail);
            let pad = avail.saturating_sub(path.chars().count());
            let (dir, base) = match path.rsplit_once('/') {
                Some((d, b)) => (format!("{d}/"), b.to_string()),
                None => (String::new(), path.clone()),
            };
            let tone = if seen {
                Style::new().fg(p.mute)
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
        for i in app.visible_all() {
            let path_str = &app.all[i];
            let changed = app.files.iter().any(|f| f.path == *path_str);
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
    let n = p.chars().count();
    if n <= max || max < 4 {
        return p.to_string();
    }
    let tail: String = p.chars().skip(n - (max - 1)).collect();
    format!("…{tail}")
}

fn draw_content(f: &mut Frame, app: &mut App, area: Rect) {
    let p = app.palette();
    let focused = app.focus == Focus::Content;
    let inner = area.inner(Margin::new(1, 1));
    app.content_rect = inner;
    app.view_h = inner.height as usize;
    app.view_w = inner.width as usize;
    let title = content_title(app, p);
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
    if app.editing
        && app.view == View::Files
        && let Some(o) = &app.open
        && o.buf.row >= app.scroll
        && o.buf.row < app.scroll + h
    {
        let vcol = o.buf.visual_col();
        if vcol >= app.hscroll {
            let cx = inner.x + 8 + (vcol - app.hscroll) as u16;
            let cy = inner.y + (o.buf.row - app.scroll) as u16;
            if cx < inner.x + inner.width && cy < inner.y + inner.height {
                f.set_cursor_position((cx, cy));
            }
        }
    }
    if app.content_len() == 0 {
        let m = if app.view == View::Diff {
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
    let pct = ((app.scroll + 1).min(total) * 100) / total;
    Some(Line::styled(format!(" {pct}% "), Style::new().fg(p.mute)))
}

fn content_title(app: &App, p: &Palette) -> Line<'static> {
    match app.view {
        View::Diff => match app.cur_diff() {
            Some(fd) => {
                let mut s = vec![Span::styled(
                    format!(" {} ", fd.path),
                    Style::new().fg(p.ink).bold(),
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
                    Style::new().fg(p.ink).bold(),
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
    let mut idx = 0usize;
    let mut taken = 0usize;
    let style = |fg: Color, em: bool| Style::new().fg(fg).bg(if em { ebg } else { bg });
    'outer: for (fg, t) in segs {
        for ch in t.chars() {
            if idx >= skip {
                if taken >= width {
                    break 'outer;
                }
                let em = emph.is_some_and(|(a, b)| idx >= a && idx < b);
                if run_key != Some((*fg, em)) {
                    if let Some((c, e)) = run_key {
                        out.push(Span::styled(std::mem::take(&mut run), style(c, e)));
                    }
                    run_key = Some((*fg, em));
                }
                run.push(ch);
                taken += 1;
            }
            idx += 1;
        }
    }
    if let Some((c, e)) = run_key {
        out.push(Span::styled(run, style(c, e)));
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

fn num(n: Option<u32>, w: usize) -> String {
    n.map_or(" ".repeat(w), |n| format!("{n:>w$}"))
}

fn diff_lines(app: &App, h: usize, w: usize, p: &Palette) -> Vec<Line<'static>> {
    let Some(fd) = app.cur_diff() else {
        return vec![];
    };
    let hits: std::collections::HashSet<usize> = app.search_rows().into_iter().collect();
    let active = app.active_hunk();
    let mut out = vec![];
    for (i, row) in app.rows.iter().enumerate().skip(app.scroll).take(h) {
        let num_fg = if hits.contains(&i) { p.accent } else { p.mute };
        let row_hunk = match row {
            Row::Hunk(h) | Row::Line(h, _) => Some(*h),
            Row::Pair(a, b) => a.or(*b).map(|(h, _)| h),
            Row::Msg(_) => None,
        };
        let on = row_hunk.is_some() && row_hunk == active;
        out.push(match row {
            Row::Msg(m) => Line::styled(format!(" {m}"), Style::new().fg(p.mute).bg(p.surface)),
            Row::Hunk(hi) => {
                let t = &fd.hunks[*hi].header;
                let mut s = format!("{}{t}", if on { '▶' } else { ' ' });
                s.push_str(&" ".repeat(w.saturating_sub(s.chars().count())));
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
                        format!("{} {} ", num(l.old, 5), num(l.new, 5)),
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
                    w.saturating_sub(14),
                    (bg, ebg),
                    p.dim,
                ));
                let picked = app.line_mode && on && app.line_picked.contains(li);
                let mark = match (picked, on) {
                    (true, _) => Some(("✓", p.ok)),
                    (false, true) => Some(("▎", p.accent)),
                    _ => None,
                };
                let mut v = with_mark(v, mark);
                if app.line_mode && i == app.line_cursor {
                    for s in &mut v {
                        s.style = s.style.add_modifier(Modifier::UNDERLINED);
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
    let code_w = width.saturating_sub(8);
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
    let mut v = vec![
        Span::styled(
            format!("{} {sign}", num(n, 5)),
            Style::new().fg(num_fg).bg(bg),
        ),
        note_mark(app.noted(&fd.path, l), bg, p),
    ];
    v.extend(spans(&l.hl, &l.text, l.emph, hs, code_w, (bg, ebg), p.dim));
    v
}

fn file_lines(app: &App, h: usize, w: usize, p: &Palette) -> Vec<Line<'static>> {
    let Some(o) = &app.open else { return vec![] };
    let hits: std::collections::HashSet<usize> = app.search_rows().into_iter().collect();
    let mut out = vec![];
    for (i, segs) in o.lines.iter().enumerate().skip(app.scroll).take(h) {
        let num_fg = if hits.contains(&i) { p.accent } else { p.mute };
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

fn popup(f: &mut Frame, title: String, lines: Vec<Line<'static>>, p: &Palette) {
    let area = f.area();
    let w = 100
        .min(area.width.saturating_sub(4))
        .max(20.min(area.width));
    let h = (lines.len() as u16 + 2)
        .min(area.height.saturating_sub(2))
        .max(3.min(area.height));
    let r = Rect::new((area.width - w) / 2, (area.height - h) / 2, w, h);
    f.render_widget(Clear, r);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .title(Line::styled(title, Style::new().fg(p.ink).bold()))
        .border_style(Style::new().fg(p.accent))
        .style(Style::new().bg(p.raised).fg(p.dim));
    f.render_widget(Paragraph::new(lines).block(block), r);
}

fn draw_notes(f: &mut Frame, app: &App, p: &Palette) {
    let mut lines: Vec<Line<'static>> = vec![];
    if app.notes.is_empty() {
        lines.push(Line::styled(
            " no notes yet — m adds one on the line at the top",
            Style::new().fg(p.mute),
        ));
    }
    for (i, n) in app.notes.iter().enumerate() {
        let cur = i == app.notes_sel;
        let pick = if app.notes_picked.contains(&i) {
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
    let picked = app.notes_picked.len();
    let title = if picked > 0 {
        format!(" Notes {} · {picked} picked ", app.notes.len())
    } else {
        format!(" Notes {} ", app.notes.len())
    };
    popup(f, title, lines, p);
}

fn draw_commit(f: &mut Frame, app: &App, p: &Palette) {
    let mut lines: Vec<Line<'static>> = vec![];
    let input: Vec<&str> = app.commit_input.split('\n').collect();
    for (i, l) in input.iter().enumerate() {
        let mut v = vec![Span::styled(format!(" {l}"), Style::new().fg(p.ink))];
        if i == input.len() - 1 {
            v.push(Span::styled("█", Style::new().fg(p.accent)));
        }
        lines.push(Line::from(v));
    }
    lines.push(Line::raw(""));
    if app.drafting {
        lines.push(Line::styled(
            " AI is drafting a message…",
            Style::new().fg(p.accent),
        ));
    }
    lines.push(Line::styled(
        " Enter new line · Ctrl+S commit · Tab AI draft · Esc cancel",
        Style::new().fg(p.mute),
    ));
    popup(f, format!(" Commit · {} ", app.commit_stat), lines, p);
}

fn draw_trust(f: &mut Frame, what: &str, p: &Palette) {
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
    popup(f, " Run the repository's formatter? ".into(), lines, p);
}

fn draw_proposal(f: &mut Frame, app: &App, p: &Palette) {
    let (prop, note) = &app.proposals[0];
    let mut lines: Vec<Line<'static>> = vec![];
    if let Some(n) = note {
        lines.push(Line::from(vec![
            Span::styled(" note  ", Style::new().fg(p.mute)),
            Span::styled(format!("{}:{}  ", n.path, n.line), Style::new().fg(p.mute)),
            Span::styled(n.text.clone(), Style::new().fg(p.ink)),
        ]));
        lines.push(Line::raw(""));
    }
    for l in prop.old.lines() {
        lines.push(Line::styled(
            format!(" - {}", crate::git::clean(l)),
            Style::new().fg(p.bad),
        ));
    }
    for l in prop.new.lines() {
        lines.push(Line::styled(
            format!(" + {}", crate::git::clean(l)),
            Style::new().fg(p.ok),
        ));
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(
        " y apply · n skip · Esc stop",
        Style::new().fg(p.mute),
    ));
    let title = format!(" AI edit 1 of {} — {} ", app.proposals.len(), prop.path);
    popup(f, title, lines, p);
}

fn draw_help(f: &mut Frame, p: &Palette) {
    let text = "\
 Navigation
   j/k ↑/↓      scroll (or move in list when list focused)
   Ctrl-d/u     half page      Space/PgDn/PgUp   page
   g / G        top / bottom   h/l  horizontal scroll
   n / p        next / previous hunk (diff) or change (file)
   ] / [        next / previous file  (also J / K)
   S            search this file; then n / N next / previous match, Esc clears
   Tab          focus list <-> content
 Diff
   b / B        cycle base: all vs HEAD, staged, unstaged, last commit, branch
   c            compare to a branch, tag or A..B range (Tab completes)
   s            unified <-> side-by-side
   v            mark file reviewed (resets if the file changes again)
   y / u        stage / unstage the hunk at the top of the view
   V            line mode: Space picks lines, then y / u / x act on just those
   x            discard that hunk (press twice; cannot be undone)
   m / M        note on the line at the top / copy all notes for your agent
   L            notes list: pick notes, a asks the AI for edits you accept with y
   C            commit what you staged (Tab: AI draft · Ctrl+S: commit)
   U            undo the last AI edit you applied (if the file has not changed since)
                (R review adds AI notes; edits proposed in chat also ask y / n)
   Enter        open file at cursor line   i  open & edit at cursor line
 Editing & Formatting (Prettier, Biome, rustfmt, gofmt, ruff, custom)
   i            enter Edit mode (Esc leaves Edit mode)
   Ctrl-S       save file (preserves CRLF/LF; runs formatter if format_on_save=true)
   Ctrl-F / F   format buffer (auto-detects biome/prettier/rustfmt or config)
   Ctrl-Z / Y   undo / redo      click in editor to place cursor
 AI & Appearance
   a / A        ask AI (chat panel) / toggle panel   e explain   R review
   1-9          jump to path:line refs in the AI's answer
   /review /explain /summary /clear   chat commands; Esc leaves input, Ctrl-C cancels
   t            toggle dark / light theme
   f            switch Diff <-> Files    /  filter list    r refresh    q/Q quit

 press any key";
    let area = f.area();
    let lines = text.lines().count() as u16 + 2;
    let (w, h) = (84.min(area.width), lines.min(area.height));
    let r = Rect::new((area.width - w) / 2, (area.height - h) / 2, w, h);
    f.render_widget(Clear, r);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .title(Line::styled(" ezcode help ", Style::new().fg(p.ink).bold()))
        .border_style(Style::new().fg(p.accent))
        .style(Style::new().bg(p.raised).fg(p.dim));
    f.render_widget(Paragraph::new(text).block(block), r);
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

fn draw_chat(f: &mut Frame, app: &mut App, area: Rect) {
    let p = app.palette();
    let c = &app.chat;
    let model = c
        .cfg
        .as_ref()
        .map(|c| c.model.clone())
        .unwrap_or_else(|| "not configured".into());
    let title = Line::from(vec![
        Span::styled(" AI ", Style::new().fg(p.ink).bold()),
        Span::styled(format!("· {model} "), Style::new().fg(p.mute)),
    ]);
    let block = pane_block(title, c.typing, p.surface, p);
    let inner = area.inner(Margin::new(1, 1));
    f.render_widget(block, area);
    let [log, input] = Layout::vertical([Constraint::Min(1), Constraint::Length(2)]).areas(inner);
    app.chat.rect = area;
    let c = &app.chat;
    let w = log.width as usize;
    let mut lines: Vec<Line<'static>> = vec![];
    if c.items.is_empty() {
        for l in chat::wrap(
            "Ask about the code or the diff. Try /review, /explain, /summary. The AI can read files, search and inspect git history (read-only).",
            w,
        ) {
            lines.push(Line::styled(l, Style::new().fg(p.mute)));
        }
    }
    for it in &c.items {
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
                let mut code = false;
                for raw in t.lines() {
                    if raw.trim_start().starts_with("```") {
                        code = !code;
                        continue;
                    }
                    for l in chat::wrap(raw, w) {
                        lines.push(md_line(&l, code, p));
                    }
                }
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
        lines.push(Line::styled(
            format!("{} thinking… Esc/Ctrl-C cancels", frames[i]),
            Style::new().fg(p.warn),
        ));
    } else if !c.refs.is_empty() {
        lines.push(Line::raw(""));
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
    let up = c.scroll.min(max_up);
    app.chat.scroll = up;
    let start = lines.len().saturating_sub(h + up);
    let shown: Vec<Line> = lines.into_iter().skip(start).take(h).collect();
    f.render_widget(
        Paragraph::new(shown).style(Style::new().bg(p.surface).fg(p.ink)),
        log,
    );

    let c = &app.chat;
    let [sep, line] = Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(input);
    f.render_widget(
        Paragraph::new("─".repeat(sep.width as usize)).style(Style::new().fg(p.line).bg(p.surface)),
        sep,
    );
    let cap = line.width.saturating_sub(3) as usize;
    let n = c.input.chars().count();
    let tail: String = c.input.chars().skip(n.saturating_sub(cap)).collect();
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
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use std::process::Command;

    fn sh(dir: &std::path::Path, args: &[&str]) {
        let s = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .output()
            .unwrap();
        assert!(s.status.success(), "{args:?}");
    }

    fn screen(t: &Terminal<TestBackend>) -> String {
        let b = t.backend().buffer();
        let w = b.area.width as usize;
        b.content()
            .chunks(w)
            .map(|r| r.iter().map(|c| c.symbol()).collect::<String>() + "\n")
            .collect()
    }

    #[test]
    fn renders_diff_split_and_files() {
        let d = std::env::temp_dir().join(format!("ezcode-t-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, &["init", "-q"]);
        std::fs::write(d.join("a.rs"), "fn main() {\n    let x = 1;\n}\n").unwrap();
        sh(&d, &["add", "."]);
        sh(&d, &["commit", "-qm", "init"]);
        std::fs::write(
            d.join("a.rs"),
            "fn main() {\n    let x = 2;\n    println!(\"hi\");\n}\n",
        )
        .unwrap();
        std::fs::write(d.join("new.txt"), "untracked\n").unwrap();

        let mut app = App::new(d.clone());
        let mut t = Terminal::new(TestBackend::new(110, 20)).unwrap();
        t.draw(|f| draw(f, &mut app)).unwrap();
        let s = screen(&t);
        assert!(s.contains("a.rs") && s.contains("new.txt"), "{s}");
        assert!(s.contains("let x = 2;") && s.contains("let x = 1;"), "{s}");
        assert!(s.contains("+2 -1"), "{s}");

        app.key(ratatui::crossterm::event::KeyCode::Char('s').into());
        t.draw(|f| draw(f, &mut app)).unwrap();
        assert!(screen(&t).contains("│"));

        app.key(ratatui::crossterm::event::KeyCode::Enter.into());
        t.draw(|f| draw(f, &mut app)).unwrap();
        let s = screen(&t);
        assert!(app.view == View::Files && s.contains("println!"), "{s}");
        println!("{s}");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn renders_chat_panel_and_jumps_to_ref() {
        let d = std::env::temp_dir().join(format!("ezcode-c-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, &["init", "-q"]);
        std::fs::write(d.join("a.rs"), "one\ntwo\nthree\n").unwrap();
        sh(&d, &["add", "."]);
        sh(&d, &["commit", "-qm", "init"]);
        std::fs::write(d.join("a.rs"), "one\n2\nthree\n").unwrap();
        let mut app = App::new(d.clone());
        app.chat.open = true;
        app.chat.items.push(Item::User("why?".into()));
        app.chat.items.push(Item::Tool("read a.rs".into()));
        app.chat.items.push(Item::Assistant(
            "It changes `a.rs:2`.\n```\ncode\n```".into(),
        ));
        app.chat.refs = chat::extract_refs("a.rs:2", &app.all);
        let mut t = Terminal::new(TestBackend::new(120, 20)).unwrap();
        t.draw(|f| draw(f, &mut app)).unwrap();
        let s = screen(&t);
        assert!(
            s.contains("AI ·")
                && s.contains("› why?")
                && s.contains("⚙ read a.rs")
                && s.contains("[1] a.rs:2"),
            "{s}"
        );
        app.key(ratatui::crossterm::event::KeyCode::Char('1').into());
        assert!(app.view == View::Files);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn edits_formats_and_saves_file() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let d = std::env::temp_dir().join(format!("ezcode-ed-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, &["init", "-q"]);
        std::fs::write(d.join("note.txt"), "hello\n").unwrap();
        std::fs::write(d.join(".ezcode"), "format.txt = tr a-z A-Z\n").unwrap();
        sh(&d, &["add", "."]);
        sh(&d, &["commit", "-qm", "init"]);

        let trust = d.with_extension("trusted-repos");
        let mut app = App::new(d.clone());
        app.trust_path = Some(trust.clone());
        app.key(KeyCode::Char('f').into()); // switch to Files
        // select note.txt
        let idx = app
            .visible_all()
            .iter()
            .position(|&i| app.all[i] == "note.txt")
            .unwrap();
        app.select(idx);
        app.key(KeyCode::Char('i').into()); // enter Edit mode
        assert!(app.editing);
        app.key(KeyCode::End.into());
        app.key(KeyCode::Char('!').into());
        assert!(app.is_dirty());

        let mut t = Terminal::new(TestBackend::new(120, 20)).unwrap();
        t.draw(|f| draw(f, &mut app)).unwrap();
        let s = screen(&t);
        assert!(
            s.contains("EDIT") && s.contains("[+]") && s.contains("hello!"),
            "{s}"
        );

        // Format with custom formatter from .ezcode
        // The command comes from the repository, so ezcode asks before running it
        app.key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
        let (what, _) = app
            .trust_ask
            .clone()
            .expect("asks before running repo command");
        assert!(what.starts_with("tr a-z A-Z"), "{what}");
        assert_eq!(app.open.as_ref().unwrap().buf.lines[0], "hello!");
        t.draw(|f| draw(f, &mut app)).unwrap();
        assert!(screen(&t).contains("Run the repository's formatter?"));
        #[cfg(not(windows))]
        {
            app.key(KeyCode::Char('y').into());
            assert_eq!(app.open.as_ref().unwrap().buf.lines[0], "HELLO!");
            assert!(crate::config::is_trusted(
                &trust,
                &app.root,
                app.cfg.repo_sig
            ));
        }
        #[cfg(windows)]
        app.key(KeyCode::Char('n').into());

        // Save with Ctrl-S
        app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert!(!app.is_dirty());
        let on_disk = std::fs::read_to_string(d.join("note.txt")).unwrap();
        #[cfg(not(windows))]
        assert_eq!(on_disk, "HELLO!\n");
        #[cfg(windows)]
        assert_eq!(on_disk, "hello!\n");

        // A changed .ezcode asks again; "n" saves without formatting
        std::fs::write(
            d.join(".ezcode"),
            "format.txt = tr a-z A-Z\nformat_on_save = true\n",
        )
        .unwrap();
        let mut app = App::new(d.clone());
        app.trust_path = Some(trust.clone());
        app.key(KeyCode::Char('f').into());
        let idx = app
            .visible_all()
            .iter()
            .position(|&i| app.all[i] == "note.txt")
            .unwrap();
        app.select(idx);
        app.key(KeyCode::Char('i').into());
        app.key(KeyCode::End.into());
        app.key(KeyCode::Char('x').into());
        app.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert!(
            app.trust_ask.is_some() && app.is_dirty(),
            "save waits for an answer"
        );
        app.key(KeyCode::Char('n').into());
        assert!(!app.is_dirty(), "{}", app.msg);
        let on_disk = std::fs::read_to_string(d.join("note.txt")).unwrap();
        assert!(on_disk.ends_with("x\n"), "saved unformatted: {on_disk:?}");

        std::fs::remove_dir_all(&d).ok();
        std::fs::remove_file(&trust).ok();
    }

    #[test]
    fn toggles_dark_and_light_theme() {
        let d = std::env::temp_dir().join(format!("ezcode-th-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, &["init", "-q"]);
        std::fs::write(d.join("a.rs"), "fn main() {}\n").unwrap();
        sh(&d, &["add", "."]);
        sh(&d, &["commit", "-qm", "init"]);
        std::fs::write(d.join("a.rs"), "fn main() { let x = 1; }\n").unwrap();

        let mut app = App::new(d.clone());
        assert_eq!(app.theme, ThemeMode::Dark);
        app.key(ratatui::crossterm::event::KeyCode::Char('t').into());
        assert_eq!(app.theme, ThemeMode::Light);
        let mut t = Terminal::new(TestBackend::new(110, 20)).unwrap();
        t.draw(|f| draw(f, &mut app)).unwrap();
        let s = screen(&t);
        assert!(s.contains("ezcode") && s.contains("a.rs"), "{s}");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn reviewed_marks_survive_restart_and_reset_on_change() {
        let d = std::env::temp_dir().join(format!("ezcode-rv-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, &["init", "-q"]);
        std::fs::write(d.join("a.rs"), "fn a() {}\n").unwrap();
        sh(&d, &["add", "."]);
        sh(&d, &["commit", "-qm", "init"]);
        std::fs::write(d.join("a.rs"), "fn a() { 1; }\n").unwrap();

        let mut app = App::new(d.clone());
        app.key(ratatui::crossterm::event::KeyCode::Char('v').into());
        assert!(app.is_viewed(app.cur_diff().unwrap()));
        let status = Command::new("git")
            .arg("-C")
            .arg(&d)
            .args(["status", "--porcelain"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&status.stdout).trim(), "M a.rs");

        let app = App::new(d.clone());
        assert!(
            app.is_viewed(app.cur_diff().unwrap()),
            "mark lost on restart"
        );

        std::fs::write(d.join("a.rs"), "fn a() { 2; }\n").unwrap();
        let app = App::new(d.clone());
        assert!(
            !app.is_viewed(app.cur_diff().unwrap()),
            "mark kept after change"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    fn git_out(dir: &std::path::Path, args: &[&str]) -> String {
        let o = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    #[test]
    fn stages_unstages_and_discards_hunks() {
        use ratatui::crossterm::event::KeyCode;
        let d = std::env::temp_dir().join(format!("ezcode-hk-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, &["init", "-q"]);
        sh(&d, &["config", "core.autocrlf", "false"]);
        let orig: String = (1..=20).map(|n| format!("l{n}\n")).collect();
        std::fs::write(d.join("a.txt"), &orig).unwrap();
        std::fs::write(d.join("crlf.txt"), "a\r\nb\r\n").unwrap();
        sh(&d, &["add", "."]);
        sh(&d, &["commit", "-qm", "init"]);
        let changed = orig.replace("l2\n", "L2\n").replace("l18\n", "L18\n");
        std::fs::write(d.join("a.txt"), &changed).unwrap();

        let mut app = App::new(d.clone());
        assert_eq!(app.cur_diff().unwrap().hunks.len(), 2);
        app.key(KeyCode::Char('y').into());
        let cached = git_out(&d, &["diff", "--cached"]);
        assert!(
            cached.contains("+L2") && !cached.contains("L18"),
            "{cached}"
        );

        app.key(KeyCode::Char('n').into());
        app.key(KeyCode::Char('x').into());
        app.key(KeyCode::Char('j').into());
        app.key(KeyCode::Char('k').into());
        app.key(KeyCode::Char('x').into());
        assert_eq!(std::fs::read_to_string(d.join("a.txt")).unwrap(), changed);
        app.key(KeyCode::Char('x').into());
        let now = std::fs::read_to_string(d.join("a.txt")).unwrap();
        assert_eq!(now, orig.replace("l2\n", "L2\n"), "{}", app.msg);

        app.key(KeyCode::Char('b').into());
        assert_eq!(app.base(), crate::git::Base::Staged);
        app.key(KeyCode::Char('u').into());
        assert_eq!(git_out(&d, &["diff", "--cached"]), "", "{}", app.msg);

        std::fs::write(d.join("crlf.txt"), "a\r\nB\r\n").unwrap();
        std::fs::write(d.join("new.txt"), "hi\n").unwrap();
        app.key(KeyCode::Char('b').into());
        assert_eq!(app.base(), crate::git::Base::Unstaged);
        for name in ["crlf.txt", "new.txt"] {
            let i = app
                .visible_diff()
                .iter()
                .position(|&i| app.files[i].path == name)
                .unwrap();
            app.select(i);
            app.key(KeyCode::Char('y').into());
        }
        assert_eq!(git_out(&d, &["show", ":crlf.txt"]), "a\r\nB\r\n");
        assert_eq!(git_out(&d, &["show", ":new.txt"]), "hi\n");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn compares_against_a_branch_with_completion() {
        use ratatui::crossterm::event::KeyCode;
        let d = std::env::temp_dir().join(format!("ezcode-cmp-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, &["init", "-q"]);
        std::fs::write(d.join("a.txt"), "one\n").unwrap();
        sh(&d, &["add", "."]);
        sh(&d, &["commit", "-qm", "init"]);
        sh(&d, &["branch", "baseline"]);
        std::fs::write(d.join("a.txt"), "two\n").unwrap();
        sh(&d, &["commit", "-qam", "change"]);

        let mut app = App::new(d.clone());
        assert!(app.files.is_empty(), "clean tree has no worktree diff");
        let typed = |app: &mut App, s: &str| {
            for c in s.chars() {
                app.key(KeyCode::Char(c).into());
            }
        };

        app.key(KeyCode::Char('c').into());
        typed(&mut app, "nope");
        app.key(KeyCode::Enter.into());
        assert!(app.comparing, "bad ref keeps the prompt open");
        assert!(app.msg.contains("unknown ref"), "{}", app.msg);
        for _ in 0..4 {
            app.key(KeyCode::Backspace.into());
        }
        typed(&mut app, "-x");
        app.key(KeyCode::Enter.into());
        assert!(app.msg.contains("invalid ref"), "{}", app.msg);
        app.key(KeyCode::Backspace.into());
        app.key(KeyCode::Backspace.into());

        typed(&mut app, "base");
        app.key(KeyCode::Tab.into());
        assert_eq!(app.compare_input, "baseline");
        app.key(KeyCode::Enter.into());
        assert!(!app.comparing);
        assert_eq!(
            app.base(),
            crate::git::Base::Compare("baseline...HEAD".into())
        );
        let f = app.cur_diff().expect("a.txt differs from baseline");
        assert_eq!((f.path.as_str(), f.adds, f.dels), ("a.txt", 1, 1));

        app.key(KeyCode::Char('y').into());
        assert!(
            app.msg.contains("press b"),
            "compare is read-only: {}",
            app.msg
        );
        let mut t = Terminal::new(TestBackend::new(110, 20)).unwrap();
        t.draw(|f| draw(f, &mut app)).unwrap();
        assert!(screen(&t).contains("compare baseline...HEAD"));

        app.key(KeyCode::Char('b').into());
        assert_eq!(app.compare, None);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn notes_mark_lines_persist_and_export() {
        use ratatui::crossterm::event::KeyCode;
        let d = std::env::temp_dir().join(format!("ezcode-nt-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, &["init", "-q"]);
        std::fs::write(d.join("a.txt"), "one\ntwo\n").unwrap();
        sh(&d, &["add", "."]);
        sh(&d, &["commit", "-qm", "init"]);
        std::fs::write(d.join("a.txt"), "one\nTWO\n").unwrap();

        let mut app = App::new(d.clone());
        app.key(KeyCode::Char('m').into());
        for c in "why caps?".chars() {
            app.key(KeyCode::Char(c).into());
        }
        app.key(KeyCode::Enter.into());
        assert_eq!(app.notes.len(), 1);
        assert_eq!((app.notes[0].line, app.notes[0].old), (1, false));
        let mut t = Terminal::new(TestBackend::new(160, 20)).unwrap();
        t.draw(|f| draw(f, &mut app)).unwrap();
        let s = screen(&t);
        assert!(s.contains("notes 1") && s.contains("●"), "{s}");

        let mut app = App::new(d.clone());
        assert_eq!(app.notes.len(), 1, "notes survive restart");
        app.key(KeyCode::Char('m').into());
        assert_eq!(app.note_input, "why caps?", "editing prefills the note");
        app.key(KeyCode::Esc.into());

        app.key(KeyCode::Char('M').into());
        assert!(app.msg.contains("copied 1 notes"), "{}", app.msg);
        let review = std::fs::read_to_string(d.join(".git/ezcode-review.md")).unwrap();
        assert!(review.contains("- `a.txt:1`: why caps?"), "{review}");
        assert!(review.contains("  > one"), "{review}");
        app.key(KeyCode::Char('M').into());
        assert!(app.notes.is_empty());
        assert!(App::new(d.clone()).notes.is_empty(), "clear is saved");
        std::fs::remove_dir_all(&d).ok();
    }

    /// Serve one canned JSON `/chat/completions` reply on localhost; returns the base URL.
    fn fake_llm(content: &str) -> String {
        let body = serde_json::json!({"choices": [{"message": {"role": "assistant", "content": content}}]})
            .to_string();
        fake_llm_seq(vec![("application/json", body)])
    }

    /// Serve these replies to successive requests: (content type, body).
    fn fake_llm_seq(replies: Vec<(&'static str, String)>) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for (ctype, body) in replies {
                let (mut c, _) = listener.accept().unwrap();
                let mut req = vec![];
                let mut buf = [0u8; 4096];
                loop {
                    let n = c.read(&mut buf).unwrap();
                    req.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&req);
                    if let Some(end) = text.find("\r\n\r\n") {
                        let len = text[..end]
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if req.len() >= end + 4 + len {
                            break;
                        }
                    }
                    if n == 0 {
                        break;
                    }
                }
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                c.write_all(resp.as_bytes()).unwrap();
            }
        });
        url
    }

    /// A `text/event-stream` body made of these deltas.
    fn sse(deltas: &[serde_json::Value]) -> (&'static str, String) {
        let mut b: String = deltas
            .iter()
            .map(|d| {
                format!(
                    "data: {}\n\n",
                    serde_json::json!({"choices": [{"delta": d}]})
                )
            })
            .collect();
        b.push_str("data: [DONE]\n\n");
        ("text/event-stream", b)
    }

    #[test]
    fn streamed_text_grows_live_and_tool_calls_run() {
        use serde_json::json;
        let d = std::env::temp_dir().join(format!("ezcode-st-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, &["init", "-q"]);
        std::fs::write(d.join("a.txt"), "one\n").unwrap();
        sh(&d, &["add", "."]);
        sh(&d, &["commit", "-qm", "init"]);
        std::fs::write(d.join("a.txt"), "ONE\n").unwrap();
        let mut app = App::new(d.clone());

        // pieces grow one message; the full text replaces it without a duplicate
        let (tx, rx) = std::sync::mpsc::channel();
        app.chat.rx = Some(rx);
        app.chat.busy = true;
        tx.send(crate::llm::Ev::Delta("Hel".into())).unwrap();
        tx.send(crate::llm::Ev::Delta("lo".into())).unwrap();
        app.chat_poll();
        assert!(matches!(app.chat.items.last(), Some(Item::Assistant(t)) if t == "Hello"));
        tx.send(crate::llm::Ev::Text("Hello".into())).unwrap();
        tx.send(crate::llm::Ev::Done(vec![])).unwrap();
        app.chat_poll();
        let n = app
            .chat
            .items
            .iter()
            .filter(|i| matches!(i, Item::Assistant(_)))
            .count();
        assert_eq!(n, 1);
        app.chat.items.clear();

        // a real streamed loop: a tool call in pieces, then a streamed answer with a note
        app.chat.cfg = Some(crate::config::AiConfig {
            base_url: fake_llm_seq(vec![
                sse(&[
                    json!({"role": "assistant", "content": ""}),
                    json!({"tool_calls": [{"index": 0, "id": "c1", "type": "function", "function": {"name": "list_", "arguments": ""}}]}),
                    json!({"tool_calls": [{"index": 0, "function": {"name": "files", "arguments": "{}"}}]}),
                ]),
                sse(&[
                    json!({"content": "One finding.\n@@@ NOTE a.txt:1 "}),
                    json!({"content": "shouting\n"}),
                ]),
            ]),
            api_key: String::new(),
            model: "test".into(),
            read_secrets: false,
        });
        app.key(ratatui::crossterm::event::KeyCode::Char('R').into());
        let start = std::time::Instant::now();
        while app.chat.busy && start.elapsed().as_secs() < 10 {
            app.chat_poll();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(
            app.chat
                .items
                .iter()
                .any(|i| matches!(i, Item::Tool(t) if t.starts_with("list files")))
        );
        let answers: Vec<&String> = app
            .chat
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Assistant(t) => Some(t),
                _ => None,
            })
            .collect();
        assert_eq!(answers, vec!["One finding.\n@@@ NOTE a.txt:1 shouting\n"]);
        assert_eq!(app.notes.len(), 1);
        assert_eq!(app.notes[0].text, "shouting");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn ai_proposes_edits_for_picked_notes_and_user_applies() {
        use ratatui::crossterm::event::KeyCode;
        let d = std::env::temp_dir().join(format!("ezcode-fx-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, &["init", "-q"]);
        std::fs::write(d.join("a.txt"), "one\ntwo\n").unwrap();
        sh(&d, &["add", "."]);
        sh(&d, &["commit", "-qm", "init"]);
        std::fs::write(d.join("a.txt"), "one\nTWO\n").unwrap();

        let reply = "Fixing #1.\n@@@ EDIT a.txt #1\nTWO\n@@@ WITH\ntwo\n@@@ END\n\
@@@ EDIT ../outside.txt #1\nx\n@@@ WITH\ny\n@@@ END\n";
        let mut app = App::new(d.clone());
        app.chat.cfg = Some(crate::config::AiConfig {
            base_url: fake_llm(reply),
            api_key: String::new(),
            model: "test".into(),
            read_secrets: false,
        });
        let note = |line, text: &str| crate::notes::Note {
            path: "a.txt".into(),
            line,
            old: false,
            code: String::new(),
            text: text.into(),
            ai: false,
            stale: false,
        };
        app.notes = vec![note(1, "fine"), note(2, "why caps?")];

        app.key(KeyCode::Char('L').into());
        assert!(app.notes_open);
        app.key(KeyCode::Char('j').into());
        app.key(KeyCode::Char(' ').into());
        assert_eq!(app.notes_picked.len(), 1);
        app.key(KeyCode::Char('a').into());
        assert!(!app.notes_open && app.chat.busy, "{}", app.msg);

        let start = std::time::Instant::now();
        while app.chat.busy && start.elapsed().as_secs() < 10 {
            app.chat_poll();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(app.proposals.len(), 1, "path outside the repo is dropped");
        let mut t = Terminal::new(TestBackend::new(120, 24)).unwrap();
        t.draw(|f| draw(f, &mut app)).unwrap();
        let s = screen(&t);
        assert!(
            s.contains("AI edit 1 of 1") && s.contains("why caps?") && s.contains("+ two"),
            "{s}"
        );

        app.key(KeyCode::Char('y').into());
        assert_eq!(
            std::fs::read_to_string(d.join("a.txt")).unwrap(),
            "one\ntwo\n",
            "{}",
            app.msg
        );
        assert!(app.proposals.is_empty());
        assert_eq!(app.notes.len(), 1, "the fixed note is resolved");
        assert_eq!(app.notes[0].text, "fine");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn ai_review_writes_notes_and_chat_edits_become_proposals() {
        use ratatui::crossterm::event::KeyCode;
        let d = std::env::temp_dir().join(format!("ezcode-ar-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, &["init", "-q"]);
        std::fs::write(d.join("a.txt"), "one\ntwo\n").unwrap();
        sh(&d, &["add", "."]);
        sh(&d, &["commit", "-qm", "init"]);
        std::fs::write(d.join("a.txt"), "one\nTWO\n").unwrap();

        let reply = "Two findings.\n@@@ NOTE a.txt:2 shouting in a text file\n@@@ NOTE a.txt:2 also no trailing context\n\
@@@ NOTE ../etc/passwd:1 outside\nAnd a quick fix:\n@@@ EDIT a.txt\none\n@@@ WITH\nONE\n@@@ END\n";
        let mut app = App::new(d.clone());
        app.chat.cfg = Some(crate::config::AiConfig {
            base_url: fake_llm(reply),
            api_key: String::new(),
            model: "test".into(),
            read_secrets: false,
        });
        app.key(KeyCode::Char('R').into());
        let start = std::time::Instant::now();
        while app.chat.busy && start.elapsed().as_secs() < 10 {
            app.chat_poll();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }

        assert_eq!(app.notes.len(), 1, "note outside the repo is dropped");
        let n = &app.notes[0];
        assert!(n.ai && n.line == 2 && n.code == "TWO", "{n:?}");
        assert_eq!(n.text, "shouting in a text file · also no trailing context");
        assert!(app.msg.contains("AI proposed 1 edit"), "{}", app.msg);
        assert_eq!(app.proposals.len(), 1, "chat edits open the y / n popup");
        assert!(app.proposals[0].1.is_none());
        app.key(KeyCode::Char('y').into());
        assert_eq!(
            std::fs::read_to_string(d.join("a.txt")).unwrap(),
            "ONE\nTWO\n"
        );

        app.key(KeyCode::Char('L').into());
        let mut t = Terminal::new(TestBackend::new(120, 24)).unwrap();
        t.draw(|f| draw(f, &mut app)).unwrap();
        let s = screen(&t);
        assert!(s.contains("AI a.txt:2") && s.contains("shouting"), "{s}");
        assert_eq!(crate::notes::load(&d).len(), 1, "AI notes are saved");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn clean_repo_says_so_and_footer_fits() {
        let d = std::env::temp_dir().join(format!("ezcode-cl-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, &["init", "-q"]);
        std::fs::write(d.join("a.txt"), "one\n").unwrap();
        sh(&d, &["add", "."]);
        sh(&d, &["commit", "-qm", "init"]);
        let mut app = App::new(d.clone());
        for (w, h) in [(100, 12), (60, 11), (200, 30)] {
            let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
            t.draw(|f| draw(f, &mut app)).unwrap();
            let s = screen(&t);
            assert!(s.contains("No changes in this view"), "{w}x{h}\n{s}");
            let foot = s.lines().last().unwrap().trim_end();
            assert!(foot.ends_with("? help  q quit"), "{w}x{h}: {foot:?}");
            assert!(foot.contains("n/p hunk"), "{w}x{h}: {foot:?}");
        }
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn commits_staged_changes_with_typed_or_ai_message() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let d = std::env::temp_dir().join(format!("ezcode-cm-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, &["init", "-q"]);
        sh(&d, &["config", "user.name", "t"]);
        sh(&d, &["config", "user.email", "t@example.com"]);
        std::fs::write(d.join("a.txt"), "one\n").unwrap();
        sh(&d, &["add", "."]);
        sh(&d, &["commit", "-qm", "init"]);
        std::fs::write(d.join("a.txt"), "two\n").unwrap();

        let mut app = App::new(d.clone());
        app.key(KeyCode::Char('C').into());
        assert!(
            !app.committing && app.msg.contains("nothing staged"),
            "{}",
            app.msg
        );

        app.key(KeyCode::Char('y').into());
        app.key(KeyCode::Char('C').into());
        assert!(app.committing);
        assert!(
            app.commit_stat.contains("1 file changed"),
            "{}",
            app.commit_stat
        );
        let ctrl_s = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
        app.key(ctrl_s);
        assert!(
            app.committing && app.msg.contains("write a message"),
            "{}",
            app.msg
        );
        for c in "Fix a".chars() {
            app.key(KeyCode::Char(c).into());
        }
        app.key(KeyCode::Enter.into());
        app.key(KeyCode::Enter.into());
        for c in "why".chars() {
            app.key(KeyCode::Char(c).into());
        }
        let mut t = Terminal::new(TestBackend::new(120, 24)).unwrap();
        t.draw(|f| draw(f, &mut app)).unwrap();
        let s = screen(&t);
        assert!(
            s.contains("Commit · 1 file changed") && s.contains("Fix a"),
            "{s}"
        );
        app.key(ctrl_s);
        assert!(
            !app.committing && app.msg.starts_with("committed "),
            "{}",
            app.msg
        );
        assert_eq!(
            git_out(&d, &["log", "-1", "--format=%B"]).trim(),
            "Fix a\n\nwhy"
        );

        std::fs::write(d.join("a.txt"), "three\n").unwrap();
        sh(&d, &["add", "."]);
        app.chat.cfg = Some(crate::config::AiConfig {
            base_url: fake_llm(
                "Here you go:\n```commit\nChange a to three\n\nKeeps the count right.\n```\n",
            ),
            api_key: String::new(),
            model: "test".into(),
            read_secrets: false,
        });
        app.key(KeyCode::Char('C').into());
        app.key(KeyCode::Tab.into());
        assert!(app.drafting);
        let start = std::time::Instant::now();
        while app.chat.busy && start.elapsed().as_secs() < 10 {
            app.chat_poll();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(
            app.commit_input,
            "Change a to three\n\nKeeps the count right."
        );
        assert!(app.proposals.is_empty() && app.notes.is_empty());
        app.key(ctrl_s);
        assert_eq!(
            git_out(&d, &["log", "-1", "--format=%s"]).trim(),
            "Change a to three"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn searches_the_diff_and_the_open_file() {
        use ratatui::crossterm::event::KeyCode;
        let d = std::env::temp_dir().join(format!("ezcode-se-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, &["init", "-q"]);
        let orig: String = (1..=20).map(|n| format!("l{n}\n")).collect();
        std::fs::write(d.join("a.txt"), &orig).unwrap();
        sh(&d, &["add", "."]);
        sh(&d, &["commit", "-qm", "init"]);
        let changed = orig.replace("l2\n", "foo a\n").replace("l18\n", "foo b\n");
        std::fs::write(d.join("a.txt"), &changed).unwrap();
        let typed = |app: &mut App, s: &str| {
            for c in s.chars() {
                app.key(KeyCode::Char(c).into());
            }
        };

        let mut app = App::new(d.clone());
        assert_eq!(app.cur_diff().unwrap().hunks.len(), 2);
        app.key(KeyCode::Char('S').into());
        assert!(app.searching);
        typed(&mut app, "foo");
        app.key(KeyCode::Enter.into());
        let hits = app.search_rows();
        assert_eq!(hits.len(), 2, "only the two added lines match");
        assert_eq!(app.scroll, hits[0]);
        assert!(app.msg.starts_with("match 1 of 2"), "{}", app.msg);
        app.key(KeyCode::Char('n').into());
        assert_eq!(app.scroll, hits[1]);
        app.key(KeyCode::Char('n').into());
        assert_eq!(app.scroll, hits[0]);
        assert!(app.msg.contains("(wrapped)"), "{}", app.msg);
        app.key(KeyCode::Char('N').into());
        assert_eq!(app.scroll, hits[1]);

        let mut t = Terminal::new(TestBackend::new(120, 24)).unwrap();
        app.msg.clear();
        t.draw(|f| draw(f, &mut app)).unwrap();
        assert!(screen(&t).lines().last().unwrap().contains("search foo"));

        app.key(KeyCode::Esc.into());
        assert!(app.search.is_empty());
        app.key(KeyCode::Char('g').into());
        app.key(KeyCode::Char('n').into());
        assert!(
            matches!(app.rows[app.scroll], Row::Hunk(1)),
            "n moves by hunk again"
        );

        app.key(KeyCode::Char('S').into());
        typed(&mut app, "FOO");
        app.key(KeyCode::Enter.into());
        assert!(
            app.msg.contains("no match for FOO"),
            "a capital letter matches case"
        );
        app.key(KeyCode::Esc.into());

        app.key(KeyCode::Char('f').into());
        let i = app
            .visible_all()
            .iter()
            .position(|&i| app.all[i] == "a.txt")
            .unwrap();
        app.select(i);
        app.key(KeyCode::Char('S').into());
        for _ in 0..3 {
            app.key(KeyCode::Backspace.into());
        }
        typed(&mut app, "foo b");
        app.key(KeyCode::Enter.into());
        assert_eq!(app.scroll, 17);
        assert_eq!(
            app.open.as_ref().unwrap().buf.row,
            17,
            "i edits at the match"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn marks_the_hunk_that_keys_act_on() {
        use ratatui::crossterm::event::KeyCode;
        let d = std::env::temp_dir().join(format!("ezcode-mk-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, &["init", "-q"]);
        let orig: String = (1..=20).map(|n| format!("l{n}\n")).collect();
        std::fs::write(d.join("a.txt"), &orig).unwrap();
        sh(&d, &["add", "."]);
        sh(&d, &["commit", "-qm", "init"]);
        std::fs::write(
            d.join("a.txt"),
            orig.replace("l2\n", "X\n").replace("l18\n", "Y\n"),
        )
        .unwrap();
        let mut app = App::new(d.clone());
        let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
        t.draw(|f| draw(f, &mut app)).unwrap();
        let s = screen(&t);
        assert!(s.contains("hunk 1/2"), "{s}");
        let marked: Vec<&str> = s.lines().filter(|l| l.contains('▎')).collect();
        assert!(marked.iter().any(|l| l.contains("+ X")), "{s}");
        assert!(
            !marked.iter().any(|l| l.contains("+ Y")),
            "only the active hunk: {s}"
        );
        assert!(s.contains("▶@@ -1,6"), "{s}");

        app.key(KeyCode::Char('n').into());
        t.draw(|f| draw(f, &mut app)).unwrap();
        let s = screen(&t);
        assert!(s.contains("hunk 2/2"), "{s}");
        app.key(KeyCode::Char('x').into());
        assert!(app.msg.contains("discard hunk 2/2 of a.txt"), "{}", app.msg);

        app.key(KeyCode::Char('s').into());
        t.draw(|f| draw(f, &mut app)).unwrap();
        let s = screen(&t);
        assert!(
            s.lines().any(|l| l.contains('▎') && l.contains('Y')),
            "split view too\n{s}\nscroll={} hunk={:?}",
            app.scroll,
            app.cur_hunk()
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn notes_follow_their_code_or_go_stale() {
        let d = std::env::temp_dir().join(format!("ezcode-dr-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, &["init", "-q"]);
        std::fs::write(d.join("a.txt"), "a\nb\nc\n").unwrap();
        sh(&d, &["add", "."]);
        sh(&d, &["commit", "-qm", "init"]);
        std::fs::write(d.join("a.txt"), "a\nb\n\tc\n").unwrap();
        let mut app = App::new(d.clone());
        app.notes = vec![crate::notes::Note {
            path: "a.txt".into(),
            line: 3,
            old: false,
            code: "    c".into(),
            text: "check c".into(),
            ai: false,
            stale: false,
        }];

        std::fs::write(d.join("a.txt"), "new1\nnew2\na\nb\n\tc\n").unwrap();
        app.reload(false);
        assert_eq!(
            (app.notes[0].line, app.notes[0].stale),
            (5, false),
            "moved with its code"
        );
        assert_eq!(crate::notes::load(&d)[0].line, 5, "saved");

        std::fs::write(d.join("a.txt"), "new1\nnew2\na\nb\n\tC2\n").unwrap();
        app.reload(false);
        assert!(app.notes[0].stale, "its code is gone");
        app.key(ratatui::crossterm::event::KeyCode::Char('L').into());
        let mut t = Terminal::new(TestBackend::new(120, 24)).unwrap();
        t.draw(|f| draw(f, &mut app)).unwrap();
        assert!(screen(&t).contains("stale a.txt:5"), "{}", screen(&t));
        let prompt = crate::propose::prompt(&app.notes);
        assert!(prompt.contains("find it by the quoted code"), "{prompt}");

        std::fs::write(d.join("a.txt"), "\tc\n").unwrap();
        app.reload(false);
        assert_eq!(
            (app.notes[0].line, app.notes[0].stale),
            (1, false),
            "back when the code returns"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn undoes_an_applied_ai_edit_only_when_safe() {
        use ratatui::crossterm::event::KeyCode;
        let d = std::env::temp_dir().join(format!("ezcode-un-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, &["init", "-q"]);
        std::fs::write(d.join("a.txt"), "one\ntwo\n").unwrap();
        sh(&d, &["add", "."]);
        sh(&d, &["commit", "-qm", "init"]);
        std::fs::write(d.join("a.txt"), "one\nTWO\n").unwrap();
        let mut app = App::new(d.clone());
        let note = crate::notes::Note {
            path: "a.txt".into(),
            line: 2,
            old: false,
            code: "TWO".into(),
            text: "lower it".into(),
            ai: true,
            stale: false,
        };
        app.notes = vec![note.clone()];
        let edit = |old: &str, new: &str| crate::propose::Proposal {
            path: "a.txt".into(),
            note: Some(0),
            old: old.into(),
            new: new.into(),
        };

        app.key(KeyCode::Char('U').into());
        assert!(app.msg.contains("no AI edit"), "{}", app.msg);
        app.proposals = vec![(edit("TWO", "two"), Some(note.clone()))];
        app.key(KeyCode::Char('y').into());
        assert_eq!(
            std::fs::read_to_string(d.join("a.txt")).unwrap(),
            "one\ntwo\n"
        );
        assert!(
            app.notes.is_empty() && app.msg.contains("U undoes"),
            "{}",
            app.msg
        );
        app.key(KeyCode::Char('U').into());
        assert_eq!(
            std::fs::read_to_string(d.join("a.txt")).unwrap(),
            "one\nTWO\n"
        );
        assert_eq!(app.notes.len(), 1, "the note comes back");

        app.proposals = vec![(edit("TWO", "two"), Some(note))];
        app.key(KeyCode::Char('y').into());
        std::fs::write(d.join("a.txt"), "one\ntwo\nmore\n").unwrap();
        app.key(KeyCode::Char('U').into());
        assert!(app.msg.contains("not undone"), "{}", app.msg);
        assert_eq!(
            std::fs::read_to_string(d.join("a.txt")).unwrap(),
            "one\ntwo\nmore\n"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn stages_unstages_and_discards_single_lines() {
        use ratatui::crossterm::event::KeyCode;
        let d = std::env::temp_dir().join(format!("ezcode-ln-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, &["init", "-q"]);
        sh(&d, &["config", "core.autocrlf", "false"]);
        std::fs::write(d.join("a.txt"), "a\r\nb\r\nc\r\n").unwrap();
        sh(&d, &["add", "."]);
        sh(&d, &["commit", "-qm", "init"]);
        std::fs::write(d.join("a.txt"), "A\r\nb\r\nC\r\n").unwrap();
        let key = |app: &mut App, c: char| app.key(KeyCode::Char(c).into());

        let mut app = App::new(d.clone());
        assert_eq!(
            app.cur_diff().unwrap().hunks.len(),
            1,
            "both changes in one hunk"
        );
        key(&mut app, 'V');
        assert!(app.line_mode);
        key(&mut app, 'y');
        assert!(app.msg.contains("pick lines"), "{}", app.msg);
        key(&mut app, ' ');
        key(&mut app, ' ');
        assert_eq!(app.line_picked.len(), 2);
        let mut t = Terminal::new(TestBackend::new(100, 20)).unwrap();
        t.draw(|f| draw(f, &mut app)).unwrap();
        let s = screen(&t);
        assert_eq!(s.matches('✓').count(), 2, "{s}");
        assert!(s.lines().last().unwrap().contains("Space pick"), "{s}");
        key(&mut app, 'y');
        assert!(!app.line_mode, "{}", app.msg);
        assert_eq!(
            git_out(&d, &["show", ":a.txt"]),
            "A\r\nb\r\nc\r\n",
            "only the first change"
        );
        assert_eq!(
            std::fs::read_to_string(d.join("a.txt")).unwrap(),
            "A\r\nb\r\nC\r\n"
        );

        key(&mut app, 'V');
        key(&mut app, 'j');
        key(&mut app, 'j');
        key(&mut app, ' ');
        assert!(
            app.line_picked.is_empty(),
            "Space on a context line picks nothing"
        );
        key(&mut app, ' ');
        key(&mut app, ' ');
        key(&mut app, 'x');
        assert!(app.msg.contains("2 picked line(s)"), "{}", app.msg);
        key(&mut app, 'x');
        assert_eq!(
            std::fs::read_to_string(d.join("a.txt")).unwrap(),
            "A\r\nb\r\nc\r\n",
            "{}",
            app.msg
        );

        key(&mut app, 'b');
        assert_eq!(app.base(), crate::git::Base::Staged);
        key(&mut app, 'V');
        key(&mut app, ' ');
        key(&mut app, ' ');
        key(&mut app, 'u');
        assert_eq!(
            git_out(&d, &["show", ":a.txt"]),
            "a\r\nb\r\nc\r\n",
            "{}",
            app.msg
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn version_matches_version_md() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/VERSION.md"))
            .expect("VERSION.md must exist");
        let expected = format!("Current: v{}", env!("CARGO_PKG_VERSION"));
        assert!(text.contains(&expected), "VERSION.md missing `{expected}`");
    }
}
