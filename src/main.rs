mod app;
mod chat;
mod check;
mod config;
mod editor;
#[cfg(test)]
mod eval;
#[cfg(test)]
mod eval_replay;
#[cfg(test)]
mod eval_work;
mod ezllm;
mod fmt;
mod git;
mod hl;
mod llm;
mod memory;
mod notes;
mod project;
mod propose;
mod run;
mod theme;
mod tools;
mod ui;

use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    Event, KeyEventKind,
};
use ratatui::crossterm::execute;
use std::ffi::OsString;
use std::io::stdout;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, PartialEq, Eq)]
enum CliAction {
    Help,
    Version,
    Run(PathBuf),
}

fn parse_args<I, S>(args: I) -> Result<CliAction, String>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let mut dir: Option<PathBuf> = None;
    let mut positional_only = false;
    for raw in args {
        let os: OsString = raw.into();
        if !positional_only && let Some(s) = os.to_str() {
            match s {
                "-h" | "--help" => return Ok(CliAction::Help),
                "-V" | "--version" => return Ok(CliAction::Version),
                "--" => {
                    positional_only = true;
                    continue;
                }
                _ if s.starts_with('-') && s.len() > 1 => {
                    return Err(format!("unknown option '{s}' (try 'ezcode --help')"));
                }
                _ => {}
            }
        }
        if dir.is_some() {
            return Err(format!(
                "unexpected argument '{}' (usage: ezcode [DIR])",
                os.to_string_lossy()
            ));
        }
        dir = Some(PathBuf::from(os));
    }
    Ok(CliAction::Run(dir.unwrap_or_else(|| PathBuf::from("."))))
}

fn main() -> std::io::Result<()> {
    let dir = match parse_args(std::env::args_os().skip(1)) {
        Ok(CliAction::Help) => {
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
        Ok(CliAction::Version) => {
            println!("ezcode {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Ok(CliAction::Run(dir)) => dir,
        Err(msg) => {
            eprintln!("ezcode: {msg}");
            std::process::exit(2);
        }
    };
    let Some(root) = git::toplevel(&dir) else {
        eprintln!("ezcode: {} is not inside a git repository", dir.display());
        std::process::exit(1);
    };
    let mut app = app::App::new(root);
    let mut term = ratatui::init();
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // a read-only tool's panic becomes its tool result, so keep the screen as it is
        if std::thread::current().name() == Some(llm::TOOL_THREAD) {
            return;
        }
        let _ = execute!(stdout(), DisableMouseCapture, DisableBracketedPaste);
        prev_hook(info);
    }));
    // Best-effort on Windows consoles that may not support bracketed paste or mouse capture
    let _ = execute!(stdout(), EnableMouseCapture, EnableBracketedPaste);
    let res = run(&mut term, &mut app);
    app.chat
        .cancel
        .store(true, std::sync::atomic::Ordering::Relaxed);
    app.run_ask = None;
    let stopped = app.chat.active_commands.shutdown(Duration::from_secs(3));
    let _ = execute!(stdout(), DisableMouseCapture, DisableBracketedPaste);
    ratatui::restore();
    if !stopped {
        eprintln!("ezcode: timed out waiting for command cleanup");
    }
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
        if app.quit {
            break;
        }
        app.chat_poll();
        app.tick();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_args_parse_flags_and_dir() {
        assert_eq!(
            parse_args(std::iter::empty::<&str>()),
            Ok(CliAction::Run(PathBuf::from(".")))
        );
        assert_eq!(parse_args(["-h"]), Ok(CliAction::Help));
        assert_eq!(parse_args(["my-repo", "--help"]), Ok(CliAction::Help));
        assert_eq!(parse_args(["--version"]), Ok(CliAction::Version));
        assert_eq!(
            parse_args(["my-repo"]),
            Ok(CliAction::Run(PathBuf::from("my-repo")))
        );
        assert_eq!(
            parse_args(["--", "-dash-dir"]),
            Ok(CliAction::Run(PathBuf::from("-dash-dir")))
        );
        assert!(parse_args(["--bogus"]).is_err());
        assert!(parse_args(["dir1", "dir2"]).is_err());
    }
}
