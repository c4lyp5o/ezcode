mod app;
mod chat;
mod config;
mod editor;
#[cfg(test)]
mod eval;
mod fmt;
mod git;
mod hl;
mod llm;
mod notes;
mod propose;
mod theme;
mod tools;
mod ui;

use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    Event, KeyEventKind,
};
use ratatui::crossterm::execute;
use std::io::stdout;
use std::path::PathBuf;
use std::time::Duration;

fn main() -> std::io::Result<()> {
    let arg = std::env::args().nth(1);
    if matches!(arg.as_deref(), Some("-h") | Some("--help")) {
        println!("Usage: ezcode [DIR]");
        println!();
        println!("A code review tool for your terminal. It opens on what changed in the git");
        println!("repository at DIR, or in the current folder. Press ? inside for every key.");
        println!();
        println!(
            "Config: {} or repo-local .ezcode",
            config::config_path_hint()
        );
        return Ok(());
    }
    if matches!(arg.as_deref(), Some("-V") | Some("--version")) {
        println!("ezcode {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let dir = PathBuf::from(arg.unwrap_or_else(|| ".".into()));
    let Some(root) = git::toplevel(&dir) else {
        eprintln!("ezcode: {} is not inside a git repository", dir.display());
        std::process::exit(1);
    };
    let mut app = app::App::new(root);
    let mut term = ratatui::init();
    // Best-effort on Windows consoles that may not support bracketed paste or mouse capture
    let _ = execute!(stdout(), EnableMouseCapture, EnableBracketedPaste);
    let res = run(&mut term, &mut app);
    let _ = execute!(stdout(), DisableMouseCapture, DisableBracketedPaste);
    ratatui::restore();
    res
}

fn run(term: &mut ratatui::DefaultTerminal, app: &mut app::App) -> std::io::Result<()> {
    while !app.quit {
        term.draw(|f| ui::draw(f, app))?;
        if event::poll(Duration::from_millis(if app.chat.busy { 100 } else { 250 }))? {
            match event::read()? {
                Event::Key(k) if matches!(k.kind, KeyEventKind::Press | KeyEventKind::Repeat) => {
                    app.key(k)
                }
                Event::Mouse(m) => app.mouse(m),
                Event::Paste(s) => app.paste(&s),
                _ => {}
            }
        }
        app.chat_poll();
        app.tick();
    }
    Ok(())
}
