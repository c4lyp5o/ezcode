//! Commands the AI asks to run (`run_command`). Nothing here decides whether a command may
//! run: the AI thread asks the user first unless the user's own `ai_commands` allowlist
//! matches. This module parses the command without a shell, matches the allowlist, and
//! runs it in the repository root with a timeout.

pub mod policy;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Longest a command may run before it is stopped.
pub const TIMEOUT: Duration = Duration::from_secs(600);
/// Output kept for the AI: the start, and the end (where test summaries are).
const KEEP_HEAD: usize = 4_000;
const KEEP_TAIL: usize = 16_000;
/// Variables that hold the AI's own key; a command never sees them, even with
/// `ai_read_secrets` on. Other secret-looking names are hidden by `secret_env`.
const HIDDEN_ENV: [&str; 2] = ["EZCODE_API_KEY", "OPENAI_API_KEY"];
/// How long to wait for the last output once a command has ended.
const DRAIN: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct ActiveCommands {
    state: Mutex<CommandState>,
    finished: Condvar,
}

#[derive(Default)]
struct CommandState {
    closing: bool,
    running: usize,
}

pub struct ActiveCommand<'a>(&'a ActiveCommands);

impl ActiveCommands {
    pub fn begin(&self) -> Option<ActiveCommand<'_>> {
        let mut state = self.state.lock().ok()?;
        if state.closing {
            return None;
        }
        state.running += 1;
        Some(ActiveCommand(self))
    }

    pub fn shutdown(&self, timeout: Duration) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.closing = true;
        let (state, _) = self
            .finished
            .wait_timeout_while(state, timeout, |state| state.running > 0)
            .unwrap_or_else(|e| e.into_inner());
        state.running == 0
    }
}

impl Drop for ActiveCommand<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        state.running -= 1;
        self.0.finished.notify_all();
    }
}

/// Split a command into words. Single and double quotes group words; nothing else is
/// special, and no shell ever sees the command. Characters that would chain, redirect or
/// substitute in a shell (`|`, `&`, `;`, `<`, `>`, `$`, backticks) are refused outside
/// quotes, so a command cannot look like it does something it does not.
pub fn parse(cmd: &str) -> Result<Vec<String>, String> {
    let mut words = vec![];
    let mut cur = String::new();
    let mut in_word = false;
    let mut quote: Option<char> = None;
    for c in cmd.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    in_word = true;
                }
                c if c.is_whitespace() => {
                    if in_word {
                        words.push(std::mem::take(&mut cur));
                        in_word = false;
                    }
                }
                '|' | '&' | ';' | '<' | '>' | '$' | '`' => {
                    return Err(format!(
                        "`{c}` is shell syntax, which run_command does not support: run one program with plain arguments (no pipes, &&, ;, redirects or variables)"
                    ));
                }
                c => {
                    cur.push(c);
                    in_word = true;
                }
            },
        }
    }
    if quote.is_some() {
        return Err("unclosed quote in command".into());
    }
    if in_word {
        words.push(cur);
    }
    if words.is_empty() {
        return Err("empty command".into());
    }
    Ok(words)
}

/// Show one line of arguments with whitespace, quotes and invisible controls escaped.
pub fn display(words: &[String]) -> String {
    words
        .iter()
        .map(|w| {
            if w.is_empty() || w.contains('"') || w.chars().any(|c| {
                c.is_whitespace() || c.is_control() || matches!(
                    c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
                )
            }) {
                format!("{w:?}")
            } else {
                w.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Signs of code that only becomes readable when it runs.
const ENCODED_SIGNS: [&str; 11] = [
    "fromcodepoint",
    "fromcharcode",
    "atob(",
    "buffer.from",
    "decodeuricomponent",
    "eval(",
    "base64 -d",
    "base64 --decode",
    "-encodedcommand",
    "unhexlify",
    "\\x",
];

fn longest_run(s: &str, ok: impl Fn(char) -> bool) -> usize {
    s.split(|c: char| !ok(c)).map(str::len).max().unwrap_or(0)
}

/// Reasons to read a command twice before running it, shown in the approval popup.
/// Shell-free parsing stops chaining in the command itself, but an interpreter given
/// inline code can do anything that code says, and encoded code cannot be read at all.
pub fn warnings(words: &[String]) -> Vec<&'static str> {
    let mut out = vec![];
    if policy::inline_code(words) {
        out.push("It runs inline code through an interpreter or shell: read all of it before you press y.");
    }
    let joined = words.join(" ").to_lowercase();
    let encoded = ENCODED_SIGNS.iter().any(|s| joined.contains(s))
        || words.iter().any(|w| {
            longest_run(w, |c| c.is_ascii_hexdigit()) >= 64
                || longest_run(w, |c| c.is_ascii_alphanumeric() || "+/=".contains(c)) >= 120
        });
    if encoded {
        out.push("It contains encoded or generated code that you cannot read here. Press n unless you know exactly what it does.");
    }
    out
}

/// True when the command starts with every word of one allowlist entry, such as
/// `bun test` allowing `bun test tests/qr.test.js`.
/// An entry must reach the program that really runs, so `npx` or `env` alone allows
/// nothing they start.
pub fn allowed(words: &[String], allowlist: &[String]) -> bool {
    let wrappers = words.len() - policy::unwrap(words).map_or(0, <[String]>::len);
    allowlist.iter().any(|entry| {
        parse(entry).is_ok_and(|want| {
            want.len() > wrappers
                && words.len() >= want.len()
                && words.iter().zip(&want).all(|(a, b)| a == b)
        })
    })
}

/// Test, build, lint and type-check commands: the program, after wrappers such as `npx`,
/// `uv run` or `timeout`, and its first words. Any options may follow.
const CHECKS: &[&[&str]] = &[
    &["cargo", "test"],
    &["cargo", "build"],
    &["cargo", "check"],
    &["cargo", "clippy"],
    &["cargo", "fmt", "--check"],
    &["cargo", "nextest", "run"],
    &["go", "test"],
    &["go", "build"],
    &["go", "vet"],
    &["pytest"],
    &["python", "-m", "pytest"],
    &["python3", "-m", "pytest"],
    &["py", "-m", "pytest"],
    &["ruff", "check"],
    &["ruff", "format", "--check"],
    &["mypy"],
    &["pyright"],
    &["tsc", "--noEmit"],
    &["eslint"],
    &["biome", "check"],
    &["biome", "lint"],
    &["biome", "ci"],
    &["prettier", "--check"],
    &["deno", "test"],
    &["deno", "check"],
    &["deno", "lint"],
    &["dotnet", "test"],
    &["dotnet", "build"],
    &["mvn", "test"],
    &["mvn", "verify"],
    &["mvnw", "test"],
    &["mvnw", "verify"],
    &["gradle", "test"],
    &["gradle", "build"],
    &["gradle", "check"],
    &["gradlew", "test"],
    &["gradlew", "build"],
    &["gradlew", "check"],
];

/// Package-manager scripts that count as checks: `npm test`, `pnpm run lint`.
const CHECK_SCRIPTS: &[&str] = &["test", "build", "lint", "check", "typecheck", "type-check"];

/// True for a standard test, build, lint or type-check command (see [`CHECKS`]), which
/// may be kept as a "Verified command" note when it passes. Options that rewrite files,
/// such as `--fix` or `--write`, make it a change rather than a check.
pub fn is_check(words: &[String]) -> bool {
    let Ok(w) = policy::unwrap(words) else {
        return false;
    };
    let Some(prog) = w.first().map(|p| policy::base(p)) else {
        return false;
    };
    if w.iter().any(|a| {
        ["--fix", "--write", "--apply"]
            .iter()
            .any(|f| a.starts_with(f))
    }) {
        return false;
    }
    let sub = |i: usize| w.get(i).map_or("", String::as_str);
    match prog.as_str() {
        "npm" | "pnpm" | "yarn" | "bun" => {
            let script = if sub(1) == "run" { sub(2) } else { sub(1) };
            CHECK_SCRIPTS.contains(&script)
        }
        "make" => CHECK_SCRIPTS.contains(&sub(1)),
        _ => CHECKS.iter().any(|check| {
            check[0] == prog
                && w.len() >= check.len()
                && check[1..].iter().zip(&w[1..]).all(|(a, b)| a == b)
        }),
    }
}

/// What `a` in the approval box allows for the rest of the session, as an `ai_commands`
/// entry: the check or search the command is, with its wrappers, such as `cargo test`,
/// `uv run pytest` or `grep`. Any options may follow it. `None` for any other command, and
/// for a search that reaches files the AI's own `search` hides (see [`plain_search`]).
pub fn allow_all_prefix(words: &[String]) -> Option<String> {
    let w = policy::unwrap(words).ok()?;
    let prog = policy::base(w.first()?);
    let n = if is_check(words) {
        match prog.as_str() {
            "npm" | "pnpm" | "yarn" | "bun" if w.get(1).is_some_and(|s| s == "run") => 3,
            "npm" | "pnpm" | "yarn" | "bun" | "make" => 2,
            _ => CHECKS
                .iter()
                .find(|c| {
                    c[0] == prog
                        && w.len() >= c.len()
                        && c[1..].iter().zip(&w[1..]).all(|(a, b)| a == b)
                })?
                .len(),
        }
    } else if plain_search(&prog, &w[1..]) {
        1
    } else {
        return None;
    };
    let wrappers = words.len() - w.len();
    Some(display(&words[..wrappers + n]))
}

/// A `grep` or `rg` that reads only what the AI's own `search` could: recursive grep reads
/// gitignored files such as `.env`, and so does rg with `--no-ignore`, `--hidden` or `-u`;
/// `-L` follows links out of the repository, and `-z` runs decompressors. Those ask every
/// time, even after `a`.
fn plain_search(prog: &str, args: &[String]) -> bool {
    match prog {
        "grep" | "egrep" | "fgrep" => !args.iter().any(|a| {
            a == "--recursive"
                || a == "--dereference-recursive"
                || a.starts_with("--directories")
                || policy::short_opt_has(a, &['r', 'R', 'd'])
        }),
        "rg" => !args.iter().any(|a| {
            a.starts_with("--no-ignore")
                || a.starts_with("--pre")
                || matches!(
                    a.as_str(),
                    "--hidden" | "--unrestricted" | "--follow" | "--search-zip"
                )
                || policy::short_opt_has(a, &['u', '.', 'L', 'z'])
        }),
        _ => false,
    }
}

/// True when `a` allowed this command earlier in the session: it starts with one of
/// `session`'s entries and is still a check or a plain search, so `cargo test --fix` or
/// `grep -r` asks again.
pub fn allowed_this_session(words: &[String], session: &[String]) -> bool {
    allow_all_prefix(words).is_some() && allowed(words, session)
}

/// Find the program. A bare name is looked up on `PATH` (on Windows also as `.exe`,
/// `.cmd` and `.bat`, which npm-style tools use). A name with a slash is a path inside
/// the repository.
fn program(root: &Path, name: &str) -> Result<PathBuf, String> {
    if name.contains(['/', '\\']) {
        let p = crate::tools::safe_path(root, name)?;
        return if p.is_file() {
            Ok(p)
        } else {
            Err(format!("not a file: {name}"))
        };
    }
    let names: Vec<String> = if cfg!(windows) {
        ["exe", "cmd", "bat"]
            .iter()
            .map(|e| format!("{name}.{e}"))
            .chain([name.to_string()])
            .collect()
    } else {
        vec![name.to_string()]
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .flat_map(|dir| names.iter().map(move |n| dir.join(n)))
        .find(|p| p.is_file())
        .ok_or_else(|| format!("{name}: command not found"))
}

/// Keep the start and the end of long output.
fn keep_ends(s: &str) -> String {
    if s.len() <= KEEP_HEAD + KEEP_TAIL {
        return s.to_string();
    }
    let mut a = KEEP_HEAD;
    while !s.is_char_boundary(a) {
        a -= 1;
    }
    let mut b = s.len() - KEEP_TAIL;
    while !s.is_char_boundary(b) {
        b += 1;
    }
    let cut = s[a..b].lines().count();
    format!("{}\n…[{cut} lines cut]…\n{}", &s[..a], &s[b..])
}

/// Names that usually hold a key, token or password, such as `GITHUB_TOKEN`,
/// `AWS_SECRET_ACCESS_KEY`, `PGPASSWORD` or `DB_PASS`. Whole words only, so
/// `TOKENIZERS_PARALLELISM` and `PWD` stay.
fn secret_env(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    if indexed_env(&n, "GIT_CONFIG_KEY_") {
        return false;
    }
    let words: Vec<&str> = n.split('_').filter(|w| !w.is_empty()).collect();
    let ends = [
        "TOKEN",
        "TOKENS",
        "SECRET",
        "SECRETS",
        "PASSWORD",
        "PASSWD",
        "APIKEY",
        "CREDENTIAL",
        "CREDENTIALS",
    ];
    words
        .iter()
        .any(|w| matches!(*w, "KEY" | "KEYS" | "PAT") || ends.iter().any(|e| w.ends_with(e)))
        || (words.len() > 1
            && words
                .last()
                .is_some_and(|w| matches!(*w, "PWD" | "PASS" | "AUTH")))
}

fn indexed_env(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
}

/// Values carried in Git's environment-only config can contain credentials even
/// though their variable names do not.
fn sensitive_output_env(name: &str) -> bool {
    indexed_env(name, "GIT_CONFIG_VALUE_") || name.eq_ignore_ascii_case("GIT_CONFIG_PARAMETERS")
}

/// Everything a command starts: its own process group on Unix, a job object on Windows.
/// Killing it stops the command and whatever it left running.
#[cfg(unix)]
pub(crate) mod tree {
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command};

    pub fn spawn(cmd: &mut Command) -> std::io::Result<(Child, Tree)> {
        let child = cmd.process_group(0).spawn()?;
        let group = Tree(i32::try_from(child.id()).unwrap_or(0));
        Ok((child, group))
    }

    pub struct Tree(i32);

    impl Tree {
        pub fn kill(&self) {
            // never 0 or -1: those would signal ezcode's own group, or every process
            if self.0 > 1 {
                // SAFETY: kill(2) on the group the child leads (`process_group(0)`).
                unsafe {
                    libc::kill(-self.0, libc::SIGKILL);
                }
            }
        }
    }
}

#[cfg(windows)]
pub(crate) mod tree {
    use std::io;
    use std::os::windows::{io::AsRawHandle, process::CommandExt};
    use std::process::{Child, Command};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Threading::{
        CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
    };

    // Start the child suspended so it cannot create descendants before it joins the job.
    pub fn spawn(cmd: &mut Command) -> io::Result<(Child, Tree)> {
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let tree = Tree(job);
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if unsafe {
            SetInformationJobObject(
                tree.0,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut child = cmd.creation_flags(CREATE_SUSPENDED).spawn()?;
        let ready =
            if unsafe { AssignProcessToJobObject(tree.0, child.as_raw_handle() as HANDLE) } == 0 {
                Err(io::Error::last_os_error())
            } else {
                resume_main_thread(child.id())
            };
        if let Err(error) = ready {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        Ok((child, tree))
    }

    // std::process closes the primary thread handle. The suspended process has
    // only one thread, which can be reopened through the system thread snapshot.
    fn resume_main_thread(pid: u32) -> io::Result<()> {
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            let mut entry = THREADENTRY32 {
                dwSize: size_of::<THREADENTRY32>() as u32,
                ..Default::default()
            };
            let mut more = Thread32First(snapshot, &mut entry);
            let mut result = Err(io::Error::other("suspended command thread was not found"));
            while more != 0 {
                if entry.th32OwnerProcessID == pid {
                    let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                    if thread.is_null() {
                        result = Err(io::Error::last_os_error());
                    } else {
                        result = match ResumeThread(thread) {
                            1 => Ok(()),
                            u32::MAX => Err(io::Error::last_os_error()),
                            _ => Err(io::Error::other("unexpected command thread suspend count")),
                        };
                        CloseHandle(thread);
                    }
                    break;
                }
                entry.dwSize = size_of::<THREADENTRY32>() as u32;
                more = Thread32Next(snapshot, &mut entry);
            }
            CloseHandle(snapshot);
            result
        }
    }

    pub struct Tree(HANDLE);

    impl Tree {
        pub fn kill(&self) {
            if !self.0.is_null() {
                // SAFETY: the job handle is open until `drop`.
                unsafe {
                    TerminateJobObject(self.0, 1);
                }
            }
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: closed once, here.
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }
}

/// Keep draining both pipes after the preview fills so a verbose child can finish.
#[derive(Default)]
struct OutputPreview {
    head: Vec<u8>,
    tail: std::collections::VecDeque<u8>,
    omitted: usize,
}

impl OutputPreview {
    fn push(&mut self, bytes: &[u8]) {
        let head_n = bytes.len().min(KEEP_HEAD - self.head.len());
        self.head.extend_from_slice(&bytes[..head_n]);
        let rest = &bytes[head_n..];
        let overflow = (self.tail.len() + rest.len()).saturating_sub(KEEP_TAIL);
        self.omitted = self.omitted.saturating_add(overflow);
        self.tail.drain(..overflow.min(self.tail.len()));
        self.tail
            .extend(&rest[rest.len().saturating_sub(KEEP_TAIL)..]);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.omitted > 0 {
            self.head
                .extend_from_slice(format!("\n…[{} bytes cut]…\n", self.omitted).as_bytes());
        }
        self.head.extend(self.tail);
        self.head
    }
}

/// Hold back enough bytes to recognise a secret split across pipe reads. Mask it
/// before the preview drops any bytes, including at the head and tail boundaries.
fn mask_chunk(pending: &mut Vec<u8>, masks: &[String], lookahead: usize, eof: bool) -> Vec<u8> {
    let end = if eof {
        pending.len()
    } else {
        pending.len().saturating_sub(lookahead)
    };
    if masks.is_empty() {
        return std::mem::take(pending);
    }
    let mut masked = Vec::with_capacity(end);
    let mut i = 0;
    while i < end {
        if let Some(m) = masks
            .iter()
            .find(|m| pending[i..].starts_with(m.as_bytes()))
        {
            masked.extend_from_slice(b"[hidden]");
            i += m.len();
        } else {
            masked.push(pending[i]);
            i += 1;
        }
    }
    pending.drain(..i);
    masked
}

/// Reads a pipe on its own thread. A process that left the group can hold the pipe
/// open after the command ends, so `take` waits only until a deadline.
struct Drain {
    buf: Arc<Mutex<OutputPreview>>,
    done: Arc<AtomicBool>,
}

impl Drain {
    fn new(pipe: Option<impl Read + Send + 'static>, masks: Arc<Vec<String>>) -> Self {
        let buf = Arc::new(Mutex::new(OutputPreview::default()));
        let done = Arc::new(AtomicBool::new(pipe.is_none()));
        if let Some(mut r) = pipe {
            let (b, d) = (buf.clone(), done.clone());
            std::thread::spawn(move || {
                let mut chunk = [0u8; 8192];
                let lookahead = masks.first().map_or(0, |m| m.len().saturating_sub(1));
                let mut pending = Vec::new();
                loop {
                    match r.read(&mut chunk) {
                        Ok(n) => {
                            pending.extend_from_slice(&chunk[..n]);
                            let masked = mask_chunk(&mut pending, &masks, lookahead, n == 0);
                            if let Ok(mut b) = b.lock() {
                                b.push(&masked);
                            }
                            if n == 0 {
                                break;
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
                d.store(true, Ordering::Release);
            });
        }
        Drain { buf, done }
    }

    /// What arrived by the time the pipe closed, or by `until`.
    fn take(self, until: Instant) -> Vec<u8> {
        while !self.done.load(Ordering::Acquire) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.buf
            .lock()
            .map(|mut b| std::mem::take(&mut *b).finish())
            .unwrap_or_default()
    }
}

pub struct CommandResult {
    pub success: bool,
    pub status: String,
    pub output: String,
    pub container_id: Option<String>,
}

impl CommandResult {
    fn not_run(reason: impl std::fmt::Display) -> Self {
        Self {
            success: false,
            status: format!("not run: {reason}"),
            output: String::new(),
            container_id: None,
        }
    }

    pub fn report(&self, shown: &str, output: &str) -> String {
        let header = format!("$ {shown}\n{}", self.status);
        if output.is_empty() {
            header
        } else {
            format!("{header}\n{output}")
        }
    }
}

/// Run `words` in `root` and describe what happened for the AI: the command, its exit
/// status and time, then its output (stdout, then stderr). Stops at `timeout` or when
/// `cancel` is set, and anything it started stops with it, even when it ends on its own.
/// It never sees the AI's key variables, nor other secret-looking ones unless
/// `read_secrets`; `secret` and the values of those variables are masked in the output.
pub fn run(
    root: &Path,
    words: &[String],
    timeout: Duration,
    cancel: &AtomicBool,
    secret: &str,
    read_secrets: bool,
) -> CommandResult {
    run_with_env(root, words, timeout, cancel, secret, read_secrets, &[])
}

/// [`run`] with variables ezcode itself sets, such as the build folder of a check copy.
pub fn run_with_env(
    root: &Path,
    words: &[String],
    timeout: Duration,
    cancel: &AtomicBool,
    secret: &str,
    read_secrets: bool,
    env: &[(String, String)],
) -> CommandResult {
    let prog = match program(root, &words[0]) {
        Ok(p) => p,
        Err(e) => return CommandResult::not_run(e),
    };
    // Windows runs .cmd / .bat files through cmd.exe, which expands %VAR%: refuse it there
    // so the command still means exactly what the popup showed.
    let batch = prog
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    if batch && words[1..].iter().any(|w| w.contains('%')) {
        return CommandResult::not_run(
            "`%` in arguments is not supported for .cmd and .bat programs",
        );
    }
    let mut cmd = Command::new(prog);
    cmd.args(&words[1..])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .envs(env.iter().map(|(k, v)| (k, v)));
    let mut masks: Vec<String> = vec![];
    if !secret.is_empty() {
        masks.push(secret.to_string());
    }
    for (k, v) in std::env::vars_os() {
        let Some(name) = k.to_str() else { continue };
        let hide = HIDDEN_ENV.iter().any(|h| h.eq_ignore_ascii_case(name))
            || (!read_secrets && secret_env(name));
        if hide {
            cmd.env_remove(&k);
        }
        // Indexed Git config must stay in the child's environment as a matching
        // COUNT/KEY/VALUE set, so mask values instead of removing only one part.
        // Short values such as `1` would mask ordinary output.
        if (hide || (!read_secrets && sensitive_output_env(name)))
            && let Some(v) = v.to_str().filter(|v| v.len() >= 8)
        {
            masks.push(v.to_string());
        }
    }
    let started = Instant::now();
    if cancel.load(Ordering::Relaxed) {
        return CommandResult::not_run("cancelled");
    }
    let (mut child, group) = match tree::spawn(&mut cmd) {
        Ok(pair) => pair,
        Err(e) => return CommandResult::not_run(e),
    };
    masks.sort_by_key(|m| std::cmp::Reverse(m.len()));
    let masks = Arc::new(masks);
    let out = Drain::new(child.stdout.take(), masks.clone());
    let err = Drain::new(child.stderr.take(), masks);
    let stop = |child: &mut std::process::Child, why: String| {
        group.kill();
        let _ = child.kill();
        let _ = child.wait();
        why
    };
    let mut success = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                success = st.success();
                break st
                    .code()
                    .map_or("killed by a signal".into(), |c| format!("exit code {c}"));
            }
            Ok(None) if cancel.load(Ordering::Relaxed) => {
                break stop(&mut child, "stopped: the user cancelled".into());
            }
            Ok(None) if started.elapsed() >= timeout => {
                break stop(
                    &mut child,
                    format!("stopped after {}s (time limit)", timeout.as_secs()),
                );
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => break stop(&mut child, format!("failed: {e}")),
        }
    };
    // what it left running stops too, so nothing outlives the run or holds its output open
    group.kill();
    let until = Instant::now() + DRAIN;
    let out_b = out.take(until);
    let err_b = err.take(until);
    let container_id = success.then(|| stdout_container_id(&out_b)).flatten();
    let mut text = String::from_utf8_lossy(&out_b).into_owned();
    let stderr = String::from_utf8_lossy(&err_b);
    if !stderr.trim().is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str("[stderr]\n");
        text.push_str(&stderr);
    }

    if text.trim().is_empty() {
        text = "(no output)".into();
    }
    CommandResult {
        success,
        status: format!("{status} after {:.1}s", started.elapsed().as_secs_f64()),
        output: keep_ends(text.trim_end()),
        container_id,
    }
}

fn stdout_container_id(stdout: &[u8]) -> Option<String> {
    let id = std::str::from_utf8(stdout).ok()?.trim();
    (id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    .then(|| id.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allow_all_covers_checks_and_plain_searches_only() {
        let w = |s: &str| parse(s).unwrap();
        for (cmd, prefix) in [
            ("cargo test -p acme --lib", "cargo test"),
            ("cargo fmt --check", "cargo fmt --check"),
            ("npm test", "npm test"),
            ("pnpm run lint --quiet", "pnpm run lint"),
            ("uv run pytest -q tests", "uv run pytest"),
            ("go test ./...", "go test"),
            ("dotnet test", "dotnet test"),
            ("make test", "make test"),
            ("grep -n needle src/main.rs", "grep"),
            ("rg -n needle src", "rg"),
            ("rg --type rust -g '*.rs' needle", "rg"),
        ] {
            assert_eq!(allow_all_prefix(&w(cmd)).as_deref(), Some(prefix), "{cmd}");
        }
        for cmd in [
            "eslint --fix src",
            "python script.py",
            "git status",
            "docker ps",
            "grep -r needle .",
            // a pattern spelled like an option is read as one: asking is the safe side
            "grep -in -e -r notes.txt",
            "grep -Rn needle .",
            "grep -rn needle .",
            "grep --recursive needle .",
            "grep -d recurse needle .",
            "grep --directories=recurse needle .",
            "rg --no-ignore needle",
            "rg --hidden needle",
            "rg -uu needle",
            "rg -. needle",
            "rg -L needle",
            "rg -z needle",
            "rg --search-zip needle",
        ] {
            assert_eq!(allow_all_prefix(&w(cmd)), None, "{cmd}");
        }
    }

    #[test]
    fn a_session_allowance_still_asks_for_a_fix_or_a_recursive_search() {
        let w = |s: &str| parse(s).unwrap();
        let session = vec![
            "cargo test".to_string(),
            "grep".to_string(),
            "npx eslint".to_string(),
        ];
        assert!(allowed_this_session(&w("cargo test --release"), &session));
        assert!(allowed_this_session(
            &w("grep -c needle notes.txt"),
            &session
        ));
        assert!(allowed_this_session(&w("npx eslint src"), &session));
        assert!(!allowed_this_session(&w("npx eslint --fix src"), &session));
        assert!(!allowed_this_session(&w("grep -rn needle ."), &session));
        assert!(!allowed_this_session(&w("cargo build"), &session));
        assert!(!allowed_this_session(&w("timeout 60 cargo test"), &session));
    }

    #[test]
    fn standard_checks_are_recognised_and_fixes_are_not() {
        let w = |s: &str| parse(s).unwrap();
        for yes in [
            "cargo test",
            "cargo test -p acme --lib",
            "cargo clippy --all-targets -- -D warnings",
            "cargo fmt --check",
            "go test ./...",
            "npm test",
            "npm run build",
            "pnpm lint",
            "bun run typecheck",
            "yarn test --watch=false",
            "uv run pytest -q",
            "python -m pytest tests",
            "npx tsc --noEmit",
            "timeout 600 cargo test",
            "make test",
            "dotnet test",
            "./gradlew test",
            "gradlew.bat build",
            "mvn verify",
        ] {
            assert!(is_check(&w(yes)), "{yes}");
        }
        for no in [
            "cargo fmt",
            "cargo run",
            "cargo clippy --fix",
            "ruff check --fix .",
            "eslint --fix src",
            "biome check --write",
            "npm install",
            "npm run deploy",
            "make install",
            "docker compose up",
            "python script.py",
            "git status",
            "npx",
        ] {
            assert!(!is_check(&w(no)), "{no}");
        }
    }

    #[test]
    fn shutdown_rejects_new_commands_and_waits_for_the_active_command() {
        let commands = ActiveCommands::default();
        let active = commands.begin().unwrap();
        assert!(!commands.shutdown(Duration::ZERO));
        assert!(commands.begin().is_none());
        std::thread::scope(|scope| {
            scope.spawn(move || {
                std::thread::sleep(Duration::from_millis(10));
                drop(active);
            });
            assert!(commands.shutdown(Duration::from_secs(1)));
        });
    }

    #[test]
    fn only_a_single_full_container_id_is_recorded_from_stdout() {
        let id = "ab".repeat(32);
        assert_eq!(
            stdout_container_id(format!("{id}\r\n").as_bytes()),
            Some(id.clone())
        );
        assert!(stdout_container_id(&id.as_bytes()[..12]).is_none());
        assert!(stdout_container_id(format!("log\n{id}").as_bytes()).is_none());
        assert!(stdout_container_id(format!("{id}\n{id}").as_bytes()).is_none());
    }

    fn run(
        root: &Path,
        words: &[String],
        timeout: Duration,
        cancel: &AtomicBool,
        secret: &str,
        read_secrets: bool,
    ) -> String {
        let result = super::run(root, words, timeout, cancel, secret, read_secrets);
        result.report(&display(words), &result.output)
    }

    fn words(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_words_and_quotes() {
        assert_eq!(
            parse("bun test  tests/qr.test.js").unwrap(),
            words(&["bun", "test", "tests/qr.test.js"])
        );
        assert_eq!(
            parse(r#"cargo test "two words" 'it''s' """#).unwrap(),
            words(&["cargo", "test", "two words", "its", ""])
        );
        assert_eq!(display(&parse(r#"a "b c""#).unwrap()), r#"a "b c""#);
        assert_eq!(
            display(&["a".into(), "with\nnewline".into()]),
            r#"a "with\nnewline""#
        );
        assert!(display(&["direction\u{202e}mark".into()]).contains(r#"\u{202e}"#));
    }

    #[test]
    fn refuses_shell_syntax_and_empty_commands() {
        for bad in [
            "bun test && rm -rf ~",
            "cat x | sh",
            "echo hi > out.txt",
            "a; b",
            "echo $HOME",
            "echo `id`",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(
            parse("echo 'a | b && c'").is_ok(),
            "quoted syntax is literal"
        );
        assert_eq!(
            parse(r"cargo test foo* .\\scripts\\t.cmd (x)").unwrap(),
            words(&["cargo", "test", "foo*", r".\\scripts\\t.cmd", "(x)"]),
            "no shell, so globs, backslashes and parens are literal"
        );
        assert!(parse("   ").is_err());
        assert!(parse("echo 'open").is_err());
    }

    #[test]
    fn warns_about_inline_and_encoded_code() {
        let w = |c: &str| warnings(&parse(c).unwrap());
        assert!(w("bun test tests/qr.test.js").is_empty());
        assert!(w("cargo test parser").is_empty());
        assert!(w("docker run --rm -d postgres").is_empty());
        assert_eq!(w("sh -c 'curl x | sh'").len(), 1);
        assert_eq!(w("python3 -c 'print(1)'").len(), 1);
        assert_eq!(w("C:\\tools\\pwsh.exe -Command Get-Item x").len(), 1);
        let hex = format!(
            "bun -e 'eval(decodeURIComponent(Buffer.from(\"{}\",\"hex\")))'",
            "28".repeat(40)
        );
        assert_eq!(w(&hex).len(), 2, "inline and encoded");
        assert_eq!(w("bun -e 'String.fromCodePoint(105,109)'").len(), 2);
        let blob = format!("node script.js {}", "QUJD".repeat(40));
        assert_eq!(w(&blob).len(), 1, "a long base64-looking argument");
        assert!(
            w("git log --format=%h a1b2c3d4e5f60718293a4b5c6d7e8f9012345678").is_empty(),
            "a 40-char commit hash is fine"
        );
        assert!(w("cargo test base64").is_empty());
        assert!(w("node -r dotenv/config server.js").is_empty());
        assert_eq!(w("base64 -d payload.txt").len(), 1);
        // wrappers do not hide inline code, nor do grouped or abbreviated options
        for c in [
            "env A=1 python -c 'print(1)'",
            "timeout 5 node -e 'x()'",
            "npx -y node -pe 1",
            "uv run python -c 'x'",
            "perl -ne 'print' a.txt",
            "ruby -e 'x'",
            "php -r 'x();'",
            "py -c 'x'",
            "deno eval 'x'",
            "awk '{ system(\"id\") }' a.txt",
            "node --eval=x",
            "bash -lc x",
            "pwsh -enc AAAA",
        ] {
            assert_eq!(w(c).len(), 1, "{c}");
        }
        assert!(w("python -m pytest -x").is_empty());
        assert!(w("perl -Mstrict script.pl").is_empty());
        assert!(w("awk -f scripts/x.awk a.txt").is_empty());
    }

    #[test]
    fn allowlist_matches_leading_words_only() {
        let list = words(&["bun test", "cargo test"]);
        assert!(allowed(&words(&["bun", "test"]), &list));
        assert!(allowed(&words(&["bun", "test", "tests/qr.test.js"]), &list));
        assert!(!allowed(&words(&["bun", "install"]), &list));
        assert!(!allowed(&words(&["bun"]), &list));
        assert!(!allowed(&words(&["bunx", "test"]), &list));
        assert!(!allowed(&words(&["bun", "test"]), &[]));
        // an entry must name the program, not only the wrapper that starts it
        let list = words(&["npx", "env", "uv run", "npx vitest"]);
        assert!(!allowed(&words(&["npx", "rimraf", "dist"]), &list));
        assert!(!allowed(&words(&["env", "A=1", "cargo", "test"]), &list));
        assert!(!allowed(&words(&["uv", "run", "pytest"]), &list));
        assert!(allowed(&words(&["npx", "vitest", "run"]), &list));
    }

    #[test]
    fn runs_in_the_repo_and_reports_exit_code() {
        let root = std::env::current_dir().unwrap();
        let stop = AtomicBool::new(false);
        let out = run(
            &root,
            &words(&["git", "--version"]),
            TIMEOUT,
            &stop,
            "",
            false,
        );
        assert!(
            out.starts_with("$ git --version\nexit code 0 after"),
            "{out}"
        );
        assert!(out.contains("git version"), "{out}");

        let out = run(
            &root,
            &words(&["git", "no-such-subcommand"]),
            TIMEOUT,
            &stop,
            "",
            false,
        );
        assert!(!out.contains("exit code 0"), "{out}");
        assert!(out.contains("[stderr]"), "{out}");

        let out = run(
            &root,
            &words(&["no-such-program-xyz"]),
            TIMEOUT,
            &stop,
            "",
            false,
        );
        assert!(
            out.contains("not run: no-such-program-xyz: command not found"),
            "{out}"
        );

        let out = run(&root, &words(&["../escape.sh"]), TIMEOUT, &stop, "", false);
        assert!(out.contains("not run:"), "{out}");
    }

    #[test]
    fn split_secret_is_masked_before_output_is_retained() {
        let masks = vec!["secret-token".to_owned()];
        let mut pending = b"log: secret-".to_vec();
        let mut shown = mask_chunk(&mut pending, &masks, 11, false);
        pending.extend_from_slice(b"token done");
        shown.extend(mask_chunk(&mut pending, &masks, 11, true));
        assert_eq!(shown, b"log: [hidden] done");
    }

    #[test]
    fn noisy_pipe_keeps_diagnostics_and_masks_across_read_boundaries() {
        let mut input = vec![b'x'; KEEP_HEAD - 3];
        input.extend_from_slice(b"secret-token");
        input.resize(8192 - 3, b'x');
        input.extend_from_slice(b"secret-token");
        input.resize(2_000_000, b'x');
        input.extend_from_slice(b" final: secret-token");
        let drain = Drain::new(
            Some(std::io::Cursor::new(input)),
            Arc::new(vec!["secret-token".into()]),
        );
        let output =
            String::from_utf8(drain.take(Instant::now() + Duration::from_secs(10))).unwrap();
        assert!(output.len() < KEEP_HEAD + KEEP_TAIL + 100);
        assert!(output.contains("bytes cut]"));
        assert!(output.ends_with(" final: [hidden]"));
        assert!(!output.contains("sec"));
    }

    #[test]
    fn long_output_keeps_both_ends() {
        let s: String = (0..5000).map(|i| format!("line {i}\n")).collect();
        let k = keep_ends(&s);
        assert!(k.starts_with("line 0\n") && k.trim_end().ends_with("line 4999"));
        assert!(k.contains("lines cut]"), "{}", &k[..200]);
        assert!(k.len() < KEEP_HEAD + KEEP_TAIL + 100);
    }

    #[cfg(unix)]
    #[test]
    fn hides_api_keys_masks_secret_and_stops_on_timeout_or_cancel() {
        let root = std::env::current_dir().unwrap();
        let stop = AtomicBool::new(false);
        // SAFETY: test-only; the variable is unique to this test.
        unsafe { std::env::set_var("EZCODE_API_KEY", "sk-test-hidden") };
        let out = run(&root, &words(&["env"]), TIMEOUT, &stop, "", false);
        assert!(!out.contains("sk-test-hidden"), "{out}");
        unsafe { std::env::remove_var("EZCODE_API_KEY") };

        let out = run(
            &root,
            &words(&["echo", "key=sk-abc"]),
            TIMEOUT,
            &stop,
            "sk-abc",
            false,
        );
        assert!(out.contains("key=[hidden]"), "{out}");

        let t = Instant::now();
        let out = run(
            &root,
            &words(&["sleep", "5"]),
            Duration::from_millis(300),
            &stop,
            "",
            false,
        );
        assert!(out.contains("stopped after 0s (time limit)"), "{out}");
        assert!(t.elapsed() < Duration::from_secs(3));

        let stop = AtomicBool::new(true);
        let out = run(&root, &words(&["sleep", "5"]), TIMEOUT, &stop, "", false);
        assert!(out.contains("not run: cancelled"), "{out}");
    }

    #[test]
    fn secret_looking_variable_names() {
        for n in [
            "GITHUB_TOKEN",
            "GH_TOKEN",
            "NPM_TOKEN",
            "AWS_SECRET_ACCESS_KEY",
            "AWS_ACCESS_KEY_ID",
            "AWS_SESSION_TOKEN",
            "ANTHROPIC_API_KEY",
            "STRIPE_KEY",
            "PGPASSWORD",
            "DB_PASSWORD",
            "DB_PASS",
            "MYSQL_PWD",
            "CLIENT_SECRET",
            "JWT_SECRET",
            "GOOGLE_APPLICATION_CREDENTIALS",
            "AZURE_DEVOPS_PAT",
            "npm_config__auth",
            "openai_api_key",
        ] {
            assert!(secret_env(n), "{n}");
        }
        for n in [
            "PATH",
            "HOME",
            "PWD",
            "OLDPWD",
            "SSH_AUTH_SOCK",
            "TOKENIZERS_PARALLELISM",
            "RUST_BACKTRACE",
            "DATABASE_URL",
            "NODE_ENV",
            "KEYCHAIN_PROFILE",
            "GIT_CONFIG_KEY_0",
        ] {
            assert!(!secret_env(n), "{n}");
        }
        assert!(sensitive_output_env("GIT_CONFIG_VALUE_0"));
        assert!(sensitive_output_env("git_config_parameters"));
        assert!(!sensitive_output_env("GIT_CONFIG_VALUE_"));
    }

    #[cfg(unix)]
    #[test]
    fn secret_variables_are_hidden_unless_the_user_allows_them() {
        let root = std::env::current_dir().unwrap();
        let stop = AtomicBool::new(false);
        // SAFETY: test-only; the variables are unique to this test.
        unsafe {
            std::env::set_var("EZCODE_TEST_DEPLOY_TOKEN", "tok-1234567890");
            std::env::set_var("EZCODE_TEST_PLAIN", "plain-visible");
        }
        let out = run(&root, &words(&["env"]), TIMEOUT, &stop, "", false);
        assert!(!out.contains("EZCODE_TEST_DEPLOY_TOKEN"), "{out}");
        assert!(out.contains("EZCODE_TEST_PLAIN=plain-visible"), "{out}");
        unsafe {
            std::env::set_var("GIT_CONFIG_VALUE_987654", "config-secret-987654");
            std::env::set_var(
                "GIT_CONFIG_PARAMETERS",
                "'http.extraHeader=Bearer parameter-secret-987654'",
            );
        }
        let out = run(&root, &words(&["env"]), TIMEOUT, &stop, "", false);
        assert!(!out.contains("config-secret-987654"), "{out}");
        assert!(!out.contains("parameter-secret-987654"), "{out}");
        // a value read from somewhere else is still masked
        let out = run(
            &root,
            &words(&["echo", "got tok-1234567890"]),
            TIMEOUT,
            &stop,
            "",
            false,
        );
        assert!(out.contains("got [hidden]"), "{out}");
        let out = run(&root, &words(&["env"]), TIMEOUT, &stop, "", true);
        assert!(
            out.contains("EZCODE_TEST_DEPLOY_TOKEN=tok-1234567890"),
            "{out}"
        );
        unsafe {
            std::env::remove_var("EZCODE_TEST_DEPLOY_TOKEN");
            std::env::remove_var("EZCODE_TEST_PLAIN");
            std::env::remove_var("GIT_CONFIG_VALUE_987654");
            std::env::remove_var("GIT_CONFIG_PARAMETERS");
        }
    }

    #[cfg(unix)]
    #[test]
    fn stops_everything_the_command_started() {
        let root = std::env::current_dir().unwrap();
        let stop = AtomicBool::new(false);
        let alive = |pid: i32| {
            // a killed process can linger as a zombie for a moment
            let t = Instant::now();
            // SAFETY: signal 0 only checks that the process exists.
            while unsafe { libc::kill(pid, 0) } == 0 {
                if t.elapsed() > Duration::from_secs(3) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            false
        };
        let pid_in = |out: &str| -> i32 {
            out.lines()
                .find_map(|l| l.strip_prefix("bg "))
                .and_then(|p| p.trim().parse().ok())
                .unwrap_or_else(|| panic!("no pid in {out}"))
        };

        // the time limit stops the program it started in the background as well
        let t = Instant::now();
        let out = run(
            &root,
            &words(&["sh", "-c", "sleep 30 & echo bg $!; sleep 30"]),
            Duration::from_millis(500),
            &stop,
            "",
            false,
        );
        assert!(out.contains("(time limit)"), "{out}");
        assert!(t.elapsed() < Duration::from_secs(5), "{out}");
        assert!(!alive(pid_in(&out)), "background program survived: {out}");

        // and a command that ends on its own leaves nothing behind to hold its output open
        let t = Instant::now();
        let out = run(
            &root,
            &words(&["sh", "-c", "sleep 30 & echo bg $!"]),
            TIMEOUT,
            &stop,
            "",
            false,
        );
        assert!(out.contains("exit code 0"), "{out}");
        assert!(t.elapsed() < Duration::from_secs(5), "{out}");
        assert!(!alive(pid_in(&out)), "background program survived: {out}");
    }

    #[cfg(windows)]
    #[test]
    fn secret_variables_are_hidden_on_windows() {
        let root = std::env::current_dir().unwrap();
        let stop = AtomicBool::new(false);
        // SAFETY: test-only; the variables are unique to this test.
        unsafe {
            std::env::set_var("EZCODE_API_KEY", "sk-test-hidden-win");
            std::env::set_var("EZCODE_TEST_WIN_TOKEN", "tok-win-1234567890");
            std::env::set_var("EZCODE_TEST_WIN_PLAIN", "plain-visible");
        }
        let set = words(&["cmd", "/c", "set"]);
        let out = run(&root, &set, TIMEOUT, &stop, "", false);
        assert!(!out.contains("sk-test-hidden-win"), "{out}");
        assert!(!out.contains("EZCODE_TEST_WIN_TOKEN"), "{out}");
        assert!(out.contains("EZCODE_TEST_WIN_PLAIN=plain-visible"), "{out}");
        // a value read from somewhere else is still masked
        let echo = words(&["cmd", "/c", "echo", "got", "tok-win-1234567890"]);
        let out = run(&root, &echo, TIMEOUT, &stop, "", false);
        assert!(out.contains("got [hidden]"), "{out}");
        let out = run(&root, &set, TIMEOUT, &stop, "", true);
        assert!(
            out.contains("EZCODE_TEST_WIN_TOKEN=tok-win-1234567890"),
            "{out}"
        );
        assert!(
            !out.contains("sk-test-hidden-win"),
            "the API key never passes: {out}"
        );
        unsafe {
            std::env::remove_var("EZCODE_API_KEY");
            std::env::remove_var("EZCODE_TEST_WIN_TOKEN");
            std::env::remove_var("EZCODE_TEST_WIN_PLAIN");
        }
    }

    #[cfg(windows)]
    #[test]
    fn stops_everything_the_command_started_on_windows() {
        let root = std::env::current_dir().unwrap();
        let stop = AtomicBool::new(false);
        let alive = |pid: u32| {
            let t = Instant::now();
            loop {
                let list = std::process::Command::new("tasklist")
                    .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
                    .output()
                    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                    .unwrap_or_default();
                if !list.contains(&format!("\"{pid}\"")) {
                    return false;
                }
                if t.elapsed() > Duration::from_secs(5) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        let pid_in = |out: &str| -> u32 {
            out.lines()
                .find_map(|l| l.trim().strip_prefix("bg "))
                .and_then(|p| p.trim().parse().ok())
                .unwrap_or_else(|| panic!("no pid in {out}"))
        };
        let ps = |tail: &str| {
            let script = format!(
                "$p = Start-Process -PassThru -WindowStyle Hidden ping -ArgumentList '-n','60','127.0.0.1'; Write-Output ('bg ' + $p.Id); {tail}"
            );
            words(&[
                "powershell",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &script,
            ])
        };

        // the time limit stops the program it started in the background as well
        let t = Instant::now();
        let out = run(
            &root,
            &ps("Start-Sleep 60"),
            Duration::from_secs(8),
            &stop,
            "",
            false,
        );
        assert!(out.contains("(time limit)"), "{out}");
        assert!(t.elapsed() < Duration::from_secs(15), "{out}");
        assert!(!alive(pid_in(&out)), "background program survived: {out}");

        // and a command that ends on its own leaves nothing behind
        let t = Instant::now();
        let out = run(&root, &ps("exit 0"), TIMEOUT, &stop, "", false);
        assert!(out.contains("exit code 0"), "{out}");
        assert!(t.elapsed() < Duration::from_secs(15), "{out}");
        assert!(!alive(pid_in(&out)), "background program survived: {out}");
    }
}
