//! AI chat: the input box, the context sent with a question, and running a request.

use super::*;

impl App {
    pub(super) fn chat_key(&mut self, k: KeyEvent) {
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

    pub(super) fn cursor_line(&self) -> Option<u32> {
        let f = self.cur_diff()?;
        self.rows.get(self.scroll..)?.iter().find_map(|r| match r {
            Row::Line(h, l) => f.hunks[*h].lines[*l].new,
            Row::Pair(_, Some((h, l))) | Row::Pair(Some((h, l)), _) => f.hunks[*h].lines[*l].new,
            _ => None,
        })
    }

    /// Describe what the user is looking at, attached to each question.
    pub(super) fn chat_context(&self) -> String {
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
    pub(super) fn chat_request(&mut self, text: String, prompt: String, steps: usize, fast: bool) {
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

    pub(super) fn open_ref(&mut self, n: usize) {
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
