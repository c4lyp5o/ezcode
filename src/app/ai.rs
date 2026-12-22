//! AI chat: the input box, the context sent with a question, and running a request.

use super::*;

impl App {
    pub(super) fn chat_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let slash = if self.chat.busy {
            Vec::new()
        } else {
            chat::slash_matches(&self.chat.input)
        };
        if !slash.is_empty() && self.chat.slash_sel >= slash.len() {
            self.chat.slash_sel = 0;
        }
        match k.code {
            KeyCode::Esc => self.chat.typing = false,
            KeyCode::Char('c') if ctrl => {
                if self.chat.busy {
                    self.cancel_ai();
                } else {
                    self.chat.typing = false;
                }
            }
            KeyCode::Up if !slash.is_empty() => {
                self.chat.slash_sel = (self.chat.slash_sel + slash.len() - 1) % slash.len();
            }
            KeyCode::Down if !slash.is_empty() => {
                self.chat.slash_sel = (self.chat.slash_sel + 1) % slash.len();
            }
            KeyCode::Char('p') if ctrl && !slash.is_empty() => {
                self.chat.slash_sel = (self.chat.slash_sel + slash.len() - 1) % slash.len();
            }
            KeyCode::Char('n') if ctrl && !slash.is_empty() => {
                self.chat.slash_sel = (self.chat.slash_sel + 1) % slash.len();
            }
            KeyCode::Char('e') if ctrl => self.cycle_effort(),
            KeyCode::Char('u') if ctrl => {
                self.chat.input.clear();
                self.chat.slash_sel = 0;
            }
            KeyCode::Char('w') if ctrl => {
                let t = self.chat.input.trim_end().len();
                let cut = self.chat.input[..t].rfind(' ').map_or(0, |i| i + 1);
                self.chat.input.truncate(cut);
                self.chat.slash_sel = 0;
            }
            KeyCode::Tab if !slash.is_empty() => {
                let cmd = slash[self.chat.slash_sel];
                if cmd.needs_arg
                    || (self.chat.input.eq_ignore_ascii_case(cmd.name) && !cmd.arg.is_empty())
                {
                    self.chat.input = format!("{} ", cmd.name);
                    self.chat.slash_sel = self.choice_sel(cmd.name);
                } else if self.chat.input.eq_ignore_ascii_case(cmd.name) && slash.len() > 1 {
                    self.chat.slash_sel = (self.chat.slash_sel + 1) % slash.len();
                    self.chat.input = slash[self.chat.slash_sel].name.to_string();
                } else {
                    self.chat.input = cmd.name.to_string();
                    self.chat.slash_sel = 0;
                }
            }
            KeyCode::BackTab if !slash.is_empty() => {
                self.chat.slash_sel = (self.chat.slash_sel + slash.len() - 1) % slash.len();
            }
            KeyCode::Tab => self.chat.folds.select_next(false),
            KeyCode::BackTab => self.chat.folds.select_next(true),
            KeyCode::Char('o') if ctrl => {
                let folds = &mut self.chat.folds;
                if let Some(id) = folds
                    .selected
                    .or_else(|| folds.rows.last().map(|r| r.1))
                    .or_else(|| folds.blocks.last().copied())
                {
                    folds.toggle(id);
                }
            }
            KeyCode::Backspace => {
                self.chat.input.pop();
                self.chat.slash_sel = 0;
            }
            KeyCode::PageUp => self.chat.scroll += 8,
            KeyCode::PageDown => self.chat.scroll = self.chat.scroll.saturating_sub(8),
            KeyCode::Enter => {
                if !self.chat.busy && !slash.is_empty() {
                    let sel = self.chat.slash_sel;
                    self.slash_pick(sel);
                } else if self.chat.busy && self.chat.input.trim().is_empty() {
                    self.chat.wrap.store(true, Ordering::Relaxed);
                    self.msg = "the AI will answer with what it has after this step".into();
                } else if self.chat.busy {
                    self.msg = "AI is working — Enter on an empty line makes it answer now".into();
                } else if !self.chat.input.trim().is_empty() {
                    let t = std::mem::take(&mut self.chat.input);
                    self.chat.slash_sel = 0;
                    self.chat_send(t);
                }
            }
            KeyCode::Char(c) if !ctrl => {
                self.chat.input.push(c);
                self.chat.slash_sel = match self.chat.input.strip_suffix(' ') {
                    Some(cmd) if !cmd.contains(' ') => self.choice_sel(cmd),
                    _ => 0,
                };
            }
            _ => {}
        }
    }

    pub(super) fn slash_pick(&mut self, idx: usize) {
        let slash = chat::slash_matches(&self.chat.input);
        let Some(cmd) = slash.get(idx).copied() else {
            return;
        };
        self.chat.slash_sel = 0;
        if cmd.needs_arg {
            self.chat.input = format!("{} ", cmd.name);
            self.chat.typing = true;
        } else {
            self.chat.input.clear();
            self.chat_send(cmd.name.to_string());
        }
    }

    /// The choice to preselect when `/effort` or `/context` opens its list: the current one.
    fn choice_sel(&self, cmd: &str) -> usize {
        if cmd.eq_ignore_ascii_case("/effort") {
            return self.current_effort_idx();
        }
        if !cmd.eq_ignore_ascii_case("/context") {
            return 0;
        }
        let current = self
            .chat
            .cfg
            .as_ref()
            .map_or(llm::DEFAULT_CONTEXT, crate::ezllm::context);
        let label = format!("/context {}", llm::context_label(current));
        chat::CONTEXT_CMDS
            .iter()
            .position(|c| c.name == label)
            .unwrap_or(0)
    }

    /// `/context` shows the model's context window, `/context 128k` sets it for this session.
    pub fn set_context(&mut self, raw: &str) {
        let Some(cfg) = &mut self.chat.cfg else {
            self.msg = "AI is not configured — see README to set model and api_key".into();
            return;
        };
        let arg = raw.trim();
        if !arg.is_empty() {
            match llm::parse_context(arg) {
                Some(tokens) => (cfg.context, cfg.context_set) = (tokens, true),
                None => {
                    self.msg = "usage: /context <size>, such as 128k or 1m".into();
                    return;
                }
            }
        }
        self.msg = format!(
            "context window {}: ezcode compacts at {}% of it (ai_context and ai_compact_at keep it)",
            llm::context_label(crate::ezllm::context(cfg)),
            cfg.compact_at
        );
    }

    fn current_effort_idx(&self) -> usize {
        match self
            .chat
            .cfg
            .as_ref()
            .and_then(|c| c.reasoning_effort.as_deref())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            None => 0,
            Some("minimal" | "low") => 1,
            Some("medium") => 2,
            Some("high") => 3,
            Some("xhigh") => 4,
            Some(_) => 2,
        }
    }

    pub fn cycle_effort(&mut self) {
        let Some(cfg) = &mut self.chat.cfg else {
            self.msg = "AI is not configured — see README to set model and api_key".into();
            return;
        };
        cfg.reasoning_effort = match cfg
            .reasoning_effort
            .as_deref()
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            None => Some("low".into()),
            Some("minimal" | "low") => Some("medium".into()),
            Some("medium") => Some("high".into()),
            Some("high") => Some("xhigh".into()),
            Some(_) => None,
        };
        self.msg = effort_status(cfg.reasoning_effort.as_deref());
    }

    pub fn set_effort(&mut self, raw: &str) {
        let Some(cfg) = &mut self.chat.cfg else {
            self.msg = "AI is not configured — see README to set model and api_key".into();
            return;
        };
        let arg = raw.trim().to_ascii_lowercase();
        if arg.is_empty() {
            self.cycle_effort();
            return;
        }
        match arg.as_str() {
            "off" | "none" | "0" | "default" => cfg.reasoning_effort = None,
            "minimal" | "low" | "medium" | "high" | "xhigh" => {
                cfg.reasoning_effort = Some(arg);
            }
            _ => {
                self.msg = "usage: /effort [off | low | medium | high | xhigh]".into();
                return;
            }
        }
        self.msg = effort_status(cfg.reasoning_effort.as_deref());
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
    pub(crate) fn chat_context(&self) -> String {
        let mut s = self.describe_view();
        if s.len() > 4000 {
            let mut end = 4000;
            while !s.is_char_boundary(end) {
                end -= 1;
            }
            s.truncate(end);
            s.push_str("\n…[IDE context trimmed; use tools for more]");
        }
        s
    }

    fn describe_view(&self) -> String {
        let allow = self.chat.cfg.as_ref().is_some_and(|c| c.read_secrets);
        let hidden =
            |p: &str, old: Option<&str>| tools::is_hidden_from_ai(&self.root, p, old, allow);
        let mut s = String::from("\n\n[IDE context]\n");
        let list: Vec<String> = self
            .files
            .iter()
            .take(12)
            .map(|f| format!("{} {} (+{} -{})", f.status.letter(), f.path, f.adds, f.dels))
            .collect();
        s.push_str(&format!(
            "Diff base: {}. Changed files ({}): {}\n",
            self.base().label(),
            self.files.len(),
            if self.files.len() > list.len() {
                format!("{}, …", list.join(", "))
            } else {
                list.join(", ")
            }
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
                if let Some(h) = self.cur_hunk().and_then(|i| f.hunks.get(i)) {
                    s.push_str(&h.header);
                    s.push('\n');
                    let offset = self
                        .rows
                        .get(self.scroll..)
                        .and_then(|rows| {
                            rows.iter().find_map(|row| match row {
                                Row::Line(_, l)
                                | Row::Pair(_, Some((_, l)))
                                | Row::Pair(Some((_, l)), _) => Some(*l),
                                Row::Hunk(_) => Some(0),
                                _ => None,
                            })
                        })
                        .unwrap_or(0);
                    for l in h.lines.iter().skip(offset).take(48) {
                        let sign = match l.kind {
                            Kind::Add => '+',
                            Kind::Del => '-',
                            Kind::Ctx => ' ',
                        };
                        s.push(sign);
                        s.push_str(&l.text);
                        s.push('\n');
                        if s.len() >= 4000 {
                            break;
                        }
                    }
                    if offset > 0 || offset.saturating_add(48) < h.lines.len() || f.hunks.len() > 1
                    {
                        s.push_str("…[excerpt; use git_diff for more]\n");
                    }
                }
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
                    // lines picked with the mouse in this same file take priority over the window
                    if let Some((_, start, lines)) =
                        self.picked_lines.as_ref().filter(|(p, ..)| *p == o.path)
                    {
                        s.push_str(&format!(
                            "User selected {} lines {}-{}:\n",
                            o.path,
                            start + 1,
                            start + lines.len()
                        ));
                        for (i, line) in lines.iter().enumerate() {
                            s.push_str(&format!("{:>5}| {}\n", start + i + 1, git::clean(line)));
                        }
                    } else {
                        let end = (self.scroll + self.view_h).min(o.buf.lines.len());
                        s.push_str(&format!(
                            "User is reading {} lines {}-{}:\n",
                            o.path,
                            (self.scroll + 1).min(end.max(1)),
                            end
                        ));
                        for (i, line) in o.buf.lines.iter().enumerate().take(end).skip(self.scroll)
                        {
                            s.push_str(&format!("{:>5}| {}\n", i + 1, git::clean(line)));
                        }
                    }
                }
            }
        }
        s
    }

    pub fn chat_send(&mut self, text: String) {
        self.chat.open = true;
        let declared_notes = memory::declared_notes(&text);
        let text = text.trim().to_string();
        if text.eq_ignore_ascii_case("/memory") {
            if !self.refresh_memory() {
                return;
            }
            self.shown_memory_notes = Some(self.memory.notes.clone());
            self.chat.items.push(Item::Info(self.memory.display()));
            self.chat.scroll = 0;
            return;
        }
        if let Some(arg) = text
            .strip_prefix("/context")
            .filter(|r| r.is_empty() || r.starts_with(char::is_whitespace))
        {
            self.set_context(arg);
            return;
        }
        if let Some(arg) = text
            .strip_prefix("/effort")
            .filter(|r| r.is_empty() || r.starts_with(char::is_whitespace))
        {
            self.set_effort(arg);
            return;
        }
        if let Some(arg) = text
            .strip_prefix("/remember")
            .filter(|r| r.is_empty() || r.starts_with(char::is_whitespace))
        {
            let note = arg.trim();
            if note.is_empty() {
                self.msg = "usage: /remember <project fact or preference>".into();
                return;
            }
            match memory::update(&self.root, false, |mem| mem.remember(note)) {
                Ok((latest, Some(saved))) => {
                    self.memory = latest;
                    self.chat
                        .items
                        .push(Item::Info(format!("remembered: {saved}")));
                    self.chat.scroll = 0;
                    self.msg = "saved to folder memory".into();
                }
                Ok((latest, None)) => {
                    self.memory = latest;
                    self.msg = "already in folder memory".into();
                }
                Err(e) => self.msg = format!("could not save folder memory: {e}"),
            }
            return;
        }
        if let Some(arg) = text
            .strip_prefix("/forget")
            .filter(|r| r.is_empty() || r.starts_with(char::is_whitespace))
        {
            let query = arg.trim();
            if query.is_empty() {
                self.msg = "usage: /forget <number | text | all> (see /memory)".into();
                return;
            }
            let numbered = query.parse::<usize>().ok();
            let shown = self
                .shown_memory_notes
                .as_ref()
                .unwrap_or(&self.memory.notes);
            let target = numbered
                .and_then(|n| n.checked_sub(1))
                .and_then(|i| shown.get(i));
            let forget_all = query.eq_ignore_ascii_case("all");
            match memory::update(&self.root, forget_all, |mem| {
                if let Some(note) = target {
                    let before = mem.notes.len();
                    mem.notes.retain(|saved| saved != note);
                    before - mem.notes.len()
                } else if numbered.is_some() {
                    0
                } else {
                    mem.forget(query)
                }
            }) {
                Ok((latest, removed)) => {
                    self.memory = latest;
                    if removed > 0 {
                        self.chat.items.push(Item::Info(format!(
                            "removed {removed} memory item(s) for this folder"
                        )));
                        self.chat.scroll = 0;
                        self.msg = format!("removed {removed} memory item(s)");
                    } else {
                        self.msg = "no matching folder memory found".into();
                    }
                }
                Err(e) => self.msg = format!("could not remove folder memory: {e}"),
            }
            return;
        }
        if let Some(arg) = text
            .strip_prefix("/compact")
            .filter(|r| r.is_empty() || r.starts_with(char::is_whitespace))
        {
            self.compact_chat(text.clone(), arg.trim().to_string());
            return;
        }
        let prompt = match text.as_str() {
            "/clear" => {
                self.progress = None;
                match memory::clear_chat(&self.root, self.chat.saved_revision) {
                    Ok(latest) => self.memory = latest,
                    Err(e) => {
                        self.msg = format!("could not clear chat: {e}");
                        return;
                    }
                }
                self.chat.saved_revision = None;
                self.chat.items.clear();
                self.chat.folds = Default::default();
                self.chat.msgs.clear();
                self.chat.refs.clear();
                self.chat.context_used = None;
                self.msg = if self.memory.notes.is_empty() {
                    "chat cleared".into()
                } else {
                    "chat cleared (saved notes kept — /memory to view)".into()
                };
                return;
            }
            "/review" => llm::REVIEW_PROMPT.to_string(),
            "/explain" if self.view == View::Files => "Explain what the code I'm looking at does (the lines I selected, if any), then point out anything suspicious. Keep it short.".to_string(),
            "/explain" => "Explain what the change I'm looking at does and why it likely was made, then point out anything suspicious. Keep it short.".to_string(),
            "/summary" => "Summarize all current changes in plain words: what was done, grouped by intent, and which files matter most.".to_string(),
            _ => text.clone(),
        };
        // tool-round budgets by task; ai_max_steps is the ceiling
        let steps = match text.as_str() {
            "/review" => llm::REVIEW_STEPS,
            "/explain" | "/summary" => 8,
            _ => llm::DEFAULT_MAX_STEPS,
        };
        self.chat_request_with_notes(text, prompt, steps, declared_notes);
    }

    /// Send `prompt` to the AI; the chat shows `text` as the user's message.
    pub(super) fn chat_request(&mut self, text: String, prompt: String, steps: usize) {
        self.chat_request_with_notes(text, prompt, steps, Vec::new());
    }

    fn chat_request_with_notes(
        &mut self,
        text: String,
        prompt: String,
        steps: usize,
        declared_notes: Vec<String>,
    ) {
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
        if !self.refresh_memory() {
            return;
        }
        let mut msgs = self.chat.msgs.clone();
        let budget = steps.min(cfg.max_steps).max(1);
        let repo = self
            .root
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        // chat and note fixes carry on the task: they get what became of the AI's edits, so
        // it never assumes one was applied, and its progress note; quick tasks leave them
        let task = steps >= llm::DEFAULT_MAX_STEPS;
        // what became of the edits the AI proposed, so it never assumes one was applied
        let results = if !task || self.edit_results.is_empty() {
            String::new()
        } else {
            let lines: Vec<String> = self
                .edit_results
                .drain(..)
                .map(|r| format!("- {r}"))
                .collect();
            format!(
                "\n\n[Edit results since your last answer]\n{}",
                lines.join("\n")
            )
        };
        let progress = task
            .then(|| self.progress.take())
            .flatten()
            .map(|p| format!("\n\n[Your progress note from your last answer]\n{p}"))
            .unwrap_or_default();
        let ask = format!(
            "{prompt}\n\n(Budget for this request: {budget} rounds of tool calls.){results}{progress}{}",
            self.chat_context()
        );
        msgs.push(json!({"role": "user", "content": ask}));
        llm::trim_prior_turns_fresh(&mut msgs, &self.root);
        let sys = llm::system_prompt(
            &repo,
            &self.branch,
            &self.memory.prompt_block(),
            cfg.run_commands,
            &crate::project::prompt_block_for(&self.root),
        );
        if msgs.first().and_then(|m| m["role"].as_str()) == Some("system") {
            msgs[0]["content"] = json!(sys);
        } else {
            msgs.insert(0, json!({"role": "system", "content": sys}));
        }
        let mut cfg = cfg;
        cfg.max_steps = budget;
        self.chat.items.push(Item::User(text));
        self.chat.refs.clear();
        self.chat.scroll = 0;
        self.chat.busy = true;
        self.chat.started = Instant::now();
        self.chat.last_ev = Instant::now();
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
            llm::Controls {
                cancel: self.chat.cancel.clone(),
                wrap: self.chat.wrap.clone(),
                owned: self.chat.owned.clone(),
                allowed: self.chat.allowed.clone(),
                read_folders: self.chat.read_folders.clone(),
                active_commands: self.chat.active_commands.clone(),
                branch: self.branch.clone(),
                memory: self.memory.clone(),
                provider_options: self.chat.provider_options.clone(),
                declared_notes,
            },
        );
    }

    pub(super) fn compact_chat(&mut self, shown: String, focus: String) {
        if self.chat.busy {
            self.msg = "AI is working — Ctrl-C cancels".into();
            return;
        }
        let turns = llm::turn_count(&self.chat.msgs);
        if turns == 0 {
            self.msg = "nothing to compact yet".into();
            return;
        }
        if !self.refresh_memory() {
            return;
        }
        // the history is about to shrink, so the last measured size no longer holds
        self.chat.context_used = None;
        let Some(cfg) = self.chat.cfg.clone() else {
            let mut next = self.memory.clone();
            llm::record_turns_locally(&self.chat.msgs, &mut next);
            if self
                .save_chat_checkpoint(Vec::new(), Some(next), turns)
                .is_some()
                && self.chat.msgs.is_empty()
            {
                self.chat.items.push(Item::Info(format!(
                    "compacted {turns} turn(s) locally into folder memory (/memory to view)"
                )));
                self.chat.scroll = 0;
            }
            return;
        };
        self.run_text.clear();
        self.chat.items.push(Item::User(shown));
        self.chat.scroll = 0;
        self.chat.busy = true;
        self.chat.started = Instant::now();
        self.chat.last_ev = Instant::now();
        self.chat.cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.chat.wrap = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        self.chat.rx = Some(rx);
        llm::spawn_compact(
            cfg,
            self.root.clone(),
            self.chat.msgs.clone(),
            focus,
            tx,
            llm::Controls {
                cancel: self.chat.cancel.clone(),
                wrap: self.chat.wrap.clone(),
                owned: self.chat.owned.clone(),
                allowed: self.chat.allowed.clone(),
                read_folders: self.chat.read_folders.clone(),
                active_commands: self.chat.active_commands.clone(),
                branch: self.branch.clone(),
                memory: self.memory.clone(),
                provider_options: self.chat.provider_options.clone(),
                declared_notes: Vec::new(),
            },
        );
    }

    pub fn chat_poll(&mut self) {
        let Some(rx) = &self.chat.rx else { return };
        let evs: Vec<Ev> = rx.try_iter().collect();
        if !evs.is_empty() {
            self.chat.last_ev = Instant::now();
        }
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
                Ev::Retract => {
                    if self.chat.live && matches!(self.chat.items.last(), Some(Item::Assistant(_)))
                    {
                        self.chat.items.pop();
                    }
                    self.chat.live = false;
                }
                Ev::Tool(l) => {
                    self.chat.live = false;
                    self.chat.items.push(Item::Tool(l));
                }
                Ev::Stats(rounds, elapsed, usage) => {
                    if let Some(tokens) = usage.last_prompt() {
                        self.chat.context_used = Some(tokens);
                    }
                    self.chat
                        .items
                        .push(Item::Info(llm::stats(rounds, elapsed, usage)));
                }
                Ev::Info(s) => self.chat.items.push(Item::Info(s)),
                Ev::Ask(ask) => {
                    self.chat.live = false;
                    self.run_ask = Some(ask);
                }
                Ev::Compacted {
                    history,
                    memory,
                    turns,
                    reply,
                } => {
                    let kept =
                        self.save_chat_checkpoint(history, Some(memory), turns) == Some(true);
                    let _ = reply.send(kept.then(|| self.memory.clone()));
                }
                Ev::Done(m, memory, compacted) => {
                    self.run_ask = None;
                    self.chat.live = false;
                    self.chat.busy = false;
                    self.chat.rx = None;
                    let saved = self.save_chat_checkpoint(m, memory, compacted);
                    self.finish_fix(saved.is_some());
                }
                Ev::Err(e) => self.end_run_with_error(e),
            }
        }
    }

    fn refresh_memory(&mut self) -> bool {
        match memory::load(&self.root) {
            Ok(latest) => {
                self.memory = latest;
                true
            }
            Err(e) => {
                self.msg = format!("could not load folder memory: {e}");
                self.chat.items.push(Item::Error(self.msg.clone()));
                false
            }
        }
    }

    /// Save the chat with `proposed` memory. `None` when nothing could be saved, and
    /// `Some(false)` when the chat was saved but another window had changed memory, so
    /// `proposed` was not (the compacted turns are kept in the chat instead).
    fn save_chat_checkpoint(
        &mut self,
        msgs: Vec<serde_json::Value>,
        proposed: Option<Memory>,
        compacted: usize,
    ) -> Option<bool> {
        let snapshot = chat::snapshot(&self.chat, &msgs, false);
        let mut restored = None;
        let changed_memory = proposed.is_some();
        let result = memory::commit_chat(
            &self.root,
            self.chat.saved_revision,
            &snapshot,
            proposed,
            || {
                if compacted == 0 {
                    return Some(snapshot.clone());
                }
                let turns = chat::restore_turns(&self.chat.msgs, &msgs, compacted);
                let fallback = chat::snapshot(&self.chat, &turns, true);
                restored = Some(turns);
                Some(fallback)
            },
        );
        match result {
            Ok(saved) => {
                if saved.memory_conflict {
                    let message = if compacted > 0 {
                        "folder memory changed in another window. Chat saved with earlier turns intact"
                    } else {
                        "folder memory changed in another window. Chat saved without new memory notes"
                    };
                    self.chat.items.push(Item::Info(message.into()));
                } else if changed_memory {
                    for note in &saved.memory.notes {
                        if !self.memory.notes.contains(note) {
                            self.chat
                                .items
                                .push(Item::Info(format!("remembered: {note}")));
                        }
                    }
                }
                self.memory = saved.memory;
                self.chat.saved_revision = saved.revision;
                self.chat.msgs = if saved.memory_conflict {
                    restored.unwrap_or(msgs)
                } else {
                    msgs
                };
                if let Some(e) = saved.deferred {
                    self.chat.items.push(Item::Error(format!(
                        "checkpoint saved, but chat recovery is pending: {e}"
                    )));
                }
                Some(!saved.memory_conflict)
            }
            Err(e) => {
                self.msg = format!("could not save chat: {e}");
                self.chat.items.push(Item::Error(self.msg.clone()));
                None
            }
        }
    }

    /// `y` runs the command the AI asked for, `a` runs it and allows the same check or
    /// search without asking until ezcode closes, `n` or `Esc` declines it (the AI is
    /// told), and `Ctrl-C` declines and cancels the whole AI run.
    pub(super) fn run_ask_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if let Some(ask) = &mut self.run_ask {
            let page = ask.page_rows.saturating_sub(1).max(1);
            let delta = match k.code {
                KeyCode::Up | KeyCode::Char('k') => -1,
                KeyCode::Down | KeyCode::Char('j') => 1,
                KeyCode::PageUp => -(page as isize),
                KeyCode::PageDown => page as isize,
                _ => 0,
            };
            if delta != 0 {
                let scroll = ask.scroll.saturating_add_signed(delta).min(ask.max_scroll);
                if scroll != ask.scroll {
                    ask.scroll = scroll;
                    ask.can_approve = false;
                }
                return;
            }
            if matches!(k.code, KeyCode::Char('y' | 'a')) && !ctrl && !ask.can_approve {
                self.msg = "scroll to the end before approving the command".into();
                return;
            }
        }
        let mut all = None;
        let yes = match k.code {
            KeyCode::Char('y') if !ctrl => true,
            KeyCode::Char('a') if !ctrl => {
                let Some(ask) = self.run_ask.as_ref() else {
                    return;
                };
                let Some(prefix) = ask.allow_all.clone() else {
                    return;
                };
                if let Some(folder) = ask.read.clone() {
                    if let Ok(mut folders) = self.chat.read_folders.lock() {
                        folders.push(folder);
                    }
                } else if let Ok(mut allowed) = self.chat.allowed.lock() {
                    allowed.push(prefix.clone());
                }
                all = Some(prefix);
                true
            }
            KeyCode::Char('n') | KeyCode::Esc => false,
            KeyCode::Char('c') if ctrl => {
                self.cancel_ai();
                return;
            }
            _ => return,
        };
        if let Some(llm::RunAsk {
            cmd, reply, read, ..
        }) = self.run_ask.take()
        {
            let _ = reply.send(yes);
            self.msg = match (read.is_some(), all, yes) {
                (true, Some(folder), _) => {
                    format!("reading {cmd} · the AI may read {folder} until ezcode closes")
                }
                (true, None, true) => format!("reading {cmd}"),
                (true, None, false) => format!("did not read {cmd}"),
                (false, Some(prefix), _) => {
                    format!(
                        "running {cmd} · `{prefix}` now runs without asking until ezcode closes"
                    )
                }
                (false, None, true) => format!("running {cmd}"),
                (false, None, false) => format!("did not run {cmd}"),
            };
        }
    }

    /// A run ends with an error (or is cancelled): show it, keep the history as it was
    /// before the run, and finish any note fix or commit draft it belonged to.
    pub(super) fn end_run_with_error(&mut self, e: String) {
        self.run_ask = None;
        self.chat.live = false;
        self.chat.items.push(Item::Error(e));
        self.chat.busy = false;
        self.chat.rx = None;
        self.finish_fix(false);
    }

    /// Stop the AI run now. The worker thread may be blocked waiting for the model; it
    /// sees the flag (or its time limit) later, stops any running command, and exits,
    /// and whatever it still sends is dropped with the channel.
    pub(super) fn cancel_ai(&mut self) {
        if !self.chat.busy {
            return;
        }
        self.chat.cancel.store(true, Ordering::Relaxed);
        self.end_run_with_error("cancelled".into());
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

fn effort_status(effort: Option<&str>) -> String {
    match effort {
        None => "reasoning effort: off".into(),
        Some("low") => "reasoning effort: low (medium on final answer)".into(),
        Some(lvl) => format!("reasoning effort: {lvl}"),
    }
}
