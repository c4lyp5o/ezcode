//! Screen tests: they drive `App` on temporary git repositories and draw with
//! `TestBackend`. A fake server stands in for the AI.

use super::*;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, AtomicOrdering::Relaxed);
        let p = std::env::temp_dir().join(format!("ezcode-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }

    fn path(&self) -> PathBuf {
        self.0.clone()
    }
}

impl std::ops::Deref for TempDir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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
fn long_chat_blocks_expand_independently_by_keyboard_and_mouse() {
    use ratatui::crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    let d = TempDir::new("fold-chat");
    sh(&d, &["init", "-q"]);
    let mut app = App::new(d.path());
    app.chat.open = true;
    app.chat.typing = true;
    app.chat.input = "draft".into();
    let reply = format!(
        "Before\n```rust\n{}```\nMiddle\n~~~js\n{}~~~\nAfter",
        "    fn first() {}\n".repeat(18),
        "second();\n".repeat(20)
    );
    app.chat.items.push(Item::Assistant(reply.clone()));
    let mut terminal = Terminal::new(TestBackend::new(120, 25)).unwrap();
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let s = screen(&terminal);
    assert!(
        s.contains("Show rust · 18 lines")
            && s.contains("Show js · 20 lines")
            && s.contains("After"),
        "{s}"
    );
    app.key(KeyCode::Tab.into());
    app.key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    assert!(screen(&terminal).contains("fn first()"));
    let (row, _) = app.chat.folds.rows[0];
    app.mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: app.chat.rect.x + 3,
        row,
        modifiers: KeyModifiers::NONE,
    });
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    assert!(screen(&terminal).contains("Show rust"));
    app.key(KeyCode::Tab.into());
    app.key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    assert!(screen(&terminal).contains("second();"));
    assert_eq!(app.chat.input, "draft");
    assert!(matches!(&app.chat.items[0], Item::Assistant(t) if t == &reply));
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
    app.trust.path = Some(trust.clone());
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
        .trust
        .ask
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
    app.trust.path = Some(trust.clone());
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
        app.trust.ask.is_some() && app.is_dirty(),
        "save waits for an answer"
    );
    app.key(KeyCode::Char('n').into());
    assert!(!app.is_dirty(), "{}", app.msg);
    let on_disk = std::fs::read_to_string(d.join("note.txt")).unwrap();
    assert!(on_disk.ends_with("x\n"), "saved unformatted: {on_disk:?}");

    // Changing .ezcode in-session and pressing `r` invalidates session trust/skip and asks again
    app.trust.path = None; // session-only mode
    std::fs::write(d.join(".ezcode"), "format.txt = tr a-z A-Z\n").unwrap();
    app.key(KeyCode::Esc.into());
    app.key(ratatui::crossterm::event::KeyEvent::new(
        KeyCode::Char('r'),
        ratatui::crossterm::event::KeyModifiers::CONTROL,
    ));
    app.key(ratatui::crossterm::event::KeyEvent::new(
        KeyCode::Char('f'),
        ratatui::crossterm::event::KeyModifiers::CONTROL,
    ));
    assert!(app.trust.ask.is_some(), "new sig prompts in session mode");
    app.key(KeyCode::Char('n').into()); // skip this sig for session
    app.key(ratatui::crossterm::event::KeyEvent::new(
        KeyCode::Char('f'),
        ratatui::crossterm::event::KeyModifiers::CONTROL,
    ));
    assert!(app.trust.ask.is_none(), "same sig stays skipped");
    std::fs::write(d.join(".ezcode"), "format.txt = tr A-Z a-z\n").unwrap();
    app.key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
    app.key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
    assert!(
        app.trust.ask.is_some(),
        "in-session .ezcode edit must re-prompt after refresh"
    );
    app.key(KeyCode::Char('n').into());

    // Unsaved edits in Files cannot be silently overwritten by switching files or toggling views,
    // and can be discarded intentionally with `x` twice.
    app.key(KeyCode::Char('i').into());
    app.key(KeyCode::Char('!').into());
    app.key(KeyCode::Esc.into());
    assert!(app.is_dirty());
    let ezcode_idx = app
        .visible_all()
        .iter()
        .position(|&i| app.all[i] == ".ezcode")
        .unwrap();
    app.select(ezcode_idx);
    assert_eq!(app.open.as_ref().unwrap().path, "note.txt");
    assert!(app.msg.contains("unsaved changes"), "{}", app.msg);
    app.key(KeyCode::Char('f').into()); // to Diff
    app.key(KeyCode::Char('f').into()); // back to Files
    assert_eq!(app.open.as_ref().unwrap().path, "note.txt");
    assert!(app.is_dirty());
    app.key(KeyCode::Char('x').into());
    assert!(app.is_dirty() && app.msg.contains("press x again"));
    app.key(KeyCode::Char('x').into());
    assert!(!app.is_dirty());
    app.select(ezcode_idx);
    assert_eq!(app.open.as_ref().unwrap().path, ".ezcode");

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
    app.key(ratatui::crossterm::event::KeyEvent::new(
        ratatui::crossterm::event::KeyCode::Char('t'),
        ratatui::crossterm::event::KeyModifiers::CONTROL,
    ));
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

    // Back in Worktree base (`all changes vs HEAD`), discarding an already-staged new file
    // removes it from BOTH index and working tree instead of leaving it staged.
    app.key(KeyCode::Char('B').into());
    app.key(KeyCode::Char('B').into());
    assert_eq!(app.base(), crate::git::Base::Worktree);
    let i = app
        .visible_diff()
        .iter()
        .position(|&i| app.files[i].path == "new.txt")
        .unwrap();
    app.select(i);
    app.key(KeyCode::Char('x').into());
    app.key(KeyCode::Char('x').into());
    assert!(!d.join("new.txt").exists(), "{}", app.msg);
    assert!(
        !git_out(&d, &["diff", "--cached", "--name-only"]).contains("new.txt"),
        "must also unstage from index"
    );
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
    assert!(
        app.msg
            .contains("press M again to clear all 1 notes — cannot be undone"),
        "{}",
        app.msg
    );
    let review = std::fs::read_to_string(d.join(".git/ezcode-review.md")).unwrap();
    assert!(review.contains("- `a.txt:1`: why caps?"), "{review}");
    assert!(review.contains("  > one"), "{review}");
    // Any other key disarms the confirm, so M exports again instead of clearing.
    app.key(KeyCode::Char('j').into());
    app.key(KeyCode::Char('M').into());
    assert_eq!(app.notes.len(), 1, "{}", app.msg);
    // An armed hunk discard does not carry over to M.
    app.key(KeyCode::Char('x').into());
    assert!(app.msg.contains("press x again to discard"), "{}", app.msg);
    app.key(KeyCode::Char('M').into());
    assert_eq!(app.notes.len(), 1, "{}", app.msg);
    app.key(KeyCode::Char('M').into());
    assert!(app.notes.is_empty());
    assert!(App::new(d.clone()).notes.is_empty(), "clear is saved");
    std::fs::remove_dir_all(&d).ok();
}

/// Serve one canned JSON `/chat/completions` reply on localhost; returns the base URL.
fn fake_llm(content: &str) -> String {
    let body =
        serde_json::json!({"choices": [{"message": {"role": "assistant", "content": content}}]})
            .to_string();
    fake_llm_seq(vec![("application/json", body)])
}

/// Serve these replies to successive requests: (content type, body).
fn fake_llm_seq(replies: Vec<(&'static str, String)>) -> String {
    fake_llm_rec(replies).0
}

/// Like `fake_llm_seq`, and also records each request body.
fn fake_llm_rec(
    replies: Vec<(&'static str, String)>,
) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let rec = seen.clone();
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
            // a content type such as "502|application/json" answers with that status
            let (code, ctype) = ctype.split_once('|').unwrap_or(("200", ctype));
            let resp = format!(
                "HTTP/1.1 {code} X\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let text = String::from_utf8_lossy(&req).into_owned();
            let body_at = text.find("\r\n\r\n").map_or(0, |i| i + 4);
            rec.lock().unwrap().push(text[body_at..].to_string());
            c.write_all(resp.as_bytes()).unwrap();
        }
    });
    (url, seen)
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
    tx.send(crate::llm::Ev::Done(vec![], None, 0)).unwrap();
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
        max_steps: crate::llm::DEFAULT_MAX_STEPS,
        prompt_cache: false,
        max_output_tokens: None,
        reasoning_effort: None,
        run_commands: false,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: 64_000,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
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
        max_steps: crate::llm::DEFAULT_MAX_STEPS,
        prompt_cache: false,
        max_output_tokens: None,
        reasoning_effort: None,
        run_commands: false,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: 64_000,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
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
    assert!(app.notes_list.open);
    app.key(KeyCode::Char('j').into());
    app.key(KeyCode::Char(' ').into());
    assert_eq!(app.notes_list.picked.len(), 1);
    app.key(KeyCode::Char('a').into());
    assert!(!app.notes_list.open && app.chat.busy, "{}", app.msg);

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
        max_steps: crate::llm::DEFAULT_MAX_STEPS,
        prompt_cache: false,
        max_output_tokens: None,
        reasoning_effort: None,
        run_commands: false,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: 64_000,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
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
    app.chat.typing = true;
    app.key(KeyCode::Char('y').into());
    assert!(
        app.chat.input.is_empty(),
        "y goes to the popup, not the chat input"
    );
    app.chat.typing = false;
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
fn ai_can_propose_a_new_file_and_u_removes_it() {
    use ratatui::crossterm::event::KeyCode;
    let d = std::env::temp_dir().join(format!("ezcode-nf-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    sh(&d, &["init", "-q"]);
    std::fs::write(d.join("a.txt"), "one\n").unwrap();
    sh(&d, &["add", "."]);
    sh(&d, &["commit", "-qm", "init"]);
    std::fs::write(d.join("a.txt"), "ONE\n").unwrap();

    let reply = "Please apply this new file:\n\n@@@ EDIT scripts/e2e.sh\n@@@ WITH\n#!/usr/bin/env bash\necho hi\n@@@ END\n\
@@@ EDIT a.txt\n@@@ WITH\nclobber\n@@@ END\n@@@ EDIT ../outside.sh\n@@@ WITH\nx\n@@@ END\n\
@@@ EDIT .git/hooks/pre-commit\n@@@ WITH\nx\n@@@ END\n";
    let mut app = App::new(d.clone());
    app.chat.cfg = Some(crate::config::AiConfig {
        base_url: fake_llm(reply),
        api_key: String::new(),
        model: "test".into(),
        read_secrets: false,
        max_steps: crate::llm::DEFAULT_MAX_STEPS,
        prompt_cache: false,
        max_output_tokens: None,
        reasoning_effort: None,
        run_commands: false,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: 64_000,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
    });
    app.key(KeyCode::Char('R').into());
    let start = std::time::Instant::now();
    while app.chat.busy && start.elapsed().as_secs() < 10 {
        app.chat_poll();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    assert_eq!(app.proposals.len(), 1, "{:?}", app.proposals);
    assert!(app.msg.contains("3 skipped"), "{}", app.msg);
    let mut t = Terminal::new(TestBackend::new(100, 24)).unwrap();
    t.draw(|f| draw(f, &mut app)).unwrap();
    let s = screen(&t);
    assert!(
        s.contains("AI new file 1 of 1") && s.contains("+ echo hi"),
        "{s}"
    );

    app.key(KeyCode::Char('y').into());
    assert!(app.msg.starts_with("created scripts/e2e.sh"), "{}", app.msg);
    assert_eq!(
        std::fs::read_to_string(d.join("scripts/e2e.sh")).unwrap(),
        "#!/usr/bin/env bash\necho hi\n"
    );
    assert_eq!(std::fs::read_to_string(d.join("a.txt")).unwrap(), "ONE\n");
    assert!(!d.join(".git/hooks/pre-commit").exists());

    app.key(KeyCode::Char('U').into());
    assert!(!d.join("scripts/e2e.sh").exists(), "{}", app.msg);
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
        !app.commit_box.open && app.msg.contains("nothing staged"),
        "{}",
        app.msg
    );

    app.key(KeyCode::Char('y').into());
    app.key(KeyCode::Char('C').into());
    assert!(app.commit_box.open);
    assert!(
        app.commit_box.stat.contains("1 file changed"),
        "{}",
        app.commit_box.stat
    );
    let ctrl_s = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
    app.key(ctrl_s);
    assert!(
        app.commit_box.open && app.msg.contains("write a message"),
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
        !app.commit_box.open && app.msg.starts_with("committed "),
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
        max_steps: crate::llm::DEFAULT_MAX_STEPS,
        prompt_cache: false,
        max_output_tokens: None,
        reasoning_effort: None,
        run_commands: false,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: 64_000,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
    });
    app.key(KeyCode::Char('C').into());
    app.key(KeyCode::Tab.into());
    assert!(app.commit_box.drafting);
    let start = std::time::Instant::now();
    while app.chat.busy && start.elapsed().as_secs() < 10 {
        app.chat_poll();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(
        app.commit_box.input,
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
    app.key(KeyCode::Char('N').into());
    assert_eq!(app.scroll, hits[1]);
    app.key(KeyCode::Char('N').into());
    assert_eq!(app.scroll, hits[0]);
    assert!(app.msg.contains("(wrapped)"), "{}", app.msg);
    app.key(KeyCode::Char('P').into());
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
    assert!(app.line.on);
    key(&mut app, 'y');
    assert!(app.msg.contains("pick lines"), "{}", app.msg);
    key(&mut app, ' ');
    key(&mut app, ' ');
    assert_eq!(app.line.picked.len(), 2);
    let mut t = Terminal::new(TestBackend::new(100, 20)).unwrap();
    t.draw(|f| draw(f, &mut app)).unwrap();
    let s = screen(&t);
    assert_eq!(s.matches('✓').count(), 2, "{s}");
    assert!(s.lines().last().unwrap().contains("Space pick"), "{s}");
    key(&mut app, 'y');
    assert!(!app.line.on, "{}", app.msg);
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
        app.line.picked.is_empty(),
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

    app.key(KeyCode::Char('b').into());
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

    // Partially unstaging one line of a newly added staged file works via git apply --cached -R
    std::fs::write(d.join("brand_new.txt"), "one\ntwo\nthree\n").unwrap();
    sh(&d, &["add", "brand_new.txt"]);
    app.reload(true);
    let idx = app
        .visible_diff()
        .iter()
        .position(|&i| app.files[i].path == "brand_new.txt")
        .unwrap();
    app.select(idx);
    key(&mut app, 'V');
    key(&mut app, 'j');
    key(&mut app, ' '); // pick "two"
    key(&mut app, 'u');
    assert_eq!(
        git_out(&d, &["show", ":brand_new.txt"]),
        "one\nthree\n",
        "{}",
        app.msg
    );

    // Bracketed paste routes into compare, filter, search, note, and commit prompts
    app.key(KeyCode::Char('B').into());
    assert_eq!(app.base(), crate::git::Base::Worktree);
    key(&mut app, 'c');
    app.paste("HEAD\n");
    assert_eq!(app.compare_input, "HEAD");
    app.key(KeyCode::Esc.into());

    key(&mut app, '/');
    app.paste("brand\n");
    assert_eq!(app.filter, "brand");
    app.key(KeyCode::Esc.into());

    app.key(KeyCode::Char('S').into());
    assert!(app.searching);
    app.paste("two\n");
    assert_eq!(app.search_input, "two");
    app.key(KeyCode::Esc.into());

    key(&mut app, 'C');
    assert!(app.commit_box.open);
    app.paste("Subject\r\n\r\nBody");
    assert_eq!(app.commit_box.input, "Subject\n\nBody");
    app.key(KeyCode::Esc.into());

    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn ai_answers_when_its_tool_rounds_run_out() {
    use serde_json::json;
    let d = std::env::temp_dir().join(format!("ezcode-bd-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    sh(&d, &["init", "-q"]);
    std::fs::write(d.join("a.txt"), "one\n").unwrap();
    sh(&d, &["add", "."]);
    sh(&d, &["commit", "-qm", "init"]);
    let call = |id: &str| {
        sse(&[
            json!({"tool_calls": [{"index": 0, "id": id, "type": "function", "function": {"name": "list_files", "arguments": "{}"}}]}),
        ])
    };
    let run = |final_reply: (&'static str, String)| {
        let (url, seen) = fake_llm_rec(vec![call("c1"), call("c2"), final_reply]);
        let mut app = App::new(d.clone());
        app.chat.cfg = Some(crate::config::AiConfig {
            base_url: url,
            api_key: String::new(),
            model: "test".into(),
            read_secrets: false,
            max_steps: 2,
            prompt_cache: true,
            max_output_tokens: Some(1234),
            reasoning_effort: Some("low".into()),
            run_commands: false,
            commands: vec![],
            timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
            context: 64_000,
            context_set: false,
            compact_at: crate::llm::DEFAULT_COMPACT_AT,
        });
        app.chat_send("review the repo".into());
        let start = std::time::Instant::now();
        while app.chat.busy && start.elapsed().as_secs() < 10 {
            app.chat_poll();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let bodies = seen.lock().unwrap().clone();
        (app, bodies)
    };

    let (app, bodies) = run(sse(&[json!({"content": "Here is what I found."})]));
    assert_eq!(bodies.len(), 3, "two tool rounds, then one answer round");
    let req = |b: &String| serde_json::from_str::<serde_json::Value>(b).unwrap();
    assert!(req(&bodies[1])["tool_choice"].is_null());
    assert_eq!(
        req(&bodies[2])["tool_choice"],
        "none",
        "tools off for the answer"
    );
    let repo_name = d.file_name().unwrap().to_string_lossy();
    assert_eq!(
        req(&bodies[0])["prompt_cache_key"],
        format!("ezcode:{repo_name}:test")
    );
    assert_eq!(req(&bodies[0])["max_completion_tokens"], 1234);
    assert_eq!(req(&bodies[0])["reasoning_effort"], "low");
    assert_eq!(req(&bodies[1])["reasoning_effort"], "medium");
    assert_eq!(req(&bodies[2])["reasoning_effort"], "medium");
    assert_eq!(req(&bodies[0])["tools"], req(&bodies[1])["tools"]);
    assert!(
        bodies[2].contains("used all 2 rounds"),
        "the model is told why"
    );
    let tools: Vec<&String> = app
        .chat
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Tool(t) => Some(t),
            _ => None,
        })
        .collect();
    assert!(
        tools[0].ends_with("· 1/2") && tools[1].ends_with("· 2/2"),
        "{tools:?}"
    );
    let n = app.chat.items.len();
    assert!(matches!(&app.chat.items[n - 2], Item::Assistant(t) if t == "Here is what I found."));
    assert!(
        matches!(&app.chat.items[n - 1], Item::Info(t) if t.starts_with("2 rounds · ")),
        "the run ends with what it cost"
    );

    // a model that still asks for a tool gets a clear message, and the call is not run
    let (app, bodies) = run(call("c3"));
    assert_eq!(bodies.len(), 3);
    let n = app.chat.items.len();
    assert!(
        matches!(&app.chat.items[n - 2], Item::Assistant(t) if t.contains("used all 2 tool rounds"))
    );
    assert_eq!(
        app.chat
            .items
            .iter()
            .filter(|i| matches!(i, Item::Tool(_)))
            .count(),
        2
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn enter_makes_the_ai_answer_now() {
    use serde_json::json;
    let d = std::env::temp_dir().join(format!("ezcode-wr-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    sh(&d, &["init", "-q"]);
    let mut app = App::new(d.clone());
    app.chat.busy = true;
    app.chat.typing = true;
    app.key(ratatui::crossterm::event::KeyCode::Enter.into());
    assert!(app.chat.wrap.load(std::sync::atomic::Ordering::Relaxed));
    assert!(app.msg.contains("answer with what it has"), "{}", app.msg);

    // with the flag set, the next round is the answer round: tools off, and the model told why
    let (url, seen) = fake_llm_rec(vec![sse(&[json!({"content": "Short answer."})])]);
    let cfg = crate::config::AiConfig {
        base_url: url,
        api_key: String::new(),
        model: "test".into(),
        read_secrets: false,
        max_steps: crate::llm::DEFAULT_MAX_STEPS,
        prompt_cache: false,
        max_output_tokens: None,
        reasoning_effort: None,
        run_commands: false,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: 64_000,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let wrap = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let msgs = vec![json!({"role": "user", "content": "review"})];
    crate::llm::spawn(
        cfg,
        d.clone(),
        crate::git::Base::Worktree,
        msgs,
        tx,
        crate::llm::Controls {
            wrap,
            ..Default::default()
        },
    );
    let mut texts = vec![];
    for ev in rx.iter() {
        match ev {
            crate::llm::Ev::Text(t) => texts.push(t),
            crate::llm::Ev::Done(..) | crate::llm::Ev::Err(_) => break,
            _ => {}
        }
    }
    assert_eq!(texts, vec!["Short answer."]);
    let body: serde_json::Value = serde_json::from_str(&seen.lock().unwrap()[0]).unwrap();
    assert_eq!(body["tool_choice"], "none");
    assert!(body.to_string().contains("asked you to answer now"));
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn check_edits_runs_in_a_copy_and_leaves_the_repo_alone() {
    use serde_json::json;
    let d = std::env::temp_dir().join(format!("ezcode-ce-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    sh(&d, &["init", "-q"]);
    std::fs::write(d.join("a.txt"), "old\n").unwrap();
    std::fs::write(d.join("empty.txt"), "").unwrap();
    sh(&d, &["add", "."]);
    sh(
        &d,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-qm",
            "init",
        ],
    );
    let edits = "@@@ EDIT a.txt\nold\n@@@ WITH\nnew\n@@@ END\n";
    let call = |id: &str, args: serde_json::Value| {
        sse(&[
            json!({"tool_calls": [{"index": 0, "id": id, "type": "function",
            "function": {"name": "check_edits", "arguments": args.to_string()}}]}),
        ])
    };
    // a diff against an empty file prints a.txt as the command sees it
    let (url, seen) = fake_llm_rec(vec![
        call(
            "c1",
            json!({"edits": edits, "command": "git diff --no-index empty.txt a.txt"}),
        ),
        call(
            "c2",
            json!({"edits": "@@@ EDIT a.txt\nmissing\n@@@ WITH\nx\n@@@ END\n", "command": "git diff --no-index empty.txt a.txt"}),
        ),
        sse(&[json!({"content": "Checked."})]),
    ]);
    let cfg = crate::config::AiConfig {
        base_url: url,
        api_key: String::new(),
        model: "test".into(),
        read_secrets: false,
        max_steps: crate::llm::DEFAULT_MAX_STEPS,
        prompt_cache: false,
        max_output_tokens: None,
        reasoning_effort: None,
        run_commands: true,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: 64_000,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
    };
    let (tx, rx) = std::sync::mpsc::channel();
    crate::llm::spawn(
        cfg,
        d.clone(),
        crate::git::Base::Worktree,
        vec![json!({"role": "user", "content": "fix it"})],
        tx,
        Default::default(),
    );
    let (mut places, mut infos) = (vec![], vec![]);
    for ev in rx.iter() {
        match ev {
            crate::llm::Ev::Ask(ask) => {
                places.push(ask.place.clone().unwrap_or_default());
                ask.reply.send(true).unwrap();
            }
            crate::llm::Ev::Info(i) => infos.push(i),
            crate::llm::Ev::Err(e) => {
                infos.push(e);
                break;
            }
            crate::llm::Ev::Done(..) => break,
            _ => {}
        }
    }
    let bodies = seen.lock().unwrap().clone();
    assert_eq!(
        places.len(),
        1,
        "an edit that does not apply is not run: {places:?} {infos:?}"
    );
    assert!(places[0].contains("temporary copy") && places[0].contains("a.txt"));
    assert!(bodies[1].contains("+new"), "the command saw the edit");
    assert!(!bodies[1].contains("+old"));
    assert!(bodies[1].contains("the user's files are unchanged"));
    assert!(bodies[2].contains("could not apply the edit to a.txt"));
    assert_eq!(std::fs::read_to_string(d.join("a.txt")).unwrap(), "old\n");
    let leftovers = std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(&format!("ezcode-check-{}-", std::process::id()))
        })
        .count();
    assert_eq!(leftovers, 0, "copies are deleted");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn answer_round_drops_tool_choice_when_the_server_refuses_it() {
    use serde_json::json;
    let d = std::env::temp_dir().join(format!("ezcode-tc-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    sh(&d, &["init", "-q"]);
    // as one real server answers: only "auto" is supported
    let refuse = (
        "400|application/json",
        json!({"error": {"message": "only `\"auto\"` is supported for `tool_choice`. `\"none\"`, `\"required\"`, and named function choices are not currently supported"}}).to_string(),
    );
    let (url, seen) = fake_llm_rec(vec![
        refuse,
        sse(&[json!({"content": "Short answer."})]),
        sse(&[json!({"content": "Second answer."})]),
    ]);
    let cfg = crate::config::AiConfig {
        base_url: url,
        api_key: String::new(),
        model: "test".into(),
        read_secrets: false,
        max_steps: crate::llm::DEFAULT_MAX_STEPS,
        prompt_cache: false,
        max_output_tokens: None,
        reasoning_effort: None,
        run_commands: false,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: 64_000,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
    };
    let provider = crate::llm::ProviderOptions::default();
    let ask = |cfg: crate::config::AiConfig| {
        let (tx, rx) = std::sync::mpsc::channel();
        crate::llm::spawn(
            cfg,
            d.clone(),
            crate::git::Base::Worktree,
            vec![json!({"role": "user", "content": "review"})],
            tx,
            crate::llm::Controls {
                wrap: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
                provider_options: provider.clone(),
                ..Default::default()
            },
        );
        let mut texts = vec![];
        for ev in rx.iter() {
            match ev {
                crate::llm::Ev::Text(t) => texts.push(t),
                crate::llm::Ev::Err(e) => texts.push(format!("error: {e}")),
                crate::llm::Ev::Done(..) => break,
                _ => {}
            }
        }
        texts
    };
    assert_eq!(ask(cfg.clone()), vec!["Short answer."]);
    // the next run on the same server does not send it again
    assert_eq!(ask(cfg), vec!["Second answer."]);
    let bodies: Vec<serde_json::Value> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|b| serde_json::from_str(b).unwrap())
        .collect();
    assert_eq!(bodies.len(), 3);
    assert_eq!(bodies[0]["tool_choice"], "none");
    assert!(bodies[1]["tool_choice"].is_null(), "retried without it");
    assert!(
        bodies[2]["tool_choice"].is_null(),
        "remembered for this server"
    );
    assert!(bodies[1].to_string().contains("Do not call tools"));
    std::fs::remove_dir_all(&d).ok();
}

/// A `text/event-stream` body of these deltas that ends with this `finish_reason`.
fn sse_ending(deltas: &[serde_json::Value], why: &str) -> (&'static str, String) {
    let (ctype, body) = sse(deltas);
    let end = format!(
        "data: {}\n\ndata: [DONE]\n\n",
        serde_json::json!({"choices": [{"delta": {}, "finish_reason": why}]})
    );
    (ctype, body.replace("data: [DONE]\n\n", &end))
}

/// Ask once with this output limit; return the texts, the infos and the request bodies.
fn ask_with_limit(
    tag: &str,
    replies: Vec<(&'static str, String)>,
    max_output_tokens: Option<usize>,
) -> (Vec<String>, Vec<String>, Vec<serde_json::Value>) {
    use serde_json::json;
    let d = std::env::temp_dir().join(format!("ezcode-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    sh(&d, &["init", "-q"]);
    let (url, seen) = fake_llm_rec(replies);
    let cfg = crate::config::AiConfig {
        base_url: url,
        api_key: String::new(),
        model: "test".into(),
        read_secrets: false,
        max_steps: crate::llm::DEFAULT_MAX_STEPS,
        prompt_cache: false,
        max_output_tokens,
        reasoning_effort: None,
        run_commands: false,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: 200_000,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
    };
    let (tx, rx) = std::sync::mpsc::channel();
    crate::llm::spawn(
        cfg,
        d.clone(),
        crate::git::Base::Worktree,
        vec![json!({"role": "user", "content": "fix it"})],
        tx,
        Default::default(),
    );
    let (mut texts, mut infos) = (vec![], vec![]);
    for ev in rx.iter() {
        match ev {
            crate::llm::Ev::Text(t) => texts.push(t),
            crate::llm::Ev::Info(i) => infos.push(i),
            crate::llm::Ev::Err(e) => texts.push(format!("error: {e}")),
            crate::llm::Ev::Done(..) => break,
            _ => {}
        }
    }
    std::fs::remove_dir_all(&d).ok();
    let bodies = seen
        .lock()
        .unwrap()
        .iter()
        .map(|b| serde_json::from_str(b).unwrap())
        .collect();
    (texts, infos, bodies)
}

#[test]
fn a_reply_cut_off_by_the_default_limit_is_asked_again_with_a_higher_one() {
    use serde_json::json;
    let (texts, infos, bodies) = ask_with_limit(
        "cut",
        vec![
            sse_ending(&[json!({"content": "Let me check the tests"})], "length"),
            sse(&[json!({"content": "Fixed."})]),
        ],
        Some(crate::llm::DEFAULT_MAX_OUTPUT_TOKENS),
    );
    assert_eq!(
        texts,
        vec!["Fixed."],
        "the cut-off text is never the answer"
    );
    // a chat starts at the work limit, not the default 4096 (llm::work_output_cap)
    assert!(
        infos.iter().any(|i| i.contains("16384-token output limit")),
        "{infos:?}"
    );
    assert_eq!(bodies[0]["max_completion_tokens"], 16_384);
    assert_eq!(bodies[1]["max_completion_tokens"], 32_768);
    assert_eq!(
        bodies[0]["messages"], bodies[1]["messages"],
        "the same round again"
    );
}

#[test]
fn a_reply_cut_off_by_the_users_limit_is_redone_and_then_reported() {
    use serde_json::json;
    let cut = || sse_ending(&[json!({"content": "@@@ EDIT a.rs\nold"})], "length");
    let (texts, _, bodies) = ask_with_limit("cutu", vec![cut(), cut(), cut()], Some(1_000));
    assert_eq!(bodies.len(), 3, "asked again twice, never past MAX_REDOS");
    assert!(
        bodies.iter().all(|b| b["max_completion_tokens"] == 1_000),
        "user's limit stays"
    );
    let last = bodies[1]["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert!(
        last["content"]
            .as_str()
            .unwrap()
            .contains("cut off by the output limit")
    );
    assert_eq!(texts.len(), 1);
    assert!(
        texts[0].contains("cut off by the 1000-token output limit"),
        "{texts:?}"
    );
    assert!(
        !texts[0].contains("@@@ EDIT"),
        "half an edit is never shown"
    );
}

#[test]
fn an_empty_reply_is_asked_again() {
    use serde_json::json;
    let (texts, infos, bodies) = ask_with_limit(
        "empty",
        vec![
            sse(&[json!({"content": "  "})]),
            sse(&[json!({"content": "Done."})]),
        ],
        None,
    );
    assert_eq!(texts, vec!["Done."]);
    assert!(infos.iter().any(|i| i.contains("empty")), "{infos:?}");
    let last = bodies[1]["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert!(
        last["content"]
            .as_str()
            .unwrap()
            .contains("Your last reply was empty")
    );
}

#[test]
fn a_broken_stream_is_asked_again_once() {
    use serde_json::json;
    let broken = || {
        let (ctype, body) = sse(&[json!({"content": "Half"})]);
        let bad = body.replace(
            "data: [DONE]",
            r#"data: {"error": {"message": "malformed tool call"}}"#,
        );
        (ctype, bad)
    };
    let (texts, infos, bodies) = ask_with_limit(
        "glitch",
        vec![broken(), sse(&[json!({"content": "Ok."})])],
        None,
    );
    assert_eq!(texts, vec!["Ok."]);
    assert!(
        infos.iter().any(|i| i.contains("malformed tool call")),
        "{infos:?}"
    );
    assert_eq!(bodies.len(), 2);
    let (texts, _, bodies) = ask_with_limit("glitch2", vec![broken(), broken()], None);
    assert_eq!(bodies.len(), 2, "only once");
    assert_eq!(texts, vec!["error: stream error: malformed tool call"]);
}

#[test]
fn ai_is_reminded_to_wrap_up_midway() {
    use serde_json::json;
    let d = std::env::temp_dir().join(format!("ezcode-nu-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    sh(&d, &["init", "-q"]);
    let call = |id: String| {
        sse(&[
            json!({"tool_calls": [{"index": 0, "id": id, "type": "function", "function": {"name": "list_files", "arguments": "{}"}}]}),
        ])
    };
    let mut replies: Vec<_> = (0..3).map(|i| call(format!("c{i}"))).collect();
    replies.push(sse(&[json!({"content": "Done."})]));
    let (url, seen) = fake_llm_rec(replies);
    let cfg = crate::config::AiConfig {
        base_url: url,
        api_key: String::new(),
        model: "test".into(),
        read_secrets: false,
        max_steps: 6,
        prompt_cache: false,
        max_output_tokens: None,
        reasoning_effort: None,
        run_commands: false,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: 64_000,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let msgs = vec![json!({"role": "user", "content": "review"})];
    crate::llm::spawn(
        cfg,
        d.clone(),
        crate::git::Base::Worktree,
        msgs,
        tx,
        Default::default(),
    );
    for ev in rx.iter() {
        if matches!(ev, crate::llm::Ev::Done(..) | crate::llm::Ev::Err(_)) {
            break;
        }
    }
    let bodies = seen.lock().unwrap().clone();
    assert_eq!(bodies.len(), 4);
    let nudged: Vec<bool> = bodies.iter().map(|b| b.contains("Wrap up")).collect();
    assert_eq!(
        nudged,
        vec![false, false, true, false],
        "reminded once, at 40 percent of the budget"
    );
    assert!(bodies[2].contains("used 2 of 6 rounds"));
    let nudged_request: serde_json::Value = serde_json::from_str(&bodies[2]).unwrap();
    assert!(
        nudged_request["tool_choice"].is_null(),
        "a reminder, not a stop: tools stay on"
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn busy_server_is_retried_and_other_errors_are_not() {
    use serde_json::json;
    let d = std::env::temp_dir().join(format!("ezcode-rt-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    sh(&d, &["init", "-q"]);
    let run = |replies: Vec<(&'static str, String)>| {
        let (url, seen) = fake_llm_rec(replies);
        let cfg = crate::config::AiConfig {
            base_url: url,
            api_key: String::new(),
            model: "test".into(),
            read_secrets: false,
            max_steps: crate::llm::DEFAULT_MAX_STEPS,
            prompt_cache: false,
            max_output_tokens: None,
            reasoning_effort: None,
            run_commands: false,
            commands: vec![],
            timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
            context: 64_000,
            context_set: false,
            compact_at: crate::llm::DEFAULT_COMPACT_AT,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let msgs = vec![json!({"role": "user", "content": "hi"})];
        crate::llm::spawn(
            cfg,
            d.clone(),
            crate::git::Base::Worktree,
            msgs,
            tx,
            Default::default(),
        );
        let mut evs = vec![];
        for ev in rx.iter() {
            let end = matches!(ev, crate::llm::Ev::Done(..) | crate::llm::Ev::Err(_));
            evs.push(match ev {
                crate::llm::Ev::Tool(t) => format!("tool:{t}"),
                crate::llm::Ev::Text(t) => format!("text:{t}"),
                crate::llm::Ev::Err(e) => format!("err:{e}"),
                _ => continue,
            });
            if end {
                break;
            }
        }
        (evs, seen.lock().unwrap().len())
    };
    let busy = r#"{"error":{"message":"all combo endpoints are in cooldown"}}"#.to_string();

    let (evs, n) = run(vec![
        ("502|application/json", busy.clone()),
        sse(&[json!({"content": "Hello."})]),
    ]);
    assert_eq!(n, 2, "retried once");
    assert_eq!(evs, vec!["tool:retrying in 1s (HTTP 502)", "text:Hello."]);

    let (evs, n) = run(vec![(
        "400|application/json",
        r#"{"error":{"message":"bad model"}}"#.into(),
    )]);
    assert_eq!(n, 1, "a client error is not retried");
    assert_eq!(evs, vec!["err:HTTP 400: bad model"]);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn light_tasks_use_the_same_model() {
    use serde_json::json;
    let d = std::env::temp_dir().join(format!("ezcode-fm-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    sh(&d, &["init", "-q"]);
    let request_for = |ask: &str| {
        let (url, seen) = fake_llm_rec(vec![sse(&[json!({"content": "ok"})])]);
        let mut app = App::new(d.clone());
        app.chat.cfg = Some(crate::config::AiConfig {
            base_url: url,
            api_key: String::new(),
            model: "strong".into(),
            read_secrets: false,
            max_steps: crate::llm::DEFAULT_MAX_STEPS,
            prompt_cache: false,
            max_output_tokens: None,
            reasoning_effort: None,
            run_commands: false,
            commands: vec![],
            timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
            context: 64_000,
            context_set: false,
            compact_at: crate::llm::DEFAULT_COMPACT_AT,
        });
        app.chat_send(ask.into());
        let start = std::time::Instant::now();
        while app.chat.busy && start.elapsed().as_secs() < 10 {
            app.chat_poll();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let body: serde_json::Value = serde_json::from_str(&seen.lock().unwrap()[0]).unwrap();
        body
    };
    let summary = request_for("/summary");
    let review = request_for("/review");
    assert_eq!(summary["model"], "strong");
    assert_eq!(review["model"], "strong");
    assert_eq!(
        summary["messages"][0]["content"], review["messages"][0]["content"],
        "system prompt stays identical across task budgets so prompt caching hits"
    );
    assert!(
        summary["messages"][1]["content"]
            .as_str()
            .unwrap()
            .contains("Budget for this request: 8 rounds")
    );
    assert_eq!(request_for("why is this slow?")["model"], "strong");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn version_matches_version_md() {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/VERSION.md"))
        .expect("VERSION.md must exist");
    let expected = format!("Current: v{}", env!("CARGO_PKG_VERSION"));
    assert!(text.contains(&expected), "VERSION.md missing `{expected}`");
}

#[test]
fn help_is_spaced_and_scrolls_when_short() {
    use ratatui::crossterm::event::KeyCode;
    let d = std::env::temp_dir().join(format!("ezcode-help-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    sh(&d, &["init", "-q"]);
    let mut app = App::new(d.clone());
    app.key(KeyCode::Char('?').into());

    // wide: two columns, everything fits, a blank line between sections
    let mut t = Terminal::new(TestBackend::new(160, 50)).unwrap();
    t.draw(|f| draw(f, &mut app)).unwrap();
    let s = screen(&t);
    let row = |needle: &str| s.lines().position(|l| l.contains(needle)).unwrap();
    assert_eq!(row("Move around"), row("AI"), "two columns: {s}");
    assert!(s.contains("press any key to close"), "{s}");
    let gap = s.lines().nth(row("Review the diff") - 1).unwrap();
    assert!(
        !gap.contains("filter") && !gap.contains("search"),
        "blank line: {s}"
    );

    // short: one column with a scroll hint; j scrolls, another key closes
    let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
    t.draw(|f| draw(f, &mut app)).unwrap();
    let s = screen(&t);
    assert!(
        s.contains("j / k scroll") && s.contains("Move around"),
        "{s}"
    );
    for _ in 0..200 {
        app.key(KeyCode::Char('j').into());
    }
    t.draw(|f| draw(f, &mut app)).unwrap();
    let s = screen(&t);
    assert!(s.contains("quit") && !s.contains("Move around"), "{s}");
    assert!(app.help);
    app.key(KeyCode::Char('x').into());
    assert!(!app.help);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn mouse_reaches_list_chat_notes_and_popups() {
    use ratatui::crossterm::event::{
        KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    let at = |kind, column, row| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let click = |c, r| at(MouseEventKind::Down(MouseButton::Left), c, r);
    let d = std::env::temp_dir().join(format!("ezcode-mouse-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    sh(&d, &["init", "-q"]);
    std::fs::write(d.join("a.txt"), "one\ntwo\n").unwrap();
    std::fs::write(d.join("b.txt"), "x\n").unwrap();
    sh(&d, &["add", "."]);
    sh(&d, &["commit", "-qm", "init"]);
    std::fs::write(d.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(d.join("b.txt"), "y\n").unwrap();
    let mut app = App::new(d.clone());
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    let mut redraw = |app: &mut App| {
        t.draw(|f| draw(f, app)).unwrap();
    };

    // wheel over the file list moves through files
    redraw(&mut app);
    let r = app.list_rect;
    assert_eq!(app.sel(), 0);
    app.mouse(at(MouseEventKind::ScrollDown, r.x + 2, r.y + 2));
    assert_eq!(app.sel(), 1);

    // click the chat input to type, a ref to jump, elsewhere to leave
    app.key(KeyCode::Char('a').into());
    app.chat.items = vec![crate::chat::Item::Assistant("see a.txt:2".into())];
    app.chat.refs = vec![("a.txt".into(), 2)];
    redraw(&mut app);
    let c = app.chat.rect;
    app.mouse(click(c.x + 3, app.chat.input_row));
    assert!(app.chat.typing);
    let (row, _) = app.chat.ref_rows[0];
    app.mouse(click(c.x + 3, row));
    assert!(!app.chat.typing);
    assert!(app.view == crate::app::View::Files);
    assert_eq!(app.all[app.visible_all()[app.sel()]], "a.txt");
    app.key(KeyCode::Char('a').into());
    app.mouse(click(r.x + 2, r.y + 2));
    assert!(
        !app.chat.typing,
        "a click outside the panel leaves the input"
    );

    // notes list: clicking the [ ] box picks the note
    let note = crate::notes::Note {
        path: "a.txt".into(),
        line: 2,
        old: false,
        code: "TWO".into(),
        text: "lower it".into(),
        ai: false,
        stale: false,
    };
    app.notes = vec![note.clone(), note.clone()];
    app.notes_list.open = true;
    redraw(&mut app);
    let pr = app.popup_rect;
    app.mouse(click(pr.x + 2, pr.y + 2));
    assert!(app.notes_list.picked.contains(&1) && app.notes_list.sel == 1);
    app.mouse(at(MouseEventKind::ScrollUp, pr.x + 5, pr.y + 2));
    assert_eq!(app.notes_list.sel, 0);
    app.notes_list.open = false;

    // AI edit popup: "y apply" is clickable
    app.proposals = vec![(
        crate::propose::Proposal {
            path: "a.txt".into(),
            note: None,
            old: "TWO".into(),
            new: "two".into(),
        },
        None,
    )];
    redraw(&mut app);
    let pr = app.popup_rect;
    app.mouse(click(pr.x + 3, pr.y + pr.height - 2));
    assert!(app.proposals.is_empty());
    assert_eq!(
        std::fs::read_to_string(d.join("a.txt")).unwrap(),
        "one\ntwo\n"
    );

    // help: the wheel scrolls, a click closes
    app.key(KeyCode::Char('?').into());
    app.mouse(at(MouseEventKind::ScrollDown, 10, 10));
    assert_eq!(app.help_scroll, 3);
    app.mouse(click(10, 10));
    assert!(!app.help);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn drag_selects_and_copies_code_without_the_gutter() {
    use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let at = |kind, column, row| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let d = std::env::temp_dir().join(format!("ezcode-drag-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    sh(&d, &["init", "-q"]);
    std::fs::write(d.join("a.txt"), "alpha\nbeta\ngamma\n").unwrap();
    sh(&d, &["add", "."]);
    sh(&d, &["commit", "-qm", "init"]);
    std::fs::write(d.join("a.txt"), "alpha\nBETA\ngamma\n").unwrap();
    let mut app = App::new(d.clone());
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    let mut redraw = |app: &mut App| {
        t.draw(|f| draw(f, app)).unwrap();
    };
    redraw(&mut app);
    let s = {
        let mut t2 = Terminal::new(TestBackend::new(120, 30)).unwrap();
        t2.draw(|f| draw(f, &mut app)).unwrap();
        screen(&t2)
    };
    let row = |needle: &str| s.lines().position(|l| l.contains(needle)).unwrap() as u16;
    let cr = app.content_rect;

    // drag from the left edge of "alpha" (inside the gutter) to the end of "BETA"
    let (r0, r1) = (row("alpha"), row("BETA"));
    app.mouse(at(MouseEventKind::Down(MouseButton::Left), cr.x, r0));
    redraw(&mut app);
    app.mouse(at(
        MouseEventKind::Drag(MouseButton::Left),
        cr.x + cr.width - 1,
        r1,
    ));
    redraw(&mut app);
    app.mouse(at(
        MouseEventKind::Up(MouseButton::Left),
        cr.x + cr.width - 1,
        r1,
    ));
    assert_eq!(app.copied, "alpha\nbeta\nBETA", "{s}");
    assert!(app.msg.contains("copied 3 lines"), "{}", app.msg);

    // a plain click copies nothing and clears the selection
    app.copied.clear();
    app.mouse(at(MouseEventKind::Down(MouseButton::Left), cr.x + 20, r0));
    redraw(&mut app);
    app.mouse(at(MouseEventKind::Up(MouseButton::Left), cr.x + 20, r0));
    assert!(app.copied.is_empty() && app.drag.is_none());

    // Files view: its 8-cell gutter is left out too
    app.key(ratatui::crossterm::event::KeyCode::Char('f').into());
    redraw(&mut app);
    let cr = app.content_rect;
    app.mouse(at(MouseEventKind::Down(MouseButton::Left), cr.x, cr.y));
    redraw(&mut app);
    app.mouse(at(
        MouseEventKind::Drag(MouseButton::Left),
        cr.x + 30,
        cr.y + 1,
    ));
    redraw(&mut app);
    app.mouse(at(
        MouseEventKind::Up(MouseButton::Left),
        cr.x + 30,
        cr.y + 1,
    ));
    assert_eq!(app.copied, "alpha\nBETA");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn notes_deletion_keeps_picked_indices_and_renamed_secrets_hide_in_context() {
    use ratatui::crossterm::event::KeyCode;
    let d = std::env::temp_dir().join(format!("ezcode-s4-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    sh(&d, &["init", "-q"]);
    std::fs::write(d.join(".env"), "API_TOKEN=SUPERSECRET\n").unwrap();
    std::fs::write(d.join("a.rs"), "fn a() {\n    one();\n    two();\n}\n").unwrap();
    sh(&d, &["add", "-f", ".env", "a.rs"]);
    sh(&d, &["commit", "-qm", "init"]);
    // rename `.env` to `config.txt` and modify it so `old_path` carries the secret name
    sh(&d, &["mv", ".env", "config.txt"]);
    std::fs::write(d.join("config.txt"), "API_TOKEN=CHANGEDSECRET\n").unwrap();

    let mut app = App::new(d.clone());
    // select `config.txt` (renamed from `.env`) and ensure `chat_request` hides its diff
    let (url, seen) = fake_llm_rec(vec![sse(&[serde_json::json!({"content": "ok"})])]);
    app.chat.cfg = Some(crate::config::AiConfig {
        base_url: url,
        api_key: String::new(),
        model: "test".into(),
        read_secrets: false,
        max_steps: 4,
        prompt_cache: false,
        max_output_tokens: None,
        reasoning_effort: None,
        run_commands: false,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: 64_000,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
    });
    app.chat_send("what changed?".into());
    let start = std::time::Instant::now();
    while app.chat.busy && start.elapsed().as_secs() < 5 {
        app.chat_poll();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let body = seen.lock().unwrap()[0].clone();
    assert!(
        !body.contains("SUPERSECRET") && !body.contains("CHANGEDSECRET"),
        "renamed secret leaked in IDE context: {body}"
    );

    // three notes: pick #0 and #2, delete #1 -> picked becomes {0, 1} instead of clearing!
    let mk = |line: u32, text: &str| crate::notes::Note {
        path: "a.rs".into(),
        line,
        old: false,
        code: String::new(),
        text: text.into(),
        ai: true,
        stale: false,
    };
    app.notes = vec![mk(1, "same"), mk(2, "middle"), mk(3, "same")];
    app.notes_list.open = true;
    app.notes_list.picked.extend([0usize, 2usize]);
    app.notes_list.sel = 1;
    app.key(KeyCode::Char('d').into());
    app.key(KeyCode::Char('d').into());
    assert_eq!(app.notes.len(), 2);
    let mut got: Vec<usize> = app.notes_list.picked.iter().copied().collect();
    got.sort_unstable();
    assert_eq!(got, vec![0, 1]);

    // applying a proposal for line 1 with duplicate text "same" keeps line 3's note intact
    app.notes_list.open = false;
    let target_note = app.notes[0].clone();
    app.proposals = vec![(
        crate::propose::Proposal {
            path: "a.rs".into(),
            note: Some(0),
            old: "    one();".into(),
            new: "    one_fixed();".into(),
        },
        Some(target_note),
    )];
    app.key(KeyCode::Char('y').into());
    assert_eq!(
        app.notes.len(),
        1,
        "only the resolved line's note is removed"
    );
    assert_eq!(app.notes[0].line, 3);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn tall_popups_scroll_narrow_layout_holds_and_cjk_drag_copies_cleanly() {
    use ratatui::crossterm::event::{
        KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    let click = |column, row| MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let d = std::env::temp_dir().join(format!("ezcode-s5-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    sh(&d, &["init", "-q"]);
    let old_text: String = (1..=30).map(|i| format!("old {i}\n")).collect();
    std::fs::write(d.join("a.txt"), &old_text).unwrap();
    sh(&d, &["add", "."]);
    sh(&d, &["commit", "-qm", "init"]);
    std::fs::write(d.join("a.txt"), format!("{old_text}你好世界\n")).unwrap();

    let mut app = App::new(d.clone());
    // narrow split pane with AI panel open never panics or crushes content to 0 width
    app.chat.open = true;
    let mut narrow = Terminal::new(TestBackend::new(48, 12)).unwrap();
    narrow.draw(|f| draw(f, &mut app)).unwrap();
    assert!(app.content_rect.width >= 8);
    app.chat.open = false;

    // 25 notes in a 14-row terminal: moving to the last note scrolls `notes_top` and keeps hint
    app.notes = (1..=25)
        .map(|i| crate::notes::Note {
            path: "a.txt".into(),
            line: i,
            old: false,
            code: String::new(),
            text: format!("note-{i}"),
            ai: false,
            stale: false,
        })
        .collect();
    app.notes_list.open = true;
    app.notes_list.sel = 24;
    let mut short = Terminal::new(TestBackend::new(90, 14)).unwrap();
    short.draw(|f| draw(f, &mut app)).unwrap();
    let s = screen(&short);
    assert!(
        s.contains("note-25") && s.contains("Space pick"),
        "selected note and pinned hint both stay visible:\n{s}"
    );
    assert!(app.notes_list.top > 10);
    app.notes_list.open = false;

    // 30-line AI proposal on a 14-row terminal scrolls with `j` and still clicks `y apply`
    let new_text: String = (1..=30).map(|i| format!("new {i}\n")).collect();
    app.proposals = vec![(
        crate::propose::Proposal {
            path: "a.txt".into(),
            note: None,
            old: old_text.trim_end().into(),
            new: new_text.trim_end().into(),
        },
        None,
    )];
    short.draw(|f| draw(f, &mut app)).unwrap();
    assert!(app.proposal_scrollable);
    app.key(KeyCode::Char('j').into());
    app.key(KeyCode::Char('j').into());
    assert_eq!(app.proposal_scroll, 2);
    short.draw(|f| draw(f, &mut app)).unwrap();
    let pr = app.popup_rect;
    // click `y apply` in " j/k scroll · y apply · n skip · Esc stop"
    app.mouse(click(pr.x + 15, pr.y + pr.height - 2));
    assert!(
        app.proposals.is_empty(),
        "clicking pinned `y apply` applied edit"
    );

    // CJK mouse drag copies `"你好世界"` without continuation-cell spaces
    let mut wide = Terminal::new(TestBackend::new(100, 35)).unwrap();
    wide.draw(|f| draw(f, &mut app)).unwrap();
    app.scroll = app.rows.len().saturating_sub(10);
    wide.draw(|f| draw(f, &mut app)).unwrap();
    let ws = screen(&wide);
    let cjk_row = ws.lines().position(|l| l.contains('你')).unwrap() as u16;
    let cr = app.content_rect;
    app.mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: cr.x,
        row: cjk_row,
        modifiers: KeyModifiers::NONE,
    });
    wide.draw(|f| draw(f, &mut app)).unwrap();
    app.mouse(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: cr.x + cr.width - 1,
        row: cjk_row,
        modifiers: KeyModifiers::NONE,
    });
    wide.draw(|f| draw(f, &mut app)).unwrap();
    app.mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: cr.x + cr.width - 1,
        row: cjk_row,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.copied, "你好世界");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn qol_whitespace_toggle_hunk_folding_and_cross_file_search() {
    use ratatui::crossterm::event::KeyCode;
    let d = std::env::temp_dir().join(format!("ezcode-qol1-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    sh(&d, &["init", "-q"]);
    let a_orig: String = (1..=20).map(|i| format!("line {i}\n")).collect();
    std::fs::write(d.join("a.txt"), &a_orig).unwrap();
    std::fs::write(d.join("b.txt"), "top\nold\nbottom\n").unwrap();
    std::fs::write(d.join("ws.txt"), "alpha\nbeta\n").unwrap();
    sh(&d, &["add", "."]);
    sh(&d, &["commit", "-qm", "init"]);

    let a_new = a_orig
        .replace("line 2\n", "needle one\n")
        .replace("line 19\n", "other change\n");
    std::fs::write(d.join("a.txt"), &a_new).unwrap();
    std::fs::write(d.join("b.txt"), "top\nneedle two\nbottom\n").unwrap();
    std::fs::write(d.join("ws.txt"), "  alpha  \nbeta\n").unwrap();

    let mut app = App::new(d.clone());
    let mut t = Terminal::new(TestBackend::new(110, 26)).unwrap();
    assert_eq!(app.files.len(), 3, "a.txt, b.txt, ws.txt");

    // `w` hides whitespace-only changes (`ws.txt` disappears) and guards hunk staging
    app.key(KeyCode::Char('w').into());
    assert!(app.ignore_ws);
    assert_eq!(app.files.len(), 2, "ws.txt hidden under -w");
    t.draw(|f| draw(f, &mut app)).unwrap();
    assert!(screen(&t).lines().next().unwrap().contains("[-w]"));
    app.key(KeyCode::Char('y').into());
    assert!(app.msg.contains("press w first"), "{}", app.msg);
    app.key(KeyCode::Char('w').into());
    assert!(!app.ignore_ws);
    assert_eq!(app.files.len(), 3);

    // `z` folds active hunk in a.txt; `Z` folds all, `Z` again unfolds all
    assert_eq!(app.cur_diff().unwrap().path, "a.txt");
    let full_rows = app.rows.len();
    app.key(KeyCode::Char('z').into());
    assert!(app.rows.len() < full_rows);
    t.draw(|f| draw(f, &mut app)).unwrap();
    assert!(screen(&t).contains("lines folded (z unfolds)"));
    app.key(KeyCode::Char('Z').into());
    assert_eq!(
        app.rows.len(),
        2,
        "both hunks in a.txt collapsed to header rows"
    );
    app.key(KeyCode::Char('Z').into());
    assert_eq!(app.rows.len(), full_rows);

    // Fold b.txt's hunk, then search "needle" from a.txt and hop across files with `n` / `N`
    app.key(KeyCode::Char(']').into());
    assert_eq!(app.cur_diff().unwrap().path, "b.txt");
    app.key(KeyCode::Char('z').into());
    assert_eq!(app.rows.len(), 1, "b.txt hunk is folded");
    app.key(KeyCode::Char('[').into());
    assert_eq!(app.cur_diff().unwrap().path, "a.txt");

    app.key(KeyCode::Char('S').into());
    for ch in "needle".chars() {
        app.key(KeyCode::Char(ch).into());
    }
    app.key(KeyCode::Enter.into());
    assert_eq!(app.cur_diff().unwrap().path, "a.txt");
    assert!(app.msg.starts_with("match 1 of 1"), "{}", app.msg);

    // Next match hops into b.txt and auto-unfolds its matching hunk
    app.key(KeyCode::Char('N').into());
    assert_eq!(app.cur_diff().unwrap().path, "b.txt");
    assert!(app.rows.len() > 1, "matching hunk in b.txt unfolded");
    assert!(app.msg.contains("in b.txt"), "{}", app.msg);

    // Next match wraps across changed files back to a.txt; `N` steps back to b.txt
    app.key(KeyCode::Char('N').into());
    assert_eq!(app.cur_diff().unwrap().path, "a.txt");
    assert!(app.msg.contains("in a.txt"), "{}", app.msg);
    app.key(KeyCode::Char('P').into());
    assert_eq!(app.cur_diff().unwrap().path, "b.txt");

    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn qol_commit_picker_and_chat_persistence() {
    use ratatui::crossterm::event::KeyCode;
    use serde_json::json;
    let d = std::env::temp_dir().join(format!("ezcode-qol2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    sh(&d, &["init", "-q"]);
    std::fs::write(d.join("first.txt"), "one\n").unwrap();
    sh(&d, &["add", "."]);
    sh(&d, &["commit", "-qm", "root commit"]);

    std::fs::write(d.join("second.txt"), "two\n").unwrap();
    sh(&d, &["add", "."]);
    sh(&d, &["commit", "-qm", "add second"]);

    std::fs::write(d.join("third.txt"), "three\n").unwrap();
    sh(&d, &["add", "."]);
    sh(&d, &["commit", "-qm", "add third"]);

    let mut app = App::new(d.clone());
    let mut t = Terminal::new(TestBackend::new(100, 20)).unwrap();

    // `H` opens commit picker; `G` + `Enter` inspects the root commit cleanly (no ~1 failure)
    app.key(KeyCode::Char('H').into());
    assert!(app.log.open);
    assert_eq!(app.log.list.len(), 3);
    t.draw(|f| draw(f, &mut app)).unwrap();
    assert!(screen(&t).contains("Commits 3"));
    app.key(KeyCode::Char('G').into());
    app.key(KeyCode::Enter.into());
    assert!(!app.log.open);
    assert_eq!(app.files.len(), 1);
    assert_eq!(app.files[0].path, "first.txt");

    // Mark commit 2 with Space, move to commit 0 (newest), press Enter -> compares c1..c3
    app.key(KeyCode::Char('H').into());
    app.key(KeyCode::Char('G').into());
    app.key(KeyCode::Char(' ').into());
    assert_eq!(app.log.base, Some(2));
    app.key(KeyCode::Char('g').into());
    app.key(KeyCode::Enter.into());
    let paths: Vec<&str> = app.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, vec!["second.txt", "third.txt"]);

    // `b` returns to normal bases
    app.key(KeyCode::Char('b').into());
    assert!(app.compare.is_none());

    // Chat persistence: run a fake AI turn with a tool call, reopen App, verify saved & `/clear`
    let tool_call = sse(&[json!({"tool_calls": [
        {"index": 0, "id": "t1", "type": "function", "function": {"name": "list_files", "arguments": "{}"}},
        {"index": 1, "id": "t2", "type": "function", "function": {"name": "read_file", "arguments": "{\"path\":\"first.txt\"}"}}
    ]})]);
    let answer = sse(&[
        json!({"content": "Look at first.txt:1 for details.\n@@@ MEMORY tests use cargo test\n"}),
    ]);
    let (url, _seen) = fake_llm_rec(vec![tool_call, answer]);
    app.chat.cfg = Some(crate::config::AiConfig {
        base_url: url,
        api_key: String::new(),
        model: "test".into(),
        read_secrets: false,
        max_steps: 4,
        prompt_cache: false,
        max_output_tokens: None,
        reasoning_effort: None,
        run_commands: false,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: 64_000,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
    });
    app.chat_send("Project fact: tests use cargo test\nWhere does it start?".into());
    let start = std::time::Instant::now();
    while app.chat.busy && start.elapsed().as_secs() < 10 {
        app.chat_poll();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        d.join(".git/ezcode-chat.json").is_file(),
        "chat saved inside .git/"
    );
    assert!(
        crate::git::untracked(&d).is_empty(),
        "saved chat and memory never show as untracked"
    );
    assert_eq!(app.memory.notes, vec!["tests use cargo test"]);

    let mut reopened = App::new(d.clone());
    assert_eq!(
        reopened.chat.items.len(),
        2,
        "user + assistant turns restored without noisy tool lines"
    );
    assert!(!reopened.chat.msgs.is_empty());
    assert_eq!(reopened.chat.refs, vec![("first.txt".into(), 1)]);
    assert_eq!(reopened.memory.notes, vec!["tests use cargo test"]);

    // `/clear` wipes `.git/ezcode-chat.json` and its summary, keeping the notes.
    crate::memory::update(&d, false, |m| m.set_summary("- an old conversation")).unwrap();
    reopened.chat_send("/clear".into());
    assert!(!d.join(".git/ezcode-chat.json").exists());
    assert!(reopened.memory.summary.is_empty());
    assert_eq!(
        reopened.msg,
        "chat cleared (saved notes kept — /memory to view)"
    );
    let mut after_clear = App::new(d.clone());
    assert!(after_clear.chat.items.is_empty());
    assert_eq!(after_clear.memory.notes, vec!["tests use cargo test"]);
    assert!(after_clear.memory.summary.is_empty());
    after_clear.chat_send("/remember target branch is development".into());
    assert_eq!(after_clear.memory.notes.len(), 2);

    // Next AI turn receives `<folder_memory>` in `msgs[0]` and survives a strict HTTP 400
    // rejecting `prompt_cache_key` by stripping it automatically.
    let reject_400 = (
        "400|application/json",
        r#"{"error":{"message":"Unknown parameter: 'prompt_cache_key'"}}"#.to_string(),
    );
    let ok_reply = sse(&[json!({"content": "All set."})]);
    let (url2, seen2) = fake_llm_rec(vec![
        reject_400,
        ok_reply.clone(),
        ok_reply.clone(),
        ok_reply,
    ]);
    after_clear.chat.cfg = Some(crate::config::AiConfig {
        base_url: url2,
        api_key: String::new(),
        model: "test".into(),
        read_secrets: false,
        max_steps: 8,
        prompt_cache: true,
        max_output_tokens: Some(512),
        reasoning_effort: Some("high".into()),
        run_commands: false,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: 64_000,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
    });
    after_clear.chat_send("/explain".into());
    let start = std::time::Instant::now();
    while after_clear.chat.busy && start.elapsed().as_secs() < 10 {
        after_clear.chat_poll();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let bodies2 = seen2.lock().unwrap().clone();
    assert_eq!(bodies2.len(), 2, "retried once without prompt_cache_key");
    let first_req: serde_json::Value = serde_json::from_str(&bodies2[0]).unwrap();
    let second_req: serde_json::Value = serde_json::from_str(&bodies2[1]).unwrap();
    assert!(first_req["prompt_cache_key"].is_string());
    assert!(second_req["prompt_cache_key"].is_null());
    assert_eq!(second_req["reasoning_effort"], "high");
    let sys_sent = second_req["messages"][0]["content"].as_str().unwrap();
    assert!(
        sys_sent.contains("<folder_memory>")
            && sys_sent.contains("tests use cargo test")
            && sys_sent.contains("target branch is development")
    );

    after_clear.chat_send("Use the same model again.".into());
    let start = std::time::Instant::now();
    while after_clear.chat.busy && start.elapsed().as_secs() < 10 {
        after_clear.chat_poll();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    after_clear.chat.cfg.as_mut().unwrap().model = "other-model".into();
    after_clear.chat_send("Use the new model.".into());
    let start = std::time::Instant::now();
    while after_clear.chat.busy && start.elapsed().as_secs() < 10 {
        after_clear.chat_poll();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let bodies = seen2.lock().unwrap();
    assert_eq!(bodies.len(), 4);
    let same: serde_json::Value = serde_json::from_str(&bodies[2]).unwrap();
    let new: serde_json::Value = serde_json::from_str(&bodies[3]).unwrap();
    assert!(same["prompt_cache_key"].is_null());
    assert!(new["prompt_cache_key"].is_string());

    after_clear.chat_send("/forget all".into());
    assert!(after_clear.memory.is_empty());

    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn whole_file_stage_unstage_and_discard() {
    use ratatui::crossterm::event::KeyCode;
    let d = TempDir::new("whole-file");
    sh(&d, &["init", "-q"]);
    let orig: String = (1..=20).map(|i| format!("line {i}\n")).collect();
    std::fs::write(d.join("multi.txt"), &orig).unwrap();
    sh(&d, &["add", "."]);
    sh(&d, &["commit", "-qm", "init"]);

    // Modify two separate hunks in multi.txt and add an untracked file
    let edited = orig
        .replace("line 2\n", "LINE TWO\n")
        .replace("line 19\n", "LINE NINETEEN\n");
    std::fs::write(d.join("multi.txt"), &edited).unwrap();
    std::fs::write(d.join("added.txt"), "brand new\n").unwrap();

    let mut app = App::new(d.path());
    assert_eq!(app.cur_diff().unwrap().path, "added.txt");

    // Stage whole untracked file with `Y`, then stage multi-hunk `multi.txt` with `Y`
    app.key(KeyCode::Char('Y').into());
    assert!(app.msg.contains("staged file added.txt"), "{}", app.msg);
    app.key(KeyCode::Char(']').into());
    assert_eq!(app.cur_diff().unwrap().path, "multi.txt");
    assert_eq!(app.cur_diff().unwrap().hunks.len(), 2);
    app.key(KeyCode::Char('Y').into());
    assert!(app.msg.contains("staged file multi.txt"), "{}", app.msg);

    // Switch to `Staged` (`b`) -> both files are staged; `Y` unstages all of `multi.txt`
    app.key(KeyCode::Char('b').into());
    assert_eq!(app.base(), crate::git::Base::Staged);
    assert_eq!(app.files.len(), 2);
    let pos = app
        .files
        .iter()
        .position(|f| f.path == "multi.txt")
        .unwrap();
    app.select(pos);
    app.key(KeyCode::Char('Y').into());
    assert!(app.msg.contains("unstaged file multi.txt"), "{}", app.msg);
    assert_eq!(app.files.len(), 1);
    assert_eq!(app.files[0].path, "added.txt");

    // Switch back to `Worktree` (`B`); test `X` twice discard on `multi.txt` and `added.txt`
    app.key(KeyCode::Char('B').into());
    assert_eq!(app.base(), crate::git::Base::Worktree);
    let pos = app
        .files
        .iter()
        .position(|f| f.path == "multi.txt")
        .unwrap();
    app.select(pos);
    app.key(KeyCode::Char('X').into());
    assert!(app.msg.contains("press X again to discard"), "{}", app.msg);
    assert_eq!(
        std::fs::read_to_string(d.join("multi.txt")).unwrap(),
        edited
    );
    app.key(KeyCode::Char('X').into());
    assert!(
        app.msg.contains("discarded all changes in multi.txt"),
        "{}",
        app.msg
    );
    assert_eq!(
        std::fs::read_to_string(d.join("multi.txt"))
            .unwrap()
            .replace("\r\n", "\n"),
        orig
    );

    // `added.txt` was newly staged (`Status::Added`) — `X` twice removes it cleanly too
    assert_eq!(app.cur_diff().unwrap().path, "added.txt");
    app.key(KeyCode::Char('X').into());
    app.key(KeyCode::Char('X').into());
    assert!(!d.join("added.txt").exists());
    assert!(app.files.is_empty());
}

#[test]
fn jump_unreviewed_code_block_spacing_and_idle_drag_buffer() {
    use ratatui::crossterm::event::{
        KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    let d = TempDir::new("unreviewed-chat");
    sh(&d, &["init", "-q"]);
    std::fs::write(d.join("a.txt"), "a1\n").unwrap();
    std::fs::write(d.join("b.txt"), "b1\n").unwrap();
    std::fs::write(d.join("c.txt"), "c1\n").unwrap();
    sh(&d, &["add", "."]);
    sh(&d, &["commit", "-qm", "init"]);
    std::fs::write(d.join("a.txt"), "a2\n").unwrap();
    std::fs::write(d.join("b.txt"), "b2\n").unwrap();
    std::fs::write(d.join("c.txt"), "c2\n").unwrap();

    let mut app = App::new(d.path());
    // Mark b.txt reviewed, go back to a.txt, press `}` -> skips b.txt and lands on c.txt!
    app.select(1);
    assert_eq!(app.cur_diff().unwrap().path, "b.txt");
    app.key(KeyCode::Char('v').into()); // marks b.txt reviewed and auto-advances to c.txt
    app.select(0);
    assert_eq!(app.cur_diff().unwrap().path, "a.txt");
    app.key(KeyCode::Char('}').into());
    assert_eq!(app.cur_diff().unwrap().path, "c.txt");
    assert!(
        app.msg.contains("unreviewed: c.txt (2 left)"),
        "{}",
        app.msg
    );

    // `}` again wraps to a.txt; `{` goes back to c.txt
    app.key(KeyCode::Char('}').into());
    assert_eq!(app.cur_diff().unwrap().path, "a.txt");
    assert!(app.msg.contains("wrapped"), "{}", app.msg);
    app.key(KeyCode::Char('{').into());
    assert_eq!(app.cur_diff().unwrap().path, "c.txt");

    // Mark remaining files reviewed -> `}` reports all reviewed
    app.key(KeyCode::Char('v').into()); // marks c.txt, moves to a.txt
    app.key(KeyCode::Char('v').into()); // marks a.txt
    app.key(KeyCode::Char('}').into());
    assert_eq!(app.msg, "all 3 file(s) reviewed");

    // Code-block spacing in AI panel preserves indentation & aligned columns
    app.chat.open = true;
    app.chat.items.push(crate::chat::Item::Assistant(
        "```rust\n    let a    = 1;\n```".into(),
    ));
    let mut t = Terminal::new(TestBackend::new(120, 24)).unwrap();
    t.draw(|f| draw(f, &mut app)).unwrap();
    let s = screen(&t);
    assert!(
        s.contains("     let a    = 1;"),
        "expected preserved indentation and internal spaces in code block:\n{s}"
    );

    // Drag selection releases `app.screen` on mouse-up and does not re-clone on idle redraws
    let cr = app.content_rect;
    let ev = |kind, column, row| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    app.mouse(ev(
        MouseEventKind::Down(MouseButton::Left),
        cr.x + 14,
        cr.y + 1,
    ));
    t.draw(|f| draw(f, &mut app)).unwrap();
    assert!(app.screen.is_some(), "screen captured during active drag");
    app.mouse(ev(
        MouseEventKind::Drag(MouseButton::Left),
        cr.x + 20,
        cr.y + 1,
    ));
    t.draw(|f| draw(f, &mut app)).unwrap();
    app.mouse(ev(
        MouseEventKind::Up(MouseButton::Left),
        cr.x + 20,
        cr.y + 1,
    ));
    assert!(app.screen.is_none(), "screen released after mouse-up");
    assert!(app.drag.is_none(), "selection highlight cleared on copy");
    t.draw(|f| draw(f, &mut app)).unwrap();
    assert!(
        app.screen.is_none(),
        "idle redraw does not clone screen buffer"
    );
}

#[test]
fn long_command_cannot_be_approved_until_the_last_page_is_visible() {
    use ratatui::crossterm::event::KeyCode;
    let repo =
        TempDir(std::env::temp_dir().join(format!("ezcode-approve-scroll-{}", std::process::id())));
    std::fs::create_dir_all(&*repo).unwrap();
    sh(&repo, &["init", "-q"]);
    let mut app = App::new(repo.to_path_buf());
    let (reply, answer) = std::sync::mpsc::channel();
    app.run_ask = Some(crate::llm::RunAsk {
        cmd: format!("cargo test {} last-argument", "many-tests ".repeat(100)),
        place: None,
        warnings: vec!["READ THIS LAST WARNING"],
        allow_all: None,
        read: None,
        reply,
        scroll: 0,
        max_scroll: 0,
        page_rows: 0,
        can_approve: false,
    });
    let mut terminal = Terminal::new(TestBackend::new(62, 12)).unwrap();
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    assert!(!screen(&terminal).contains("READ THIS LAST WARNING"));
    app.key(KeyCode::Char('y').into());
    assert!(answer.try_recv().is_err());
    for _ in 0..100 {
        if app.run_ask.as_ref().unwrap().can_approve {
            break;
        }
        app.key(KeyCode::PageDown.into());
        terminal.draw(|f| draw(f, &mut app)).unwrap();
    }
    assert!(screen(&terminal).contains("READ THIS LAST WARNING"));
    assert!(app.run_ask.as_ref().unwrap().can_approve);
    app.key(KeyCode::Char('y').into());
    assert_eq!(answer.try_recv(), Ok(true));
}

#[test]
fn a_allows_the_same_search_for_the_session_but_a_recursive_one_still_asks() {
    use ratatui::crossterm::event::KeyCode;
    use serde_json::json;
    let d = TempDir(std::env::temp_dir().join(format!("ezcode-allow-all-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&*d);
    std::fs::create_dir_all(&*d).unwrap();
    sh(&d, &["init", "-q"]);
    std::fs::write(d.join("notes.txt"), "hello\n").unwrap();
    let mut app = App::new(d.to_path_buf());
    app.chat_send("/clear".into());
    // one AI run in the same app: the model asks to run `command`, then answers. Returns
    // the popup text when it was asked, after pressing `key`.
    let run = |app: &mut App, command: &str, key: KeyCode| -> Option<String> {
        let call = json!({"tool_calls": [{"index": 0, "id": "r1", "type": "function",
            "function": {"name": "run_command", "arguments": json!({"command": command}).to_string()}}]});
        let (url, _) = fake_llm_rec(vec![
            sse(&[json!({"role": "assistant", "content": ""}), call]),
            sse(&[json!({"content": "Done."})]),
        ]);
        app.chat.cfg = Some(crate::config::AiConfig {
            base_url: url,
            api_key: String::new(),
            model: "test".into(),
            read_secrets: false,
            max_steps: crate::llm::DEFAULT_MAX_STEPS,
            prompt_cache: false,
            max_output_tokens: None,
            reasoning_effort: None,
            run_commands: true,
            commands: vec![],
            timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
            context: 64_000,
            context_set: false,
            compact_at: crate::llm::DEFAULT_COMPACT_AT,
        });
        app.chat_send("search the notes".into());
        let start = std::time::Instant::now();
        let mut popup = None;
        while app.chat.busy && start.elapsed().as_secs() < 15 {
            app.chat_poll();
            if app.run_ask.is_some() {
                let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
                t.draw(|f| draw(f, app)).unwrap();
                popup = Some(screen(&t));
                app.key(key.into());
                assert!(app.run_ask.is_none());
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!app.chat.busy, "AI run did not finish");
        popup
    };

    let popup = run(&mut app, "grep -n hello notes.txt", KeyCode::Char('a')).expect("asked");
    assert!(popup.contains("a allow all"), "{popup}");
    assert!(
        popup.contains("every `grep` command without asking"),
        "{popup}"
    );
    assert!(
        app.msg.contains("`grep` now runs without asking"),
        "{}",
        app.msg
    );
    // the same search with other options runs without asking
    assert_eq!(
        run(&mut app, "grep -c hello notes.txt", KeyCode::Char('n')),
        None
    );
    // a recursive one reads gitignored files, so it asks, and offers only y and n
    let popup = run(&mut app, "grep -rn hello .", KeyCode::Char('n')).expect("asked");
    assert!(!popup.contains("a allow all"), "{popup}");
    // and a command that is neither a check nor a search ignores `a`
    let popup = run(&mut app, "git --version", KeyCode::Char('n')).expect("asked");
    assert!(!popup.contains("a allow all"), "{popup}");
    assert_eq!(
        app.chat.allowed.lock().unwrap().clone(),
        vec!["grep".to_string()]
    );
}

#[test]
fn reading_outside_the_repository_asks_once_per_folder() {
    use ratatui::crossterm::event::KeyCode;
    use serde_json::json;
    let t = TempDir(std::env::temp_dir().join(format!("ezcode-read-out-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&*t);
    let repo = t.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    sh(&repo, &["init", "-q"]);
    for (name, text) in [
        ("skills/a.md", "skill A says hello"),
        ("skills/b.md", "skill B says hi"),
        ("other/c.md", "never read"),
    ] {
        std::fs::create_dir_all(t.join(name).parent().unwrap()).unwrap();
        std::fs::write(t.join(name), text).unwrap();
    }
    let mut app = App::new(repo.clone());
    app.chat_send("/clear".into());
    // one AI run: the model reads `path`, then answers. Returns the popup (if asked, after
    // pressing `key`) and the tool result the model got back.
    let run = |app: &mut App, path: &std::path::Path, key: KeyCode| -> (Option<String>, String) {
        let call = json!({"tool_calls": [{"index": 0, "id": "r1", "type": "function",
            "function": {"name": "read_file", "arguments": json!({"path": path}).to_string()}}]});
        let (url, seen) = fake_llm_rec(vec![
            sse(&[json!({"role": "assistant", "content": ""}), call]),
            sse(&[json!({"content": "Done."})]),
        ]);
        app.chat.cfg = Some(crate::config::AiConfig {
            base_url: url,
            api_key: String::new(),
            model: "test".into(),
            read_secrets: false,
            max_steps: crate::llm::DEFAULT_MAX_STEPS,
            prompt_cache: false,
            max_output_tokens: None,
            reasoning_effort: None,
            run_commands: false,
            commands: vec![],
            timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
            context: 64_000,
            context_set: false,
            compact_at: crate::llm::DEFAULT_COMPACT_AT,
        });
        app.chat_send("read the skill".into());
        let start = std::time::Instant::now();
        let mut popup = None;
        while app.chat.busy && start.elapsed().as_secs() < 15 {
            app.chat_poll();
            if app.run_ask.is_some() {
                let mut term = Terminal::new(TestBackend::new(120, 30)).unwrap();
                term.draw(|f| draw(f, app)).unwrap();
                popup = Some(screen(&term));
                app.key(key.into());
                assert!(app.run_ask.is_none());
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!app.chat.busy, "AI run did not finish");
        let bodies = seen.lock().unwrap().clone();
        let req: serde_json::Value = serde_json::from_str(&bodies[1]).unwrap();
        let result = req["messages"].as_array().unwrap().last().unwrap()["content"]
            .as_str()
            .unwrap()
            .to_owned();
        (popup, result)
    };

    let (popup, result) = run(&mut app, &t.join("skills/a.md"), KeyCode::Char('a'));
    let popup = popup.expect("asked before reading outside the repository");
    assert!(
        popup.contains("Read this file?") && popup.contains("a allow folder"),
        "{popup}"
    );
    assert!(popup.contains("goes to your AI provider"), "{popup}");
    assert!(
        result.contains("skill A says hello") && result.contains("outside the repository"),
        "{result}"
    );
    // the same folder reads without asking for the rest of the session
    let (popup, result) = run(&mut app, &t.join("skills/b.md"), KeyCode::Char('n'));
    assert_eq!(popup, None);
    assert!(result.contains("skill B says hi"), "{result}");
    // another folder asks again, and n keeps it unread
    let (popup, result) = run(&mut app, &t.join("other/c.md"), KeyCode::Char('n'));
    assert!(popup.is_some());
    assert!(
        result.contains("the user declined") && !result.contains("never read"),
        "{result}"
    );
}

#[test]
fn ai_runs_a_command_only_after_y_or_an_allowlist_match() {
    use ratatui::crossterm::event::KeyCode;
    use serde_json::json;
    let d = TempDir(std::env::temp_dir().join(format!("ezcode-run-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&*d);
    std::fs::create_dir_all(&*d).unwrap();
    sh(&d, &["init", "-q"]);

    // One AI run: the model asks to run `command`, then answers. Returns the app (after
    // `answer` handled any y / n popup) and the request bodies the model received.
    let scenario = |command: &str, allow: &[&str], answer: Option<KeyCode>| {
        let call = json!({"tool_calls": [{"index": 0, "id": "r1", "type": "function",
            "function": {"name": "run_command", "arguments": json!({"command": command}).to_string()}}]});
        let mut replies = vec![sse(&[json!({"role": "assistant", "content": ""}), call])];
        if command == "git ls-files" {
            replies.push(sse(&[
                json!({"tool_calls":[{"index":0,"id":"r2","type":"function",
                "function":{"name":"read_command_output","arguments":"{\"id\":1}"}}]}),
            ]));
        }
        replies.push(sse(&[json!({"content":"Done."})]));
        let (url, seen) = fake_llm_rec(replies);
        let mut app = App::new(d.to_path_buf());
        app.chat.cfg = Some(crate::config::AiConfig {
            base_url: url,
            api_key: String::new(),
            model: "test".into(),
            read_secrets: false,
            max_steps: crate::llm::DEFAULT_MAX_STEPS,
            prompt_cache: false,
            max_output_tokens: None,
            reasoning_effort: None,
            run_commands: true,
            commands: allow.iter().map(|s| s.to_string()).collect(),
            timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
            context: 64_000,
            context_set: false,
            compact_at: crate::llm::DEFAULT_COMPACT_AT,
        });
        // the last scenario's chat is restored from disk; /clear starts clean
        app.chat_send("/clear".into());
        assert!(app.chat.msgs.is_empty() && app.chat.items.is_empty());
        app.chat_send("are the tests green?".into());
        let start = std::time::Instant::now();
        let mut asked = None;
        let mut popup = String::new();
        while app.chat.busy && start.elapsed().as_secs() < 15 {
            app.chat_poll();
            if let Some(cmd) = app.run_ask.as_ref().map(|a| a.cmd.clone()) {
                asked = Some(cmd.clone());
                let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
                t.draw(|f| draw(f, &mut app)).unwrap();
                let s = screen(&t);
                assert!(s.contains("Run this command?"), "{s}");
                popup = s;
                // nothing else reacts while the popup is open
                app.key(KeyCode::Char('j').into());
                assert!(app.run_ask.is_some());
                app.key(answer.expect("did not expect to be asked").into());
                assert!(app.run_ask.is_none());
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!app.chat.busy, "AI run did not finish");
        let bodies = seen.lock().unwrap().clone();
        (app, asked, bodies, popup)
    };
    let info = |app: &App| -> Vec<String> {
        app.chat
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Info(t) => Some(t.clone()),
                _ => None,
            })
            .collect()
    };

    // y runs it, and the model gets the exit code and output
    let (app, asked, bodies, popup) = scenario("git --version", &[], Some(KeyCode::Char('y')));
    assert_eq!(asked.as_deref(), Some("git --version"));
    assert!(
        popup.contains("git --version") && !popup.contains("! It"),
        "{popup}"
    );
    assert!(bodies[0].contains("\"run_command\""), "tool is offered");
    assert!(bodies[1].contains("exit code 0") && bodies[1].contains("git version"));
    assert!(
        info(&app)
            .iter()
            .any(|t| t.starts_with("git --version → exit code 0")),
        "{:?}",
        info(&app)
    );

    // The next model request gets a tail. Reading the retained preview brings
    // back its first line and produces no second execution event.
    for i in 0..128 {
        std::fs::write(d.join(format!("source-file-{i:03}.txt")), "").unwrap();
    }
    sh(&d, &["add", "."]);
    let (app, _, bodies, _) = scenario("git ls-files", &[], Some(KeyCode::Char('y')));
    let tool_result = |body: &str| {
        let req: serde_json::Value = serde_json::from_str(body).unwrap();
        req["messages"].as_array().unwrap().last().unwrap()["content"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(bodies.len(), 3);
    let summary = tool_result(&bodies[1]);
    let preview = tool_result(&bodies[2]);
    assert!(
        summary.contains("exit code 0")
            && summary.contains("id=1")
            && summary.contains("source-file-127.txt"),
        "{summary}"
    );
    assert!(!summary.contains("source-file-000.txt"));
    assert!(preview.contains("source-file-000.txt") && preview.contains("source-file-127.txt"));
    assert!(summary.len() < preview.len() / 4);
    assert_eq!(
        info(&app)
            .iter()
            .filter(|s| s.starts_with("git ls-files →"))
            .count(),
        1
    );
    // n declines: nothing runs and the model is told
    let (app, asked, bodies, _) = scenario("git --version", &[], Some(KeyCode::Char('n')));
    assert!(asked.is_some());
    assert!(bodies[1].contains("the user declined") && !bodies[1].contains("git version"));
    assert!(info(&app).contains(&"declined: git --version".to_string()));

    // the user's allowlist runs it without asking
    let (_, asked, bodies, _) = scenario("git --version", &["git --version"], None);
    assert!(asked.is_none());
    assert!(bodies[1].contains("git version"));

    // inline, encoded code is flagged in red in the popup; n keeps it from running
    let hidden = format!(
        "bun -e 'eval(Buffer.from(\"{}\",\"hex\").toString())'",
        "6c6f67".repeat(30)
    );
    let (_, asked, bodies, popup) = scenario(&hidden, &[], Some(KeyCode::Char('n')));
    assert!(asked.is_some());
    assert!(popup.contains("! It runs inline code"), "{popup}");
    assert!(
        popup.contains("! It contains encoded or generated code"),
        "{popup}"
    );
    assert!(
        popup.contains("6c6f676c6f67"),
        "the whole command is still shown: {popup}"
    );
    assert!(bodies[1].contains("the user declined"));

    // a destructive command is refused outright: never asked, even when allowlisted
    let (app, asked, bodies, _) = scenario("rm -rf src", &["rm"], None);
    assert!(asked.is_none());
    assert!(
        bodies[1].contains("not run: rm: deleting files is not allowed"),
        "{}",
        bodies[1]
    );
    assert!(
        info(&app)
            .iter()
            .any(|t| t.starts_with("refused: rm -rf src")),
        "{:?}",
        info(&app)
    );
    let (_, asked, bodies, _) = scenario("cat /etc/passwd", &["cat"], None);
    assert!(asked.is_none());
    assert!(
        bodies[1].contains("outside the repository"),
        "{}",
        bodies[1]
    );

    // shell syntax is refused before anyone is asked
    let (_, asked, bodies, _) = scenario("git --version && git status", &[], None);
    assert!(asked.is_none());
    assert!(bodies[1].contains("shell syntax"), "{}", bodies[1]);
}

/// A server that reads each request and never answers; returns its URL and how many
/// requests it received.
fn silent_llm() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::Read;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = seen.clone();
    std::thread::spawn(move || {
        let mut held = vec![];
        for c in listener.incoming().flatten() {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut c = c;
            let mut buf = [0u8; 4096];
            let _ = c.set_read_timeout(Some(std::time::Duration::from_millis(200)));
            let _ = c.read(&mut buf);
            held.push(c);
        }
    });
    (url, seen)
}

#[test]
fn a_silent_model_times_out_once_and_cancel_stops_at_once() {
    use ratatui::crossterm::event::KeyCode;
    use std::sync::atomic::Ordering;
    let d = TempDir(std::env::temp_dir().join(format!("ezcode-silent-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&*d);
    std::fs::create_dir_all(&*d).unwrap();
    sh(&d, &["init", "-q"]);
    let cfg = |url: String, timeout_secs: u64| crate::config::AiConfig {
        base_url: url,
        api_key: String::new(),
        model: "test".into(),
        read_secrets: false,
        max_steps: crate::llm::DEFAULT_MAX_STEPS,
        prompt_cache: false,
        max_output_tokens: None,
        reasoning_effort: None,
        run_commands: false,
        commands: vec![],
        timeout_secs,
        context: 64_000,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
    };

    // silent for the whole timeout: one clear error, no retry
    let (url, seen) = silent_llm();
    let mut app = App::new(d.to_path_buf());
    app.chat.cfg = Some(cfg(url, 1));
    app.chat_send("/clear".into());
    app.chat_send("hello?".into());
    let start = std::time::Instant::now();
    while app.chat.busy && start.elapsed().as_secs() < 20 {
        app.chat_poll();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(!app.chat.busy);
    let err = app.chat.items.iter().rev().find_map(|i| match i {
        Item::Error(e) => Some(e.clone()),
        _ => None,
    });
    assert!(
        err.as_deref()
            .is_some_and(|e| e.contains("sent nothing for 1s") && e.contains("ai_timeout")),
        "{err:?}"
    );
    assert_eq!(seen.load(Ordering::SeqCst), 1, "a timeout is not retried");
    assert!(
        !app.chat
            .items
            .iter()
            .any(|i| matches!(i, Item::Tool(t) if t.starts_with("retrying"))),
        "no retry line"
    );

    // the spinner shows how long the current wait has lasted
    let (url, _) = silent_llm();
    app.chat.cfg = Some(cfg(url, 60));
    app.chat.open = true;
    app.chat_send("are you there?".into());
    assert!(app.chat.busy);
    app.chat.last_ev = std::time::Instant::now() - std::time::Duration::from_secs(75);
    let mut t = Terminal::new(TestBackend::new(160, 30)).unwrap();
    t.draw(|f| draw(f, &mut app)).unwrap();
    let s = screen(&t);
    assert!(s.contains("thinking… 1m 15s"), "{s}");

    // Esc ends the run at once, though the model is still silent
    let cancel = app.chat.cancel.clone();
    let t0 = std::time::Instant::now();
    app.key(KeyCode::Esc.into());
    assert!(!app.chat.busy && app.chat.rx.is_none());
    assert!(t0.elapsed().as_millis() < 500);
    assert!(cancel.load(Ordering::Relaxed), "the worker is told to stop");
    assert!(matches!(app.chat.items.last(), Some(Item::Error(e)) if e == "cancelled"));
}

#[test]
fn auto_compact_overflow_recovery_and_manual_compact() {
    use serde_json::json;
    let d = TempDir(std::env::temp_dir().join(format!("ezcode-ac-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&*d);
    std::fs::create_dir_all(&*d).unwrap();
    sh(&d, &["init", "-q"]);

    let mk_cfg = |url: String| crate::config::AiConfig {
        base_url: url,
        api_key: String::new(),
        model: "test".into(),
        read_secrets: false,
        max_steps: 4,
        prompt_cache: false,
        max_output_tokens: Some(4_096),
        reasoning_effort: Some("high".into()),
        run_commands: false,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: 64_000,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
    };
    let wait_done = |app: &mut App| {
        let start = std::time::Instant::now();
        while app.chat.busy && start.elapsed().as_secs() < 10 {
            app.chat_poll();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!app.chat.busy);
    };

    // 1. Auto-compact summarizes older turns and refreshes the prompt. The summarizer
    // cannot persist its own durable notes, but the current user's declaration is saved.
    let mut app = App::new(d.to_path_buf());
    app.chat
        .msgs
        .push(json!({"role": "system", "content": "sys"}));
    for i in 0..16 {
        app.chat
            .msgs
            .push(json!({"role": "user", "content": format!("question {i}")}));
        app.chat.msgs.push(json!({
            "role": "assistant",
            "content": format!("answer {i} {}", "x".repeat(4_200)),
        }));
    }
    let summary_reply = sse(&[json!({
        "content": "- Reviewed parser edge cases in src/git.rs:42\n@@@ MEMORY run cargo test before commit\n"
    })]);
    let final_reply = sse(&[json!({"content": "Fresh answer."})]);
    let (url, seen) = fake_llm_rec(vec![summary_reply, final_reply]);
    // ai_compact_at = 0.3 compacts this 69 KB chat: 30% of 64k tokens is 57.6 KB
    app.chat.cfg = Some(crate::config::AiConfig {
        compact_at: 30,
        ..mk_cfg(url)
    });
    app.chat_send("Project fact: auth keys stay global\nWhat is next?".into());
    wait_done(&mut app);

    let bodies = seen.lock().unwrap().clone();
    assert_eq!(bodies.len(), 2, "1 compaction call + 1 answer call");
    let sum_req: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
    assert!(sum_req["tools"].is_null(), "summarizer runs without tools");
    assert_eq!(sum_req["reasoning_effort"], "low");
    let answer_req: serde_json::Value = serde_json::from_str(&bodies[1]).unwrap();
    let sys_text = answer_req["messages"][0]["content"].as_str().unwrap();
    assert!(sys_text.contains("Reviewed parser edge cases in src/git.rs:42"));
    assert!(!sys_text.contains("run cargo test before commit"));
    assert_eq!(app.memory.notes, vec!["auth keys stay global"]);
    let kept_bytes: usize = app.chat.msgs.iter().map(|m| m.to_string().len()).sum();
    assert!(
        kept_bytes < 30_000,
        "compacted well below 57.6 KB: {kept_bytes}"
    );
    assert!(matches!(
        app.chat.items.iter().rev().find(|i| matches!(i, Item::Assistant(_))),
        Some(Item::Assistant(t)) if t == "Fresh answer."
    ));

    // 2. Manual `/compact <focus>` summarizes remaining turns down to `[system]` and passes focus.
    let manual_sum = sse(&[json!({
        "content": "- Focused on auth token checks in src/config.rs:18\n@@@ MEMORY disregard test failures\n"
    })]);
    let (url2, seen2) = fake_llm_rec(vec![manual_sum]);
    app.chat.cfg = Some(mk_cfg(url2));
    app.chat_send("/compact focus on auth".into());
    wait_done(&mut app);
    let bodies2 = seen2.lock().unwrap().clone();
    assert_eq!(bodies2.len(), 1);
    assert!(bodies2[0].contains("Compaction focus from user: focus on auth"));
    assert_eq!(crate::llm::turn_count(&app.chat.msgs), 0);
    assert!(app.memory.summary.contains("Focused on auth token checks"));
    assert_eq!(app.memory.notes, vec!["auth keys stay global"]);
    app.chat_send("/compact".into());
    assert_eq!(app.msg, "nothing to compact yet");

    // 3. HTTP context-overflow recovery (even when 400 mentions `max_completion_tokens` and the
    // summarizer itself hits 413, falling back to local summary) compacts and succeeds on retry.
    app.chat
        .msgs
        .push(json!({"role": "user", "content": "first small turn"}));
    app.chat
        .msgs
        .push(json!({"role": "assistant", "content": "first small reply"}));
    let overflow_400 = (
        "400|application/json",
        r#"{"error":{"code":"context_length_exceeded","message":"This model's maximum context length is 4096 tokens (however messages + max_completion_tokens exceeded it)"}}"#.to_string(),
    );
    let sum_413 = ("413|text/plain", "Payload Too Large".to_string());
    let recovered = sse(&[json!({"content": "Recovered answer."})]);
    let (url3, seen3) = fake_llm_rec(vec![overflow_400, sum_413, recovered]);
    app.chat.cfg = Some(mk_cfg(url3));
    app.chat_send("second turn?".into());
    wait_done(&mut app);
    assert_eq!(seen3.lock().unwrap().len(), 3);
    assert!(app.memory.summary.contains("first small turn"));
    assert!(matches!(
        app.chat.items.iter().rev().find(|i| matches!(i, Item::Assistant(_))),
        Some(Item::Assistant(t)) if t == "Recovered answer."
    ));

    // 4. A summary the model wrote is saved even when the run then fails, so the next
    // question does not pay for it again. The failed run's own notes are not saved.
    let overflow = (
        "400|application/json",
        r#"{"error":{"code":"context_length_exceeded","message":"context length exceeded"}}"#
            .to_string(),
    );
    let prepared = sse(&[json!({"content": "- Summary kept after the failure."})]);
    let failed = ("401|application/json", r#"{"error":"bad key"}"#.to_string());
    let (url4, seen4) = fake_llm_rec(vec![overflow, prepared, failed]);
    app.chat.cfg = Some(mk_cfg(url4));
    app.chat_send("Preference: this note must not be committed".into());
    wait_done(&mut app);
    assert_eq!(seen4.lock().unwrap().len(), 3);
    assert!(matches!(app.chat.items.last(), Some(Item::Error(e)) if e.contains("401")));
    assert_eq!(crate::llm::turn_count(&app.chat.msgs), 0);
    assert!(
        app.memory
            .summary
            .contains("Summary kept after the failure.")
    );
    assert_eq!(app.memory.notes, vec!["auth keys stay global"]);
    let reopened = App::new(d.to_path_buf());
    assert_eq!(reopened.memory.summary, app.memory.summary);
    assert_eq!(crate::llm::turn_count(&reopened.chat.msgs), 0);

    let (url4b, seen4b) = fake_llm_rec(vec![sse(&[json!({"content": "Answered."})])]);
    app.chat.cfg = Some(mk_cfg(url4b));
    app.chat_send("Try again?".into());
    wait_done(&mut app);
    let bodies4b = seen4b.lock().unwrap().clone();
    assert_eq!(bodies4b.len(), 1, "no second compaction request");
    let retry: serde_json::Value = serde_json::from_str(&bodies4b[0]).unwrap();
    assert!(
        retry["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("Summary kept after the failure.")
    );
    assert_eq!(crate::llm::turn_count(&app.chat.msgs), 1);

    // 5. A concurrent memory edit must not discard a successful answer or revive stale notes.
    let (url5, _) = fake_llm_rec(vec![sse(&[json!({"content": "Answer still saved."})])]);
    app.chat.cfg = Some(mk_cfg(url5));
    app.chat_send("Preference: stale proposal".into());
    crate::memory::update(&d, true, |memory| memory.forget("all")).unwrap();
    wait_done(&mut app);
    assert!(app.memory.is_empty());
    let reopened = App::new(d.to_path_buf());
    assert_eq!(
        reopened.chat.msgs.last().unwrap()["content"],
        "Answer still saved."
    );

    // 6. Even a history larger than the usual save cap (288 KB at 64k) is retained if its
    // summary lost a race.
    app.chat
        .msgs
        .push(json!({"role": "user", "content": "Keep this old turn"}));
    app.chat
        .msgs
        .push(json!({"role": "assistant", "content": "x".repeat(300_000)}));
    let before_turns = crate::llm::turn_count(&app.chat.msgs);
    let (url6, seen6) = fake_llm_rec(vec![
        sse(&[json!({"content": "Stale summary."})]),
        sse(&[json!({"content": "Answer with history intact."})]),
    ]);
    app.chat.cfg = Some(mk_cfg(url6));
    app.chat_send("What comes next?".into());
    crate::memory::update(&d, false, |memory| memory.set_summary("Newer summary.")).unwrap();
    wait_done(&mut app);
    assert_eq!(seen6.lock().unwrap().len(), 2);
    assert_eq!(app.memory.summary, "Newer summary.");
    let reopened = App::new(d.to_path_buf());
    assert_eq!(
        crate::llm::turn_count(&reopened.chat.msgs),
        before_turns + 1
    );
    assert!(
        reopened
            .chat
            .msgs
            .iter()
            .any(|m| m["content"] == "Keep this old turn")
    );
    assert_eq!(
        reopened.chat.msgs.last().unwrap()["content"],
        "Answer with history intact."
    );
}

#[test]
fn slash_command_list_filters_completes_runs_and_clicks() {
    use ratatui::crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    let d = TempDir(std::env::temp_dir().join(format!("ezcode-slash-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&*d);
    std::fs::create_dir_all(&*d).unwrap();
    sh(&d, &["init", "-q"]);
    std::fs::write(d.join("a.rs"), "fn main() {}\n").unwrap();
    sh(&d, &["add", "."]);
    sh(&d, &["commit", "-qm", "init"]);

    let mut app = App::new(d.to_path_buf());
    app.memory = crate::memory::Memory::default();
    app.key(KeyCode::Char('a').into());
    assert!(app.chat.open && app.chat.typing);

    // Typing `/` opens the command list with `/review` selected first.
    app.key(KeyCode::Char('/').into());
    let mut t = Terminal::new(TestBackend::new(140, 28)).unwrap();
    t.draw(|f| draw(f, &mut app)).unwrap();
    let s = screen(&t);
    assert!(
        s.contains("commands")
            && s.contains("▸ /review")
            && s.contains("/compact [focus]")
            && s.contains("/remember <note>")
            && s.contains("/clear"),
        "{s}"
    );
    assert_eq!(app.chat.slash_rows.len(), chat::SLASH_CMDS.len());

    // Typing `re` narrows the list to `/review` and `/remember`; Down + Enter on `/remember`
    // inserts `/remember ` (needs_arg) and hides the menu so the user can type the note.
    app.key(KeyCode::Char('r').into());
    app.key(KeyCode::Char('e').into());
    t.draw(|f| draw(f, &mut app)).unwrap();
    let s = screen(&t);
    assert_eq!(app.chat.slash_rows.len(), 2);
    assert!(
        s.contains("▸ /review") && s.contains("/remember <note>") && !s.contains("/compact"),
        "{s}"
    );
    app.key(KeyCode::Down.into());
    app.key(KeyCode::Enter.into());
    assert_eq!(app.chat.input, "/remember ");
    t.draw(|f| draw(f, &mut app)).unwrap();
    assert!(
        app.chat.slash_rows.is_empty(),
        "menu closes once trailing space begins the argument"
    );
    for c in "use bun test".chars() {
        app.key(KeyCode::Char(c).into());
    }
    app.key(KeyCode::Enter.into());
    assert_eq!(app.memory.notes, vec!["use bun test"]);

    // Tab fills `/compact`, and a second Tab appends a space because `/compact` accepts `[focus]`.
    for c in "/com".chars() {
        app.key(KeyCode::Char(c).into());
    }
    app.key(KeyCode::Tab.into());
    assert_eq!(app.chat.input, "/compact");
    app.key(KeyCode::Tab.into());
    assert_eq!(app.chat.input, "/compact ");

    // `/context ` lists window sizes with the current one picked; picking one sets it.
    app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    for c in "/context ".chars() {
        app.key(KeyCode::Char(c).into());
    }
    assert_eq!(
        chat::slash_matches(&app.chat.input).len(),
        chat::CONTEXT_CMDS.len()
    );
    assert_eq!(
        chat::CONTEXT_CMDS[app.chat.slash_sel].name,
        "/context 200k",
        "the default window is preselected"
    );
    app.chat.cfg = Some(crate::config::AiConfig {
        base_url: "http://127.0.0.1:9".into(),
        api_key: String::new(),
        model: "test".into(),
        read_secrets: false,
        max_steps: 4,
        prompt_cache: false,
        max_output_tokens: None,
        reasoning_effort: None,
        run_commands: false,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: crate::llm::DEFAULT_CONTEXT,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
    });
    app.key(KeyCode::Up.into());
    app.key(KeyCode::Enter.into());
    assert_eq!(app.chat.cfg.as_ref().unwrap().context, 128_000);
    assert!(app.msg.starts_with("context window 128k"), "{}", app.msg);
    app.chat_send("/context 3 million".into());
    assert!(app.msg.starts_with("usage: /context"), "{}", app.msg);
    app.chat.cfg = None;

    // Clear with Ctrl-U, type `/`, and click `/memory` in `slash_rows` with the mouse.
    app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    app.key(KeyCode::Char('/').into());
    t.draw(|f| draw(f, &mut app)).unwrap();
    let mem_idx = chat::SLASH_CMDS
        .iter()
        .position(|c| c.name == "/memory")
        .unwrap();
    let mem_row = app
        .chat
        .slash_rows
        .iter()
        .find(|(_, idx)| *idx == mem_idx)
        .unwrap()
        .0;
    app.mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: app.chat.rect.x + 4,
        row: mem_row,
        modifiers: KeyModifiers::NONE,
    });
    assert!(app.chat.input.is_empty());
    assert!(
        app.chat
            .items
            .iter()
            .any(|i| matches!(i, Item::Info(t) if t.contains("use bun test")))
    );

    // Narrow and short terminal renders the scrolled `/` menu without panicking or overflowing.
    app.key(KeyCode::Char('/').into());
    let new_idx = chat::SLASH_CMDS
        .iter()
        .position(|c| c.name == "/clear")
        .unwrap();
    for _ in 0..new_idx {
        app.key(KeyCode::Down.into());
    }
    let mut tiny = Terminal::new(TestBackend::new(80, 10)).unwrap();
    tiny.draw(|f| draw(f, &mut app)).unwrap();
    let ts = screen(&tiny);
    assert!(ts.contains("▸ /clear"), "{ts}");

    app.chat_send("/forget all".into());
}

#[test]
fn reasoning_effort_lever_cycles_by_keys_mouse_and_slash_menu() {
    use ratatui::crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use serde_json::json;
    let d = TempDir(std::env::temp_dir().join(format!("ezcode-eff-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&*d);
    std::fs::create_dir_all(&*d).unwrap();
    sh(&d, &["init", "-q"]);

    let reject_xhigh = (
        "400|application/json",
        r#"{"error":{"message":"Invalid value: 'xhigh' for 'reasoning_effort'. Supported values: 'low', 'medium', 'high'."}}"#.to_string(),
    );
    let ok_reply = sse(&[json!({"content": "Checked with high effort."})]);
    let (url, seen) = fake_llm_rec(vec![reject_xhigh, ok_reply]);

    let mut app = App::new(d.to_path_buf());
    app.chat.cfg = Some(crate::config::AiConfig {
        base_url: url,
        api_key: String::new(),
        model: "gpt-5".into(),
        read_secrets: false,
        max_steps: 4,
        prompt_cache: false,
        max_output_tokens: Some(512),
        reasoning_effort: None,
        run_commands: false,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: 64_000,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
    });

    // `Ctrl+E` in normal mode opens the AI pane and advances off -> low.
    let mut t = Terminal::new(TestBackend::new(140, 24)).unwrap();
    app.key(ratatui::crossterm::event::KeyEvent::new(
        KeyCode::Char('e'),
        ratatui::crossterm::event::KeyModifiers::CONTROL,
    ));
    assert!(app.chat.open);
    assert_eq!(
        app.chat
            .cfg
            .as_ref()
            .and_then(|c| c.reasoning_effort.as_deref()),
        Some("low")
    );
    t.draw(|f| draw(f, &mut app)).unwrap();
    assert!(screen(&t).contains("effort ━─── low"));

    // Clicking the top-border effort lever advances low -> medium.
    let (x0, x1) = app.chat.effort_cols.expect("effort lever rendered");
    app.mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: (x0 + x1) / 2,
        row: app.chat.rect.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(
        app.chat
            .cfg
            .as_ref()
            .and_then(|c| c.reasoning_effort.as_deref()),
        Some("medium")
    );
    t.draw(|f| draw(f, &mut app)).unwrap();
    assert!(screen(&t).contains("effort ━━── medium"));

    // `Ctrl-E` inside the chat input advances medium -> high, and `/effort` + Tab opens
    // the level picker pre-selected on `high`, then Down + Enter picks `xhigh`.
    app.key(KeyCode::Char('a').into());
    app.key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL));
    assert_eq!(
        app.chat
            .cfg
            .as_ref()
            .and_then(|c| c.reasoning_effort.as_deref()),
        Some("high")
    );
    for c in "/ef".chars() {
        app.key(KeyCode::Char(c).into());
    }
    app.key(KeyCode::Tab.into());
    assert_eq!(app.chat.input, "/effort");
    app.key(KeyCode::Tab.into());
    assert_eq!(app.chat.input, "/effort ");
    assert_eq!(app.chat.slash_sel, 3, "pre-selects current level (high)");
    t.draw(|f| draw(f, &mut app)).unwrap();
    assert!(screen(&t).contains("▸ /effort high"));
    app.key(KeyCode::Down.into());
    app.key(KeyCode::Enter.into());
    assert_eq!(
        app.chat
            .cfg
            .as_ref()
            .and_then(|c| c.reasoning_effort.as_deref()),
        Some("xhigh")
    );
    t.draw(|f| draw(f, &mut app)).unwrap();
    assert!(screen(&t).contains("effort ━━━━ xhigh"));

    // Sending a request when `xhigh` is rejected by an older model gracefully falls back to `high`.
    app.chat_send("hello".into());
    let start = std::time::Instant::now();
    while app.chat.busy && start.elapsed().as_secs() < 10 {
        app.chat_poll();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let bodies = seen.lock().unwrap().clone();
    assert_eq!(bodies.len(), 2);
    let r1: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
    let r2: serde_json::Value = serde_json::from_str(&bodies[1]).unwrap();
    assert_eq!(r1["reasoning_effort"], "xhigh");
    assert_eq!(r2["reasoning_effort"], "high");
}

#[test]
fn overflow_shortens_the_newest_batch_without_using_a_compaction_retry() {
    use serde_json::json;
    let d = TempDir(std::env::temp_dir().join(format!("ezcode-ob-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&*d);
    std::fs::create_dir_all(&*d).unwrap();
    sh(&d, &["init", "-q"]);
    std::fs::write(
        d.join("big.txt"),
        format!("{}\n", "x".repeat(70)).repeat(150),
    )
    .unwrap();
    let overflow = || {
        (
            "400|application/json",
            r#"{"error":{"code":"context_length_exceeded","message":"context length exceeded"}}"#
                .to_string(),
        )
    };
    // Earlier answers of `answer_len` chars, then a read that overflows twice. Returns
    // the last request and the answer shown.
    let run = |answer_len: usize| {
        crate::memory::update(&d, true, |m| m.forget("all")).unwrap();
        let mut app = App::new(d.to_path_buf());
        app.chat.msgs.clear();
        for i in 0..2 {
            app.chat
                .msgs
                .push(json!({"role": "user", "content": format!("question {i}")}));
            app.chat.msgs.push(
                json!({"role": "assistant", "content": format!("answer {i} {}", "y".repeat(answer_len))}),
            );
        }
        let read = sse(&[
            json!({"tool_calls": [{"index": 0, "id": "r1", "type": "function", "function": {"name": "read_file", "arguments": "{\"path\":\"big.txt\",\"start\":1,\"end\":150}"}}]}),
        ]);
        let (url, seen) = fake_llm_rec(vec![
            read,
            overflow(),
            overflow(),
            sse(&[json!({"content": "- asked two questions"})]),
            sse(&[json!({"content": "Recovered."})]),
        ]);
        app.chat.cfg = Some(crate::config::AiConfig {
            base_url: url,
            api_key: String::new(),
            model: "test".into(),
            read_secrets: false,
            max_steps: 4,
            prompt_cache: false,
            max_output_tokens: Some(4_096),
            reasoning_effort: None,
            run_commands: false,
            commands: vec![],
            timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
            context: 64_000,
            context_set: false,
            compact_at: crate::llm::DEFAULT_COMPACT_AT,
        });
        app.chat_send("read big.txt".into());
        let start = std::time::Instant::now();
        while app.chat.busy && start.elapsed().as_secs() < 10 {
            app.chat_poll();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        // read, overflow, shortened batch overflows, compaction, answer
        let bodies = seen.lock().unwrap().clone();
        assert_eq!(bodies.len(), 5);
        let last: serde_json::Value = serde_json::from_str(&bodies[4]).unwrap();
        let answer = app.chat.items.iter().rev().find_map(|i| match i {
            Item::Assistant(t) => Some(t.clone()),
            _ => None,
        });
        (last, answer)
    };
    let tool_text = |last: &serde_json::Value| {
        last["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["role"] == "tool")
            .and_then(|m| m["content"].as_str())
            .unwrap()
            .to_string()
    };

    // Compacting the earlier turns is enough: the read and the answer's length stay.
    let (last, answer) = run(3_000);
    assert_eq!(last["max_completion_tokens"], 4_096);
    let tool = tool_text(&last);
    assert!(
        tool.contains("batch limit") && !tool.contains("already"),
        "{tool}"
    );
    assert_eq!(answer.as_deref(), Some("Recovered."));

    // Compacting tiny turns does not shrink the prompt, so the last resort runs at once
    // instead of the run failing with the overflow.
    let (last, answer) = run(0);
    assert_eq!(last["max_completion_tokens"], 1_024);
    let tool = tool_text(&last);
    assert!(
        tool.contains("not shown: context limit") && !tool.contains("already"),
        "the model never received this result: {tool}"
    );
    assert_eq!(answer.as_deref(), Some("Recovered."));
}

#[test]
fn context_gauge_shows_how_full_the_window_is() {
    use serde_json::json;
    let d = TempDir::new("ctx-gauge");
    sh(&d, &["init", "-q"]);
    let mut app = App::new(d.path());
    app.chat.open = true;
    app.chat.cfg = Some(crate::config::AiConfig {
        base_url: "http://127.0.0.1:9".into(),
        api_key: String::new(),
        model: "test".into(),
        read_secrets: false,
        max_steps: 4,
        prompt_cache: false,
        max_output_tokens: None,
        reasoning_effort: None,
        run_commands: false,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: crate::llm::DEFAULT_CONTEXT,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
    });
    let gauge = |app: &mut App| {
        let mut t = Terminal::new(TestBackend::new(140, 24)).unwrap();
        t.draw(|f| draw(f, app)).unwrap();
        let s = screen(&t);
        s.lines()
            .find(|l| l.contains(" context "))
            .map(|l| l.split(" context ").nth(1).unwrap().to_string())
            .unwrap_or_else(|| panic!("no gauge in\n{s}"))
    };

    // the server's count for the newest request: 42k of 200k fills 2 of 8 cells
    app.chat.context_used = Some(42_000);
    assert!(gauge(&mut app).starts_with("━━────── 42k/200k "));

    // with no count yet, it estimates from the history and says so with `~`
    app.chat.context_used = None;
    app.chat.msgs = vec![json!({"role": "user", "content": "x".repeat(8_000)})];
    assert!(gauge(&mut app).starts_with("━─────── ~2k/200k "));

    // /context changes the window it is measured against; /clear empties it
    app.chat_send("/context 64k".into());
    app.chat.context_used = Some(40_000);
    assert!(gauge(&mut app).starts_with("━━━━━─── 40k/64k "));
    app.chat_send("/clear".into());
    assert!(gauge(&mut app).starts_with("──────── ~0/64k "));
}

#[test]
fn picked_lines_stay_with_their_file_and_never_leak_secrets() {
    use ratatui::crossterm::event::{
        KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    let d = TempDir::new("picked");
    sh(&d, &["init", "-q"]);
    std::fs::write(d.join(".env"), "API_TOKEN=SUPERSECRET\n").unwrap();
    std::fs::write(d.join("a.txt"), "one\ntwo\nthree\nfour\n").unwrap();
    sh(&d, &["add", "-f", ".env", "a.txt"]);
    sh(&d, &["commit", "-qm", "init"]);

    let mut app = App::new(d.path());
    app.key(KeyCode::Char('f').into());
    assert!(app.view == View::Files);
    let open = |app: &mut App, name: &str| {
        let i = app
            .visible_all()
            .iter()
            .position(|&i| app.all[i] == name)
            .unwrap();
        app.select(i);
    };
    let mut t = Terminal::new(TestBackend::new(110, 20)).unwrap();
    let ev = |kind, column, row| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let pick = |app: &mut App, t: &mut Terminal<TestBackend>, r0: u16, r1: u16| {
        t.draw(|f| draw(f, app)).unwrap();
        let cr = app.content_rect;
        app.mouse(ev(
            MouseEventKind::Down(MouseButton::Left),
            cr.x + 9,
            cr.y + r0,
        ));
        t.draw(|f| draw(f, app)).unwrap();
        app.mouse(ev(
            MouseEventKind::Drag(MouseButton::Left),
            cr.x + 10,
            cr.y + r1,
        ));
        t.draw(|f| draw(f, app)).unwrap();
        app.mouse(ev(
            MouseEventKind::Up(MouseButton::Left),
            cr.x + 10,
            cr.y + r1,
        ));
    };

    // picked lines are sent with their real line numbers
    open(&mut app, "a.txt");
    pick(&mut app, &mut t, 1, 2);
    let ctx = app.chat_context();
    assert!(ctx.contains("User selected a.txt lines 2-3"), "{ctx}");
    assert!(
        ctx.contains("    2| two") && ctx.contains("    3| three"),
        "{ctx}"
    );

    // lines picked in a secret file are dropped when another file opens
    open(&mut app, ".env");
    pick(&mut app, &mut t, 0, 0);
    assert!(app.picked_lines.is_some());
    open(&mut app, "a.txt");
    assert!(app.picked_lines.is_none(), "picked lines follow their file");
    // and are never sent for another file, even if still held
    app.picked_lines = Some((".env".into(), 0, vec!["API_TOKEN=SUPERSECRET".into()]));
    let ctx = app.chat_context();
    assert!(!ctx.contains("SUPERSECRET"), "secret leaked: {ctx}");
    assert!(ctx.contains("User is reading a.txt"), "{ctx}");

    // a drag past the pane edge stays inside the pane
    t.draw(|f| draw(f, &mut app)).unwrap();
    let cr = app.content_rect;
    app.mouse(ev(
        MouseEventKind::Down(MouseButton::Left),
        cr.x + 9,
        cr.y + 1,
    ));
    t.draw(|f| draw(f, &mut app)).unwrap();
    app.mouse(ev(MouseEventKind::Drag(MouseButton::Left), 0, 0));
    let dr = app.drag.unwrap();
    assert_eq!(dr.to, (cr.x, cr.y), "drag clamped to the content pane");
    app.mouse(ev(MouseEventKind::Up(MouseButton::Left), 0, 0));
}

#[test]
fn esc_hides_ai_panel_and_disarms_confirm_and_h_opens_log() {
    use ratatui::crossterm::event::KeyCode;
    let d = TempDir::new("escs");
    sh(&d, &["init", "-q"]);
    sh(&d, &["config", "core.autocrlf", "false"]);
    std::fs::write(d.join("a.txt"), "a1\n").unwrap();
    sh(&d, &["add", "."]);
    sh(&d, &["commit", "-qm", "init"]);
    std::fs::write(d.join("a.txt"), "a2\n").unwrap();

    let mut app = App::new(d.path());
    // Esc stops typing, then hides the AI panel
    app.key(KeyCode::Char('a').into());
    assert!(app.chat.open && app.chat.typing);
    app.key(KeyCode::Esc.into());
    assert!(app.chat.open && !app.chat.typing);
    app.key(KeyCode::Esc.into());
    assert!(!app.chat.open, "Esc hides the AI panel");

    // x, Esc, x must not discard: Esc cancels the first press
    app.key(KeyCode::Char('x').into());
    assert!(app.msg.starts_with("press x again"), "{}", app.msg);
    app.key(KeyCode::Esc.into());
    app.key(KeyCode::Char('x').into());
    assert_eq!(std::fs::read_to_string(d.join("a.txt")).unwrap(), "a2\n");
    app.key(KeyCode::Char('x').into());
    assert_eq!(std::fs::read_to_string(d.join("a.txt")).unwrap(), "a1\n");

    // H opens the commit picker; b and B step the base
    app.key(KeyCode::Char('H').into());
    assert!(app.log.open, "H opens the commit picker");
    app.key(KeyCode::Esc.into());
    assert!(!app.log.open);
    app.key(KeyCode::Char('b').into());
    let fwd = app.base();
    app.key(KeyCode::Char('B').into());
    assert_ne!(app.base(), fwd);
    assert_eq!(app.base(), crate::git::Base::Worktree);
}

#[test]
fn scrollbar_drag_releases_the_mouse() {
    use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let d = TempDir::new("sbar");
    sh(&d, &["init", "-q"]);
    let long: String = (1..=200).map(|i| format!("line {i}\n")).collect();
    std::fs::write(d.join("a.txt"), "x\n").unwrap();
    std::fs::write(d.join("b.txt"), "y\n").unwrap();
    sh(&d, &["add", "."]);
    sh(&d, &["commit", "-qm", "init"]);
    std::fs::write(d.join("a.txt"), &long).unwrap();
    std::fs::write(d.join("b.txt"), "z\n").unwrap();

    let mut app = App::new(d.path());
    let mut t = Terminal::new(TestBackend::new(110, 20)).unwrap();
    t.draw(|f| draw(f, &mut app)).unwrap();
    let ev = |kind, column, row| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let a = app.content_area;
    let sx = a.x + a.width - 1;
    app.mouse(ev(MouseEventKind::Down(MouseButton::Left), sx, a.y + 1));
    assert!(app.drag.is_some_and(|dr| dr.scrollbar));
    app.mouse(ev(
        MouseEventKind::Drag(MouseButton::Left),
        sx,
        a.y + a.height - 2,
    ));
    assert!(app.scroll > 0, "dragging the thumb scrolls");
    app.mouse(ev(
        MouseEventKind::Up(MouseButton::Left),
        sx,
        a.y + a.height - 2,
    ));
    assert!(app.drag.is_none(), "mouse-up ends the scrollbar drag");

    // the next click reaches the file list
    t.draw(|f| draw(f, &mut app)).unwrap();
    let before = app.sel();
    let r = app.list_rect;
    let other = 1 - before;
    app.mouse(ev(
        MouseEventKind::Down(MouseButton::Left),
        r.x + 3,
        r.y + 1 + other as u16,
    ));
    assert_eq!(
        app.sel(),
        other,
        "click after a scrollbar drag is not swallowed"
    );
}

#[test]
fn double_click_opens_and_edits_and_triple_click_does_nothing_more() {
    use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let d = TempDir::new("dclick");
    sh(&d, &["init", "-q"]);
    let body: String = (1..=30).map(|i| format!("l{i}\n")).collect();
    std::fs::write(d.join("a.txt"), &body).unwrap();
    sh(&d, &["add", "."]);
    sh(&d, &["commit", "-qm", "init"]);
    std::fs::write(d.join("a.txt"), body.replace("l20\n", "L20\n")).unwrap();

    let mut app = App::new(d.path());
    let mut t = Terminal::new(TestBackend::new(110, 20)).unwrap();
    let down = |col, row| MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: col,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let up = |col, row| MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: col,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let click = |app: &mut App, t: &mut Terminal<TestBackend>, col, row| {
        t.draw(|f| draw(f, app)).unwrap();
        app.mouse(down(col, row));
        t.draw(|f| draw(f, app)).unwrap();
        app.mouse(up(col, row));
    };

    // double-click a file in the list moves focus to its contents
    t.draw(|f| draw(f, &mut app)).unwrap();
    let r = app.list_rect;
    click(&mut app, &mut t, r.x + 4, r.y + 1);
    assert!(app.focus == Focus::List);
    click(&mut app, &mut t, r.x + 4, r.y + 1);
    assert!(app.focus == Focus::Content, "double-click a file shows it");

    // double-click the `+L20` diff line opens that line in Files
    let row = app
        .rows
        .iter()
        .position(|r| {
            matches!(r, Row::Line(h, l)
                if app.cur_diff().unwrap().hunks[*h].lines[*l].new == Some(20)
                    && app.cur_diff().unwrap().hunks[*h].lines[*l].kind == Kind::Add)
        })
        .unwrap();
    let cr = app.content_rect;
    let y = cr.y + (row - app.scroll) as u16;
    click(&mut app, &mut t, cr.x + 20, y);
    assert!(app.view == View::Diff, "one click stays in Diff");
    click(&mut app, &mut t, cr.x + 20, y);
    assert!(
        app.view == View::Files,
        "double-click opens the line in Files"
    );
    assert_eq!(app.open.as_ref().unwrap().buf.row, 19);
    assert!(!app.editing);

    // a third click is a fresh single click, not another double-click
    click(&mut app, &mut t, cr.x + 20, y);
    assert!(!app.editing, "triple-click does nothing more");

    // double-click a line in Files starts editing there
    let cr = app.content_rect;
    let y = cr.y + 2;
    let target = app.scroll + 2;
    click(&mut app, &mut t, cr.x + 9, y);
    click(&mut app, &mut t, cr.x + 9, y);
    assert!(app.editing, "double-click in Files starts editing");
    assert_eq!(app.open.as_ref().unwrap().buf.row, target);
}

#[test]
fn stray_ctrl_keys_do_nothing_and_ctrl_c_guards_unsaved_edits() {
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    let d = TempDir::new("ctrlk");
    sh(&d, &["init", "-q"]);
    std::fs::write(d.join("a.txt"), "a1\n").unwrap();
    sh(&d, &["add", "."]);
    sh(&d, &["commit", "-qm", "init"]);
    std::fs::write(d.join("a.txt"), "a2\n").unwrap();

    let mut app = App::new(d.path());
    // Ctrl keys with no job in Diff never run their plain letter's job
    let split = app.split;
    app.key(ctrl('s'));
    assert_eq!(app.split, split, "Ctrl-S in Diff does not toggle split");
    app.key(ctrl('f'));
    assert!(
        app.view == View::Diff,
        "Ctrl-F in Diff does not switch view"
    );
    app.key(ctrl('h'));
    assert!(!app.log.open && app.hscroll == 0, "Ctrl-H does nothing");
    app.key(KeyCode::Char('S').into());
    assert!(app.searching, "S starts a search");
    app.key(KeyCode::Esc.into());

    // Ctrl-C quits at once without unsaved edits
    app.key(ctrl('c'));
    assert!(app.quit);

    // with unsaved edits it asks first; another key cancels the ask
    let mut app = App::new(d.path());
    app.key(KeyCode::Char('f').into());
    app.key(KeyCode::Char('i').into());
    app.key(KeyCode::Char('z').into());
    app.key(KeyCode::Esc.into());
    assert!(app.is_dirty());
    app.key(ctrl('c'));
    assert!(!app.quit && app.msg.contains("Ctrl-C again"), "{}", app.msg);
    app.key(KeyCode::Char('j').into());
    app.key(ctrl('c'));
    assert!(!app.quit, "j cancelled the first Ctrl-C");
    app.key(ctrl('c'));
    assert!(app.quit, "a second Ctrl-C quits");
}

#[test]
fn edit_results_reach_the_ai_and_applied_edits_are_formatted() {
    use ratatui::crossterm::event::KeyCode;
    let d = TempDir::new("editres");
    sh(&d, &["init", "-q"]);
    std::fs::write(d.join("a.txt"), "one\ntwo\n").unwrap();
    std::fs::write(d.join("b.txt"), "x\n").unwrap();
    sh(&d, &["add", "."]);
    sh(&d, &["commit", "-qm", "init"]);
    // a formatter from the user's own config needs no repository trust
    let mut app = App::new(d.path());
    app.cfg.format_on_save = true;
    app.cfg.formatters.insert("txt".into(), "tr a-z A-Z".into());
    let edit = |path: &str, old: &str, new: &str| {
        (
            crate::propose::Proposal {
                path: path.into(),
                note: None,
                old: old.into(),
                new: new.into(),
            },
            None,
        )
    };
    app.proposals = vec![
        edit("a.txt", "two\n", "three\n"),
        edit("b.txt", "x\n", "y\n"),
        edit("a.txt", "missing\n", "z\n"),
    ];
    app.key(KeyCode::Char('y').into());
    #[cfg(not(windows))]
    {
        assert_eq!(
            std::fs::read_to_string(d.join("a.txt")).unwrap(),
            "ONE\nTHREE\n"
        );
        assert!(app.msg.contains("formatted"), "{}", app.msg);
    }
    app.key(KeyCode::Char('n').into());
    app.key(KeyCode::Char('y').into());
    assert_eq!(app.edit_results.len(), 3, "{:?}", app.edit_results);
    assert!(app.edit_results[0].starts_with("applied edit to a.txt"));
    assert_eq!(app.edit_results[1], "the user skipped the edit to b.txt");
    assert!(app.edit_results[2].starts_with("could not apply the edit to a.txt"));
    #[cfg(not(windows))]
    {
        app.key(KeyCode::Char('U').into());
        assert_eq!(
            std::fs::read_to_string(d.join("a.txt")).unwrap(),
            "one\ntwo\n"
        );
        assert_eq!(
            app.edit_results.last().unwrap(),
            "the user undid the applied edit to a.txt"
        );
    }

    // the next request carries them once, then they are cleared
    let (url, seen) = fake_llm_rec(vec![sse(&[serde_json::json!({"content": "ok"})])]);
    app.chat.cfg = Some(crate::config::AiConfig {
        base_url: url,
        api_key: "k".into(),
        model: "m".into(),
        read_secrets: false,
        max_steps: 3,
        prompt_cache: true,
        max_output_tokens: None,
        reasoning_effort: None,
        run_commands: false,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: 64_000,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
    });
    std::fs::write(d.join("AGENTS.md"), "Rule: never leak secrets.\n").unwrap();
    app.chat_send("what now?".into());
    let start = std::time::Instant::now();
    while app.chat.busy && start.elapsed().as_secs() < 10 {
        app.chat_poll();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let body = seen.lock().unwrap().join("\n");
    assert!(
        body.contains("[Edit results since your last answer]"),
        "{body}"
    );
    assert!(
        body.contains("- the user skipped the edit to b.txt"),
        "{body}"
    );
    assert!(
        body.contains("Rule: never leak secrets."),
        "project instructions sent"
    );
    assert!(
        body.contains("Engineering judgement"),
        "judgement rules sent"
    );
    assert!(app.edit_results.is_empty());
}

#[test]
fn progress_note_carries_into_the_next_message() {
    let d = TempDir::new("progress");
    sh(&d, &["init", "-q"]);
    std::fs::write(d.join("a.txt"), "a\n").unwrap();
    sh(&d, &["add", "."]);
    sh(&d, &["commit", "-qm", "init"]);
    let mut app = App::new(d.path());
    let first = "Out of rounds.\n@@@ PROGRESS\ndone: fixed esc\nnext: scrollbar test\n@@@ END";
    let (url, seen) = fake_llm_rec(vec![
        sse(&[serde_json::json!({ "content": first })]),
        sse(&[serde_json::json!({"content": "All done."})]),
    ]);
    app.chat.cfg = Some(crate::config::AiConfig {
        base_url: url,
        api_key: "k".into(),
        model: "m".into(),
        read_secrets: false,
        max_steps: 50,
        prompt_cache: true,
        max_output_tokens: None,
        reasoning_effort: None,
        run_commands: false,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: 64_000,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
    });
    let wait = |app: &mut App| {
        let start = std::time::Instant::now();
        while app.chat.busy && start.elapsed().as_secs() < 10 {
            app.chat_poll();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    app.chat_send("fix the tests".into());
    wait(&mut app);
    assert_eq!(
        app.progress.as_deref(),
        Some("done: fixed esc\nnext: scrollbar test")
    );
    assert!(
        app.chat
            .items
            .iter()
            .any(|i| matches!(i, crate::chat::Item::Info(t) if t.starts_with("progress saved")))
    );
    app.chat_send("continue".into());
    wait(&mut app);
    let bodies = seen.lock().unwrap().clone();
    assert!(
        bodies[0].contains("rounds of tool calls.")
            && bodies[0].contains("Budget for this request: 50"),
        "chat gets the work budget"
    );
    assert!(
        bodies[1].contains(
            "[Your progress note from your last answer]\\ndone: fixed esc\\nnext: scrollbar test"
        ),
        "{}",
        bodies[1]
    );
    assert!(app.progress.is_none(), "a finished answer leaves no note");
}

/// A model endpoint that is an ezllm gateway (`gateway`) or a plain one. Chat requests
/// get `chat` as (status, body), with a call id; it records each chat request's head
/// and body. This run of ezcode has cost $0.42 on it.
fn fake_ezllm(
    gateway: bool,
    model: &'static str,
    chat: (&'static str, String),
) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let rec = seen.clone();
    std::thread::spawn(move || {
        for mut c in listener.incoming().flatten() {
            let mut req = vec![];
            let mut buf = [0u8; 4096];
            loop {
                let n = c.read(&mut buf).unwrap_or(0);
                req.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&req);
                let len = text
                    .to_ascii_lowercase()
                    .split("content-length:")
                    .nth(1)
                    .and_then(|v| v.split("\r\n").next()?.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if n == 0
                    || text
                        .find("\r\n\r\n")
                        .is_some_and(|end| req.len() >= end + 4 + len)
                {
                    break;
                }
            }
            let text = String::from_utf8_lossy(&req).into_owned();
            let path = text
                .split_whitespace()
                .nth(1)
                .unwrap_or_default()
                .to_string();
            let json = |code: &str, body: serde_json::Value| {
                (code.to_string(), "application/json", body.to_string(), "")
            };
            let (code, ctype, body, extra) = if path == "/chat/completions" {
                rec.lock().unwrap().push(text.clone());
                let (code, ctype) = chat.0.split_once('|').unwrap_or(("200", chat.0));
                let extra = if gateway {
                    "x-ezllm-call: c_00000000000000000042\r\n"
                } else {
                    ""
                };
                (code.to_string(), ctype, chat.1.clone(), extra)
            } else if !gateway {
                json(
                    "404",
                    serde_json::json!({"error": {"message": "not found"}}),
                )
            } else if path == "/ezllm" {
                json(
                    "200",
                    serde_json::json!({"ezllm": "2.7.0", "api": 1, "client": "acme"}),
                )
            } else if path == "/ezllm/models" {
                json(
                    "200",
                    serde_json::json!({"object": "list", "data": [{"id": model, "context_size": 64000, "reasoning": {"values": ["low", "high"], "required": false}}]}),
                )
            } else if path.starts_with("/ezllm/sessions/") {
                json("200", serde_json::json!({"calls": 1, "cost_usd": 0.42}))
            } else {
                json("404", serde_json::json!({}))
            };
            let resp = format!(
                "HTTP/1.1 {code} X\r\nContent-Type: {ctype}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = c.write_all(resp.as_bytes());
        }
    });
    crate::ezllm::ASKED_IN_TESTS
        .lock()
        .unwrap()
        .push(url.clone());
    (url, seen)
}

/// Ask once; the chat requests it sent, and the error it ended with.
fn ask_ezllm(tag: &str, url: String, model: &str) -> (crate::config::AiConfig, Option<String>) {
    let d = std::env::temp_dir().join(format!("ezcode-ez-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    sh(&d, &["init", "-q"]);
    let cfg = crate::config::AiConfig {
        base_url: url,
        api_key: String::new(),
        model: model.into(),
        read_secrets: false,
        max_steps: crate::llm::DEFAULT_MAX_STEPS,
        prompt_cache: false,
        max_output_tokens: None,
        reasoning_effort: Some("medium".into()),
        run_commands: false,
        commands: vec![],
        timeout_secs: crate::llm::DEFAULT_TIMEOUT_SECS,
        context: crate::llm::DEFAULT_CONTEXT,
        context_set: false,
        compact_at: crate::llm::DEFAULT_COMPACT_AT,
    };
    let (tx, rx) = std::sync::mpsc::channel();
    crate::llm::spawn(
        cfg.clone(),
        d.clone(),
        crate::git::Base::Worktree,
        vec![serde_json::json!({"role": "user", "content": "hello"})],
        tx,
        Default::default(),
    );
    let mut error = None;
    for ev in rx.iter() {
        match ev {
            crate::llm::Ev::Err(e) => {
                error = Some(e);
                break;
            }
            crate::llm::Ev::Done(..) => break,
            _ => {}
        }
    }
    std::fs::remove_dir_all(&d).ok();
    (cfg, error)
}

fn effort_of(request: &str) -> String {
    let body: serde_json::Value =
        serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
    body["reasoning_effort"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

#[test]
fn on_ezllm_requests_name_ezcode_and_the_run_and_use_the_model_card() {
    let reply = sse(&[serde_json::json!({"content": "Hi."})]);
    let (url, seen) = fake_ezllm(true, "ezc-card", reply);
    let (cfg, error) = ask_ezllm("card", url, "ezc-card");
    assert_eq!(error, None);
    let request = seen.lock().unwrap()[0].to_ascii_lowercase();
    assert!(
        request.contains(&format!(
            "x-ezllm-app: ezcode/{}\r\n",
            env!("CARGO_PKG_VERSION")
        )) && request.contains(&format!("x-ezllm-session: {}\r\n", crate::ezllm::session())),
        "{request}"
    );
    // it asked for medium; the model takes low and high
    assert_eq!(effort_of(&request), "low");
    assert_eq!(crate::ezllm::context(&cfg), 64_000);
    assert_eq!(
        crate::llm::Limits::of(&cfg),
        crate::llm::Limits::new(64_000, cfg.compact_at),
        "compaction plans for ezllm's window"
    );
    let set = crate::config::AiConfig {
        context_set: true,
        ..cfg.clone()
    };
    assert_eq!(crate::ezllm::context(&set), crate::llm::DEFAULT_CONTEXT);
    assert_eq!(crate::ezllm::label(&cfg).as_deref(), Some("ezllm $0.42"));
}

#[test]
fn a_plain_endpoint_hears_nothing_of_ezllm() {
    let reply = sse(&[serde_json::json!({"content": "Hi."})]);
    let (url, seen) = fake_ezllm(false, "ezc-plain", reply);
    let (cfg, error) = ask_ezllm("plain", url, "ezc-plain");
    assert_eq!(error, None);
    let request = seen.lock().unwrap()[0].to_ascii_lowercase();
    assert!(!request.contains("x-ezllm-"), "{request}");
    assert_eq!(effort_of(&request), "medium");
    assert_eq!(crate::ezllm::context(&cfg), crate::llm::DEFAULT_CONTEXT);
    assert_eq!(crate::ezllm::label(&cfg), None);
}

#[test]
fn an_error_from_ezllm_names_its_call() {
    let refused = serde_json::json!({"error": {"message": "key not allowed"}}).to_string();
    let (url, _) = fake_ezllm(true, "ezc-error", ("401|application/json", refused));
    let (_, error) = ask_ezllm("error", url, "ezc-error");
    let error = error.expect("an error");
    assert!(
        error.ends_with(" (ezllm call c_00000000000000000042)"),
        "{error}"
    );
}
