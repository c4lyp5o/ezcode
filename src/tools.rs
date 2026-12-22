use crate::git::{self, Base};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

const MAX_OUT: usize = 12_000;

#[derive(Default)]
pub struct ReadCache {
    seen: Mutex<HashMap<(String, u64), usize>>,
}

impl ReadCache {
    fn insert(&self, request: &Value, hash: u64, msg_idx: usize) -> bool {
        let Ok(mut seen) = self.seen.lock() else {
            return true;
        };
        let key = (request.to_string(), hash);
        if let std::collections::hash_map::Entry::Vacant(e) = seen.entry(key) {
            e.insert(msg_idx);
            true
        } else {
            false
        }
    }

    pub fn evict_messages(&self, indices: &[usize]) {
        if indices.is_empty() {
            return;
        }
        if let Ok(mut seen) = self.seen.lock() {
            seen.retain(|_, idx| !indices.contains(idx));
        }
    }

    pub fn clear(&self) {
        if let Ok(mut seen) = self.seen.lock() {
            seen.clear();
        }
    }
}

/// Tool definitions sent to the model. `run_command` is offered only when `run_commands`.
pub fn specs(run_commands: bool) -> Value {
    let f = |name: &str, desc: &str, props: Value, req: Value| {
        json!({"type":"function","function":{"name":name,"description":desc,
            "parameters":{"type":"object","properties":props,"required":req}}})
    };
    let mut all = json!([
        f(
            "read_file",
            "Read a file with line numbers. Returns 40 lines by default (150 max); use 1-based start/end to page, or ranges such as [[10,40],[200,230]] to read several parts at once. A path outside the repository (absolute or ~/...) asks the user first.",
            json!({"path":{"type":"string"},"start":{"type":"integer"},"end":{"type":"integer"},
                "ranges":{"type":"array","items":{"type":"array","items":{"type":"integer"}}}}),
            json!(["path"])
        ),
        f(
            "outline",
            "List a file's definitions (functions, types, classes; headings in Markdown) with line numbers. Use it to find what to read before read_file.",
            json!({"path":{"type":"string"}}),
            json!(["path"])
        ),
        f(
            "list_files",
            "List repository files (tracked and untracked, gitignore respected), optionally filtered by a substring and limited to a folder. A path outside the repository (absolute or ~/...) lists that folder, asking the user first.",
            json!({"contains":{"type":"string"},"path":{"type":"string"}}),
            json!([])
        ),
        f(
            "search",
            "Search file contents with git grep (regex). Returns path:line:text matches. A path outside the repository (absolute or ~/...) searches there, asking the user first.",
            json!({"pattern":{"type":"string"},"path":{"type":"string"},"ignore_case":{"type":"boolean"}}),
            json!(["pattern"])
        ),
        f(
            "git_diff",
            "Show a unified diff. base: worktree (all changes vs HEAD, default), staged, unstaged, last_commit, branch (vs main/master merge-base). Untracked files are included in worktree, unstaged and branch.",
            json!({"base":{"type":"string","enum":["worktree","staged","unstaged","last_commit","branch"]},"path":{"type":"string"}}),
            json!([])
        ),
        f(
            "git_log",
            "Show recent commits (oneline), optionally for a path.",
            json!({"n":{"type":"integer"},"path":{"type":"string"}}),
            json!([])
        ),
        f(
            "git_show",
            "Show a commit (stat and patch), optionally limited to a path.",
            json!({"rev":{"type":"string"},"path":{"type":"string"}}),
            json!(["rev"])
        ),
    ]);
    if run_commands && let Some(list) = all.as_array_mut() {
        list.push(f(
            "run_command",
            "Run one program with plain args (no shell). User approves each run.",
            json!({"command":{"type":"string"}}),
            json!(["command"]),
        ));
        list.push(f(
            "check_edits",
            "Try @@@ EDIT blocks in a temporary copy of the repository and run one check command there (tests, build, linter). The user's files stay unchanged and nothing is kept: propose the same blocks in your answer. The user approves each run. Use it to confirm a fix before proposing it.",
            json!({"edits":{"type":"string","description":"@@@ EDIT <path> / existing lines / @@@ WITH / new lines / @@@ END blocks, exactly as in your answer"},
                "command":{"type":"string"}}),
            json!(["edits", "command"]),
        ));
        list.push(f(
            "read_command_output",
            "Read a saved command preview by ID without rerunning it. The latest 8 previews are available this turn.",
            json!({"id":{"type":"integer"}}),
            json!(["id"]),
        ));
    }
    all
}

fn trunc(mut s: String) -> String {
    if s.len() > MAX_OUT {
        let mut cut = MAX_OUT;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s.push_str("\n…[truncated]");
    }
    if s.trim().is_empty() {
        "(no output)".into()
    } else {
        s
    }
}

/// Resolve a repo-relative path, refusing anything that escapes the repository.
pub fn safe_path(root: &Path, p: &str) -> Result<PathBuf, String> {
    let trimmed = p.trim_start_matches("./").trim_start_matches(".\\");
    let full = root.join(trimmed);
    let canon = full
        .canonicalize()
        .map_err(|_| format!("no such path: {p}"))?;
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    if canon.starts_with(&root) {
        Ok(canon)
    } else {
        Err("path is outside the repository".into())
    }
}

/// Where a new file the AI proposes would go. The path must not exist yet, must stay
/// inside the repository (no `..`, absolute paths, or symlinked folders that leave it),
/// and must not be inside `.git`.
pub fn new_file_path(root: &Path, p: &str) -> Result<PathBuf, String> {
    use std::path::Component;
    let norm = p.replace('\\', "/");
    let rel = Path::new(norm.trim_start_matches("./"));
    let mut parts = vec![];
    for c in rel.components() {
        match c {
            Component::Normal(s) => parts.push(s),
            Component::CurDir => {}
            _ => return Err(format!("{p}: path is outside the repository")),
        }
    }
    if parts.is_empty() {
        return Err(format!("{p}: not a file path"));
    }
    if parts[0].eq_ignore_ascii_case(".git") {
        return Err(format!("{p}: ezcode does not write inside .git"));
    }
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let full: PathBuf = parts.iter().fold(root.clone(), |acc, s| acc.join(s));
    if full.symlink_metadata().is_ok() {
        return Err(format!("{p} already exists"));
    }
    let mut existing = full.parent().map(Path::to_path_buf);
    while let Some(dir) = existing {
        if dir.symlink_metadata().is_ok() {
            let canon = dir.canonicalize().map_err(|e| e.to_string())?;
            if !canon.starts_with(&root) || !canon.is_dir() {
                return Err(format!("{p}: path is outside the repository"));
            }
            return Ok(full);
        }
        existing = dir.parent().map(Path::to_path_buf);
    }
    Err(format!("{p}: path is outside the repository"))
}

fn rel(root: &Path, p: &Path) -> String {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let s = p.strip_prefix(&root).unwrap_or(p).to_string_lossy();
    s.replace('\\', "/")
}

fn run_git(root: &Path, args: &[&str]) -> String {
    match Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "core.quotepath=off", "--no-pager"])
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
    {
        Ok(o) => {
            let mut s = String::from_utf8_lossy(&o.stdout).into_owned();
            if !o.status.success() && s.is_empty() {
                s = String::from_utf8_lossy(&o.stderr).into_owned();
            }
            s
        }
        Err(e) => format!("git failed: {e}"),
    }
}

pub fn label(name: &str, args: &Value) -> String {
    let s = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("");
    match name {
        "read_file" => format!("read {}", s("path")),
        "outline" => format!("outline {}", s("path")),
        "list_files" => format!("list files {}", s("contains")),
        "search" => format!("search {}", s("pattern")),
        "git_diff" => format!("diff {} {}", s("base"), s("path")),
        "git_log" => format!("log {}", s("path")),
        "git_show" => format!("show {}", s("rev")),
        "read_command_output" => format!("read command output {}", args["id"]),
        "run_command" => format!("run {}", s("command")),
        "check_edits" => format!(
            "check {} edit(s): {}",
            crate::propose::parse(s("edits")).len(),
            s("command")
        ),
        _ => name.to_string(),
    }
}

/// Names that usually hold keys or passwords. Examples and templates are allowed.
pub fn looks_secret(path: &str) -> bool {
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_lowercase();
    if name.starts_with(".env") {
        return ![".env.example", ".env.sample", ".env.template"].contains(&name.as_str());
    }
    let exact = [
        ".npmrc",
        ".pypirc",
        ".netrc",
        "credentials.json",
        ".git-credentials",
    ];
    let keys = ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"];
    let ext = [".pem", ".key", ".p12", ".pfx", ".keystore", ".jks"];
    exact.contains(&name.as_str())
        || keys.contains(&name.as_str())
        || ext.iter().any(|e| name.ends_with(e))
}

/// Files listed at most when a folder outside the repository is not a git repository.
const WALK_MAX: usize = 5_000;

/// Files under `root`, relative to it, without following links or entering `.git`,
/// `node_modules` and build folders. For a folder outside the repository that git does
/// not track.
fn walk_files(root: &Path, max: usize) -> Vec<String> {
    const SKIP: &[&str] = &[
        ".git",
        "node_modules",
        "target",
        ".venv",
        "venv",
        "__pycache__",
    ];
    let mut out = vec![];
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let Ok(kind) = e.file_type() else { continue };
            let path = e.path();
            if kind.is_dir() {
                if !SKIP.contains(&e.file_name().to_string_lossy().as_ref()) {
                    stack.push(path);
                }
            } else if kind.is_file()
                && let Ok(r) = path.strip_prefix(root)
            {
                out.push(r.to_string_lossy().replace('\\', "/"));
                if out.len() >= max {
                    out.sort();
                    return out;
                }
            }
        }
    }
    out.sort();
    out
}

/// Files outside the repository that may hold a token even though their names are not
/// [`looks_secret`]: `auth.json`, `cookies`, `access_token`, `bridge.token`, databases.
/// The AI's own repository keeps the narrower rule, so `tokenizer.rs` still reads.
pub fn looks_private(path: &str) -> bool {
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_lowercase();
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name.as_str(), ""));
    const WORDS: &[&str] = &[
        "token",
        "tokens",
        "secret",
        "secrets",
        "credential",
        "credentials",
        "password",
        "passwords",
        "cookie",
        "cookies",
        "auth",
    ];
    const EXTS: &[&str] = &["token", "secret", "sqlite", "sqlite3", "db", "kdbx"];
    WORDS.iter().any(|w| {
        stem == *w
            || stem
                .strip_suffix(w)
                .is_some_and(|rest| rest.ends_with(['_', '-', '.']))
    }) || EXTS.contains(&ext)
}

/// Where the AI may read outside the repository, with the user's approval: inside the
/// home folder or the temp folder, never one of them itself.
pub fn read_bases() -> Vec<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|h| !h.is_empty())
        .map(PathBuf::from);
    home.into_iter()
        .chain([std::env::temp_dir()])
        .filter_map(|p| p.canonicalize().ok())
        .collect()
}

/// Folders the AI never reads, even with the user's approval, nor any folder that holds
/// one: keys, tokens, browser data and ezcode's own config (which holds the API key).
pub fn private_dirs() -> Vec<PathBuf> {
    const UNDER_HOME: &[&str] = &[
        ".ssh",
        ".gnupg",
        ".aws",
        ".azure",
        ".kube",
        ".docker",
        ".password-store",
        ".config/gcloud",
        ".config/gh",
        ".config/google-chrome",
        ".config/chromium",
        ".local/share/keyrings",
        ".mozilla",
        "Library/Keychains",
        "AppData",
    ];
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|h| !h.is_empty())
        .map(PathBuf::from);
    let mut out: Vec<PathBuf> = home
        .iter()
        .flat_map(|h| UNDER_HOME.iter().map(move |d| h.join(d)))
        .chain(crate::config::config_dirs())
        .collect();
    // compare as the folders really are, when they exist
    for p in &mut out {
        if let Ok(c) = p.canonicalize() {
            *p = c;
        }
    }
    out
}

/// The folder outside the repository that path `p` asks the AI to read: the git
/// repository that holds it, or the folder it is in, with the path relative to that
/// folder. `Ok(None)` for a path inside the repository, or one that does not exist (the
/// tool reports it). `Err` says why ezcode
/// never reads there: outside `bases`, one of `bases` itself, or in or above one of
/// `private`.
pub fn outside_folder(
    root: &Path,
    p: &str,
    bases: &[PathBuf],
    private: &[PathBuf],
) -> Result<Option<(PathBuf, String)>, String> {
    let expanded = match p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")) {
        Some(rest) => match bases.first() {
            Some(home) => home.join(rest),
            None => return Ok(None),
        },
        None if p == "~" => match bases.first() {
            Some(home) => home.clone(),
            None => return Ok(None),
        },
        None => root.join(p.trim_start_matches("./")),
    };
    let Ok(canon) = expanded.canonicalize() else {
        return Ok(None);
    };
    let repo = root.canonicalize().map_err(|e| e.to_string())?;
    if canon.starts_with(&repo) {
        return Ok(None);
    }
    let dir = if canon.is_dir() {
        canon.clone()
    } else {
        canon
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or(canon.clone())
    };
    let inside = |f: &Path| bases.iter().any(|b| f.starts_with(b) && f != b);
    // a base inside a private folder stays readable: on Windows the temp folder is in
    // AppData, which is private as a whole
    let in_exempt_base = |f: &Path| {
        bases
            .iter()
            .any(|b| f.starts_with(b) && f != b && private.iter().any(|d| b.starts_with(d)))
    };
    let private_hit = |f: &Path| {
        !in_exempt_base(f) && private.iter().any(|d| f.starts_with(d) || d.starts_with(f))
    };
    let top = git::git(&dir, &["rev-parse", "--show-toplevel"])
        .map(|t| PathBuf::from(t.trim()))
        .and_then(|t| t.canonicalize().ok());
    let folder = match top {
        Some(t) if inside(&t) && !private_hit(&t) => t,
        _ => dir,
    };
    if !inside(&folder) {
        return Err(
            "ezcode reads outside the repository only in folders inside your home folder or the temp folder, never those folders themselves"
                .into(),
        );
    }
    if private_hit(&folder) {
        return Err(
            "this folder holds or contains keys or credentials (such as ~/.ssh or ezcode's config), so ezcode never reads it"
                .into(),
        );
    }
    let inner = canon
        .strip_prefix(&folder)
        .map(|r| r.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    Ok(Some((folder, inner)))
}

/// A folder as the user knows it: `~/workspace/acme` rather than the full home path.
pub fn show_path(p: &Path) -> String {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|h| !h.is_empty())
        .and_then(|h| PathBuf::from(h).canonicalize().ok());
    match home.as_ref().and_then(|h| p.strip_prefix(h).ok()) {
        Some(rest) => format!("~/{}", rest.to_string_lossy().replace('\\', "/")),
        None => p.to_string_lossy().into_owned(),
    }
}

/// Read a repository text file for the AI: confined to the repository, and refused when
/// it is ignored, secret-looking or binary. Returns (repo-relative path, text). In a
/// folder outside the repository (`outside`), [`looks_private`] hides more.
fn open_text(
    root: &Path,
    path: &str,
    allow_secrets: bool,
    outside: bool,
) -> Result<(String, String), String> {
    let full = safe_path(root, path)?;
    let rel_path = rel(root, &full);
    if outside && looks_private(&rel_path) {
        return Err(format!("{rel_path} {HIDDEN}"));
    }
    if !allow_secrets && (looks_secret(&rel_path) || is_ignored(root, &rel_path)) {
        return Err(format!("{rel_path} {HIDDEN}"));
    }
    let bytes = std::fs::read(&full).map_err(|e| e.to_string())?;
    if bytes.contains(&0) {
        return Err("binary file".into());
    }
    Ok((rel_path, String::from_utf8_lossy(&bytes).into_owned()))
}

/// Definitions in a file, found with simple per-language line rules (no parser), as
/// (1-based line, trimmed text). Good enough to know where to read.
pub fn outline(path: &str, text: &str) -> Vec<(usize, String)> {
    let ext = path.rsplit('.').next().unwrap_or("").to_lowercase();
    let strip = |mut s: &str, words: &[&str]| {
        while let Some(w) = words.iter().find(|w| s.starts_with(**w)) {
            s = s[w.len()..].trim_start();
        }
        s.to_string()
    };
    let starts = |s: &str, words: &[&str]| words.iter().any(|w| s.starts_with(w));
    let is_def = |line: &str| -> bool {
        let t = line.trim_start();
        let top = line.len() == t.len();
        match ext.as_str() {
            "rs" => {
                let s = strip(
                    t,
                    &[
                        "pub(crate) ",
                        "pub(super) ",
                        "pub ",
                        "async ",
                        "unsafe ",
                        "const ",
                        "extern \"C\" ",
                    ],
                );
                starts(
                    &s,
                    &[
                        "fn ",
                        "struct ",
                        "enum ",
                        "trait ",
                        "impl ",
                        "impl<",
                        "mod ",
                        "type ",
                        "macro_rules!",
                    ],
                )
            }
            "py" => starts(t, &["def ", "async def ", "class "]),
            "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" => {
                let s = strip(
                    t,
                    &["export ", "default ", "declare ", "abstract ", "async "],
                );
                starts(
                    &s,
                    &[
                        "function ",
                        "function*",
                        "class ",
                        "interface ",
                        "type ",
                        "enum ",
                    ],
                ) || (starts(&s, &["const ", "let "])
                    && (s.contains("=>") || s.contains("= function")))
            }
            "go" => starts(t, &["func ", "type "]),
            "rb" => starts(t, &["def ", "class ", "module "]),
            "java" | "kt" | "kts" | "cs" | "swift" | "scala" => {
                let s = strip(
                    t,
                    &[
                        "public ",
                        "private ",
                        "protected ",
                        "internal ",
                        "static ",
                        "final ",
                        "abstract ",
                        "sealed ",
                        "open ",
                        "override ",
                        "data ",
                        "async ",
                        "suspend ",
                    ],
                );
                starts(
                    &s,
                    &[
                        "class ",
                        "interface ",
                        "enum ",
                        "struct ",
                        "record ",
                        "object ",
                        "fun ",
                        "func ",
                        "def ",
                    ],
                ) || (s.contains('(')
                    && s.trim_end().ends_with('{')
                    && !starts(
                        &s,
                        &[
                            "if ", "for ", "while ", "switch ", "catch ", "return ", "else",
                        ],
                    ))
            }
            "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" => {
                top && t.contains('(')
                    && !t.trim_end().ends_with(';')
                    && !starts(
                        t,
                        &[
                            "#", "//", "/*", "*", "return", "if", "for", "while", "switch", "else",
                            "}",
                        ],
                    )
                    || starts(
                        t,
                        &["struct ", "class ", "enum ", "typedef struct", "namespace "],
                    )
            }
            "md" | "markdown" => t.starts_with('#'),
            _ => false,
        }
    };
    text.lines()
        .enumerate()
        .filter(|(_, l)| is_def(l))
        .map(|(i, l)| (i + 1, l.trim().trim_end_matches('{').trim_end().to_string()))
        .collect()
}

fn is_ignored(root: &Path, rel: &str) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["check-ignore", "-q", "--no-index", "--", rel])
        .stdin(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Batch `git check-ignore --no-index` in a single process for many repo-relative paths.
fn ignored_set<'a>(
    root: &Path,
    paths: impl IntoIterator<Item = &'a str>,
) -> std::collections::HashSet<String> {
    use std::io::Write;
    let mut input = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for p in paths {
        if !p.is_empty() && seen.insert(p) {
            input.extend_from_slice(p.as_bytes());
            input.push(0);
        }
    }
    if input.is_empty() {
        return std::collections::HashSet::new();
    }
    let Ok(mut child) = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["check-ignore", "--no-index", "-z", "--stdin"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return std::collections::HashSet::new();
    };
    let mut stdin = child.stdin.take();
    let out = std::thread::scope(|s| {
        s.spawn(move || {
            if let Some(mut w) = stdin.take() {
                let _ = w.write_all(&input);
            }
        });
        child.wait_with_output()
    });
    let Ok(out) = out else {
        return std::collections::HashSet::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// True when `path` (or optional `old_path` on renames) must be withheld from the AI.
pub fn is_hidden_from_ai(
    root: &Path,
    path: &str,
    old_path: Option<&str>,
    allow_secrets: bool,
) -> bool {
    if allow_secrets {
        return false;
    }
    let norm = norm_rel_path(path);
    looks_secret(&norm)
        || old_path.is_some_and(|o| looks_secret(&norm_rel_path(o)))
        || is_ignored(root, &norm)
}

fn norm_rel_path(p: &str) -> String {
    let s = p.replace('\\', "/");
    s.trim_start_matches("./").to_string()
}

const HIDDEN: &str = "is ignored by git or looks like a secret, so ezcode does not send it to the AI \
(the user can allow it with ai_read_secrets = true)";

/// Replace the diff of every secret-looking or gitignored file with one line saying it is hidden.
fn redact_diff(root: Option<&Path>, raw: &str) -> String {
    let ignored = match root {
        Some(r) => {
            let mut candidates: Vec<&str> = Vec::new();
            for line in raw.lines() {
                if let Some(rest) = line.strip_prefix("diff --git ") {
                    let (old, new) = git::parse_diff_git_header(rest.trim_end());
                    candidates.push(old);
                    candidates.push(new);
                } else if let Some(rest) = line
                    .strip_prefix("diff --cc ")
                    .or_else(|| line.strip_prefix("diff --combined "))
                {
                    candidates.push(rest.trim_end());
                }
            }
            ignored_set(r, candidates)
        }
        None => std::collections::HashSet::new(),
    };
    let bad = |p: &str| looks_secret(p) || ignored.contains(p);
    let mut out = String::new();
    let mut hide = false;
    for line in raw.split_inclusive('\n') {
        if line.starts_with("commit ") && line[7..].trim().bytes().all(|b| b.is_ascii_hexdigit()) {
            hide = false;
        }
        if let Some(rest) = line.strip_prefix("diff --git ") {
            // check both sides: a rename such as `a/key.pem b/notes.txt` must stay hidden
            let trimmed = rest.trim_end();
            let (old, new) = git::parse_diff_git_header(trimmed);
            hide = bad(old) || bad(new);
            if hide {
                out.push_str(&format!("diff --git {trimmed}: {HIDDEN}\n"));
                continue;
            }
        }
        if let Some(rest) = line
            .strip_prefix("diff --cc ")
            .or_else(|| line.strip_prefix("diff --combined "))
        {
            let trimmed = rest.trim_end();
            hide = bad(trimmed);
            if hide {
                out.push_str(&format!("diff --cc {trimmed}: {HIDDEN}\n"));
                continue;
            }
        }
        if !hide {
            out.push_str(line);
        }
    }
    out
}

/// Run one AI tool. Unless `allow_secrets`, gitignored and secret-looking files are
/// refused, left out of search results, and hidden in diffs.
#[cfg(test)]
pub fn run_with(
    root: &Path,
    name: &str,
    args_json: &Value,
    default_base: &Base,
    allow_secrets: bool,
) -> String {
    run_with_cached(
        root,
        name,
        args_json,
        default_base,
        allow_secrets,
        &ReadCache::default(),
        0,
    )
}

pub fn run_with_cached(
    root: &Path,
    name: &str,
    args_json: &Value,
    default_base: &Base,
    allow_secrets: bool,
    reads: &ReadCache,
    msg_idx: usize,
) -> String {
    run_in(
        root,
        name,
        args_json,
        default_base,
        allow_secrets,
        reads,
        msg_idx,
        false,
    )
}

/// Run a read tool in a folder outside the repository the user let the AI read
/// ([`outside_folder`]): `folder` is its root, `args_json` holds paths relative to it.
/// Secret-looking and [`looks_private`] files stay hidden whatever `ai_read_secrets`
/// says, and nothing is remembered as already read, so a path cannot pass for one of the
/// repository's.
pub fn run_outside(folder: &Path, name: &str, args_json: &Value) -> String {
    run_in(
        folder,
        name,
        args_json,
        &Base::Worktree,
        false,
        &ReadCache::default(),
        0,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_in(
    root: &Path,
    name: &str,
    args_json: &Value,
    default_base: &Base,
    allow_secrets: bool,
    reads: &ReadCache,
    msg_idx: usize,
    outside: bool,
) -> String {
    let s = |k: &str| args_json.get(k).and_then(Value::as_str).map(str::to_string);
    let n = |k: &str| args_json.get(k).and_then(Value::as_u64);
    let out = (|| -> Result<String, String> {
        match name {
            "outline" => {
                let path = s("path").ok_or("missing path")?;
                let (rel_path, text) = open_text(root, &path, allow_secrets, outside)?;
                let found = outline(&rel_path, &text);
                if found.is_empty() {
                    return Ok(format!(
                        "{rel_path}: no definitions found; use search or read_file"
                    ));
                }
                let total = found.len();
                let mut out = format!("{rel_path} outline ({} lines)\n", text.lines().count());
                for (n, l) in found.into_iter().take(300) {
                    out.push_str(&format!("{n:>5}| {l}\n"));
                }
                if total > 300 {
                    out.push_str(&format!("…{} more definitions\n", total - 300));
                }
                Ok(out)
            }
            "read_file" => {
                let path = s("path").ok_or("missing path")?;
                let (rel_path, text) = open_text(root, &path, allow_secrets, outside)?;
                let lines: Vec<&str> = text.lines().collect();
                if let Some(rs) = args_json.get("ranges").and_then(Value::as_array) {
                    let request = json!({"path": rel_path, "ranges": rs});
                    if !reads.insert(&request, crate::config::fnv64(text.as_bytes()), msg_idx) {
                        return Ok(format!(
                            "already in context: {rel_path} requested ranges (unchanged)"
                        ));
                    }
                    let mut out = format!("{rel_path} ({} lines)\n", lines.len());
                    let mut budget = 150usize;
                    for r in rs {
                        let a = r.get(0).and_then(Value::as_u64).unwrap_or(1).max(1) as usize;
                        let b = r.get(1).and_then(Value::as_u64).map_or(a, |b| b as usize);
                        let b = b
                            .min(lines.len())
                            .min(a.saturating_add(budget.saturating_sub(1)));
                        if budget == 0 || a > b {
                            continue;
                        }
                        out.push_str(&format!("--- lines {a}-{b}\n"));
                        for (i, l) in lines.iter().enumerate().take(b).skip(a - 1) {
                            out.push_str(&format!("{:>5}| {l}\n", i + 1));
                        }
                        budget -= b + 1 - a;
                    }
                    if budget == 0 {
                        out.push_str("…150-line limit reached; ask for fewer or smaller ranges\n");
                    }
                    return Ok(out);
                }
                let start = n("start").unwrap_or(1).max(1) as usize;
                let mut end = (n("end")
                    .map(|e| e as usize)
                    .unwrap_or(start.saturating_add(39)))
                .min(start.saturating_add(149))
                .min(lines.len());
                let request = json!({"path": rel_path, "start": start, "end": end});
                let take = end.checked_sub(start).map_or(0, |n| n + 1);
                let window = lines
                    .iter()
                    .skip(start - 1)
                    .take(take)
                    .copied()
                    .collect::<Vec<_>>()
                    .join("\n");
                if !reads.insert(&request, crate::config::fnv64(window.as_bytes()), msg_idx) {
                    return Ok(format!(
                        "already in context: {rel_path} lines {start}-{end} (unchanged)"
                    ));
                }
                let mut out = format!("{rel_path} ({} lines)\n", lines.len());
                for (i, l) in lines.iter().enumerate().take(end).skip(start - 1) {
                    // Reserve space for the continuation. A single long line must
                    // still advance the page, even when only its prefix fits.
                    let room = MAX_OUT.saturating_sub(out.len() + 100);
                    if l.len() > room && i + 1 > start {
                        end = i;
                        break;
                    }
                    if l.len() > room {
                        let mut cut = room;
                        while !l.is_char_boundary(cut) {
                            cut -= 1;
                        }
                        out.push_str(&format!("{:>5}| {}…[line truncated]\n", i + 1, &l[..cut]));
                        end = i + 1;
                        break;
                    }
                    out.push_str(&format!("{:>5}| {l}\n", i + 1));
                }
                if end < lines.len() {
                    out.push_str(&format!(
                        "…{} more lines; call again with start={}\n",
                        lines.len() - end,
                        end + 1
                    ));
                }
                Ok(out)
            }
            "list_files" => {
                let needle = s("contains").unwrap_or_default().to_lowercase();
                let mut all = git::all_files(root);
                if outside && all.is_empty() {
                    all = walk_files(root, WALK_MAX);
                }
                let under = s("path")
                    .filter(|p| !p.is_empty() && p != ".")
                    .map(|p| format!("{}/", p.trim_end_matches('/')));
                let files: Vec<String> = all
                    .into_iter()
                    .filter(|p| p.to_lowercase().contains(&needle))
                    .filter(|p| under.as_ref().is_none_or(|u| p.starts_with(u.as_str())))
                    .filter(|p| !outside || (!looks_secret(p) && !looks_private(p)))
                    .collect();
                let total = files.len();
                let mut out = files.into_iter().take(300).collect::<Vec<_>>().join("\n");
                if total > 300 {
                    out.push_str(&format!("\n…{} more, narrow with `contains`", total - 300));
                }
                Ok(out)
            }
            "search" => {
                let pat = s("pattern").ok_or("missing pattern")?;
                if pat.is_empty() {
                    return Err("empty pattern".into());
                }
                let mut gargs = vec!["grep"];
                // a folder outside the repository may not be a git repository
                if outside && !root.join(".git").exists() {
                    gargs.push("--no-index");
                }
                gargs.extend(["-z", "-n", "-I", "--no-color", "-E", "--max-count", "20"]);
                if args_get_bool(args_json, "ignore_case") {
                    gargs.push("-i");
                }
                gargs.extend(["-e", &pat]);
                let p;
                if let Some(path) = s("path") {
                    p = safe_path(root, &path).map(|f| rel(root, &f))?;
                    gargs.extend(["--", &p]);
                }
                let out = run_git(root, &gargs);
                let parsed: Vec<(&str, &str, &str)> = out
                    .lines()
                    .filter_map(|raw_line| {
                        let mut parts = raw_line.splitn(3, '\0');
                        Some((parts.next()?, parts.next()?, parts.next()?))
                    })
                    .collect();
                let ignored = if allow_secrets {
                    std::collections::HashSet::new()
                } else {
                    ignored_set(root, parsed.iter().map(|(f, _, _)| *f))
                };
                let hits: Vec<String> = parsed
                    .into_iter()
                    .filter(|(file, _, _)| {
                        (!outside || !looks_private(file))
                            && (allow_secrets || (!looks_secret(file) && !ignored.contains(*file)))
                    })
                    .map(|(file, lno, body)| format!("{file}:{lno}:{body}"))
                    .collect();
                let mut shown = hits
                    .iter()
                    .take(120)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n");
                if hits.len() > 120 {
                    shown.push_str(&format!(
                        "\n…{} more matches, narrow the pattern or add a path",
                        hits.len() - 120
                    ));
                }
                Ok(shown)
            }
            "git_diff" => {
                let base = match s("base").as_deref() {
                    Some("staged") => Base::Staged,
                    Some("unstaged") => Base::Unstaged,
                    Some("last_commit") => Base::LastCommit,
                    Some("branch") => Base::Branch,
                    Some("worktree") => Base::Worktree,
                    _ => default_base.clone(),
                };
                let mut raw = git::raw_diff(root, &base);
                if base.has_untracked() {
                    let want = s("path").map(|p| norm_rel_path(&p));
                    for up in git::untracked(root) {
                        if want.as_deref().is_some_and(|w| w != up) {
                            continue;
                        }
                        if let Some(sec) = untracked_diff_section(root, &up) {
                            raw.push_str(&sec);
                        }
                    }
                }
                let out = match s("path") {
                    Some(p) => filter_diff(&raw, &p),
                    None => raw,
                };
                Ok(if allow_secrets {
                    out
                } else {
                    redact_diff(Some(root), &out)
                })
            }
            "git_log" => {
                let count = n("n").unwrap_or(15).min(50).to_string();
                let mut a = vec!["log", "--oneline", "--decorate", "-n", &count];
                let norm;
                if let Some(p) = s("path") {
                    norm = norm_rel_path(&p);
                    if !allow_secrets && (looks_secret(&norm) || is_ignored(root, &norm)) {
                        return Err(format!("{norm} {HIDDEN}"));
                    }
                    a.extend(["--", &norm]);
                }
                Ok(run_git(root, &a))
            }
            "git_show" => {
                let rev = s("rev").ok_or("missing rev")?;
                if rev.starts_with('-') {
                    return Err("invalid rev".into());
                }
                let mut a = vec!["show", "--stat", "--patch", &rev];
                let norm;
                if let Some(p) = s("path") {
                    norm = norm_rel_path(&p);
                    if !allow_secrets && (looks_secret(&norm) || is_ignored(root, &norm)) {
                        return Err(format!("{norm} {HIDDEN}"));
                    }
                    a.extend(["--", &norm]);
                }
                let out = run_git(root, &a);
                Ok(if allow_secrets {
                    out
                } else {
                    redact_diff(Some(root), &out)
                })
            }
            _ => Err(format!("unknown tool {name}")),
        }
    })();
    trunc(out.unwrap_or_else(|e| format!("error: {e}")))
}

fn args_get_bool(a: &Value, k: &str) -> bool {
    a.get(k).and_then(Value::as_bool).unwrap_or(false)
}

fn untracked_diff_section(root: &Path, rel_path: &str) -> Option<String> {
    let full = root.join(rel_path);
    let meta = std::fs::metadata(&full).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut s = format!("diff --git a/{rel_path} b/{rel_path}\nnew file mode 100644\n");
    if meta.len() > 1_000_000 {
        s.push_str(&format!("Binary files /dev/null and b/{rel_path} differ\n"));
        return Some(s);
    }
    let bytes = std::fs::read(&full).ok()?;
    if bytes.contains(&0) {
        s.push_str(&format!("Binary files /dev/null and b/{rel_path} differ\n"));
        return Some(s);
    }
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    s.push_str(&format!("--- /dev/null\n+++ b/{rel_path}\n"));
    if !lines.is_empty() {
        s.push_str(&format!("@@ -0,0 +1,{} @@\n", lines.len()));
        for l in lines {
            s.push('+');
            s.push_str(l.trim_end_matches('\r'));
            s.push('\n');
        }
    }
    Some(s)
}

fn filter_diff(raw: &str, path: &str) -> String {
    let want = norm_rel_path(path);
    let mut out = String::new();
    for sec in git::diff_sections(raw) {
        if sec.new_path == want || sec.old_path == want {
            out.push_str(sec.raw);
        }
    }
    if out.is_empty() {
        format!("no diff for {want} in this base")
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_init(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success();
        assert!(ok);
    }

    #[test]
    fn outside_reads_stay_in_allowed_folders_and_out_of_private_ones() {
        let t = std::env::temp_dir().join(format!("ezcode-outside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let home = t.join("home");
        let repo = home.join("work/repo");
        let other = home.join("work/other");
        git_init(&repo);
        git_init(&other);
        for (path, text) in [
            (repo.join("main.rs"), "fn main() {}"),
            (other.join("sub/file.rs"), "fn other() {}"),
            (home.join("notes/a.md"), "# notes"),
            (home.join(".ssh/id_test"), "key"),
            (home.join(".config/ezcode/config"), "api_key = x"),
            (home.join(".config/tool.toml"), "x = 1"),
            (home.join("top.txt"), "in the home folder itself"),
            (t.join("elsewhere/f.txt"), "outside home"),
        ] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let c = |p: PathBuf| p.canonicalize().unwrap();
        let bases = vec![c(home.clone())];
        let private = vec![c(home.join(".ssh")), c(home.join(".config/ezcode"))];
        let at = |p: &str| outside_folder(&repo, p, &bases, &private);

        assert_eq!(at("main.rs"), Ok(None), "inside the repository");
        assert_eq!(at("missing.rs"), Ok(None), "the tool reports it");
        let file = other.join("sub/file.rs");
        assert_eq!(
            at(&file.to_string_lossy()),
            Ok(Some((c(other.clone()), "sub/file.rs".into()))),
            "the git repository that holds it"
        );
        assert_eq!(
            at("../other/sub"),
            Ok(Some((c(other.clone()), "sub".into())))
        );
        assert_eq!(
            at("~/notes/a.md"),
            Ok(Some((c(home.join("notes")), "a.md".into()))),
            "a folder git does not track"
        );
        for refused in [
            "~/.ssh/id_test",
            "~/.config/ezcode/config",
            "~/.config/tool.toml",
            "~/top.txt",
            "~",
        ] {
            assert!(at(refused).is_err(), "{refused}");
        }
        let elsewhere = t.join("elsewhere/f.txt");
        assert!(
            at(&elsewhere.to_string_lossy()).is_err(),
            "outside the home folder"
        );
        // a base inside a private folder, like the temp folder in AppData on Windows,
        // stays readable, and the rest of that private folder does not
        for (path, text) in [
            (home.join("AppData/Local/Temp/scratch/s.md"), "scratch"),
            (home.join("AppData/Roaming/app/token.json"), "{}"),
        ] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let bases = vec![c(home.clone()), c(home.join("AppData/Local/Temp"))];
        let private = vec![c(home.join("AppData"))];
        let at = |p: &str| outside_folder(&repo, p, &bases, &private);
        assert_eq!(
            at("~/AppData/Local/Temp/scratch/s.md"),
            Ok(Some((
                c(home.join("AppData/Local/Temp/scratch")),
                "s.md".into()
            )))
        );
        assert!(at("~/AppData/Roaming/app/token.json").is_err());
        assert!(at("~/AppData/Local/Temp").is_err(), "the base itself");
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn outside_folders_hide_files_that_may_hold_tokens() {
        for yes in [
            "auth.json",
            "cookies",
            "access_token",
            "agy-bridge.token",
            "ezllm.sqlite",
            "data.db",
            "my-secrets.yaml",
            "credentials",
            "vault.kdbx",
        ] {
            assert!(looks_private(yes), "{yes}");
        }
        for no in [
            "tokenizer.rs",
            "token_count.go",
            "auth_test.go",
            "README.md",
            "authority.rs",
        ] {
            assert!(!looks_private(no), "{no}");
        }

        let t = std::env::temp_dir().join(format!("ezcode-outside-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("skills/ez")).unwrap();
        for (name, text) in [
            ("skills/ez/SKILL.md", "use the ez house style"),
            ("skills/ez/auth.json", "{\"token\": \"ez house style\"}"),
            ("skills/ez/tokenizer.rs", "// ez house style"),
            (".env", "KEY=ez house style"),
        ] {
            std::fs::write(t.join(name), text).unwrap();
        }
        let root = t.canonicalize().unwrap();
        let list = run_outside(&root, "list_files", &json!({}));
        assert!(
            list.contains("skills/ez/SKILL.md") && list.contains("tokenizer.rs"),
            "{list}"
        );
        assert!(
            !list.contains("auth.json") && !list.contains(".env"),
            "{list}"
        );
        let found = run_outside(&root, "search", &json!({"pattern": "house style"}));
        assert!(
            found.contains("SKILL.md:1:") && found.contains("tokenizer.rs"),
            "{found}"
        );
        assert!(
            !found.contains("auth.json") && !found.contains(".env"),
            "{found}"
        );
        let read = run_outside(&root, "read_file", &json!({"path": "skills/ez/auth.json"}));
        assert!(read.contains(HIDDEN), "{read}");
        let read = run_outside(&root, "read_file", &json!({"path": "skills/ez/SKILL.md"}));
        assert!(read.contains("use the ez house style"), "{read}");
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn default_read_pages_preserve_continuation_and_explicit_ranges() {
        let root = std::env::current_dir().unwrap();
        for (end, next) in [(None, 41), (Some(150), 151)] {
            let out = run_with(
                &root,
                "read_file",
                &json!({"path":"src/tools.rs","end":end}),
                &Base::Worktree,
                false,
            );
            assert!(out.contains(&format!("call again with start={next}")));
        }
    }

    #[test]
    fn read_cache_deduplicates_unchanged_pages_and_notices_changes() {
        let root = std::env::temp_dir().join(format!("ezcode-read-cache-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("lines.txt"), "one\ntwo\nthree\n").unwrap();
        let args = json!({"path":"lines.txt","start":1,"end":2});
        let cache = ReadCache::default();
        let first = run_with_cached(&root, "read_file", &args, &Base::Worktree, true, &cache, 3);
        let second = run_with_cached(&root, "read_file", &args, &Base::Worktree, true, &cache, 4);
        assert!(first.contains("one") && !first.contains("three"));
        assert_eq!(
            second,
            "already in context: lines.txt lines 1-2 (unchanged)"
        );

        // Evicting an unrelated message keeps slot 3 cached; evicting slot 3 lets it re-read.
        cache.evict_messages(&[99]);
        assert_eq!(
            run_with_cached(&root, "read_file", &args, &Base::Worktree, true, &cache, 5),
            "already in context: lines.txt lines 1-2 (unchanged)"
        );
        cache.evict_messages(&[3]);
        assert!(
            run_with_cached(&root, "read_file", &args, &Base::Worktree, true, &cache, 6)
                .contains("one")
        );

        std::fs::write(root.join("lines.txt"), "ONE\ntwo\nthree\n").unwrap();
        let changed = run_with_cached(&root, "read_file", &args, &Base::Worktree, true, &cache, 7);
        assert!(changed.contains("ONE"));

        let ranges = json!({"path":"lines.txt","ranges":[[1,1],[3,3]]});
        assert!(
            !run_with_cached(
                &root,
                "read_file",
                &ranges,
                &Base::Worktree,
                true,
                &cache,
                8,
            )
            .starts_with("already in context")
        );
        assert_eq!(
            run_with_cached(
                &root,
                "read_file",
                &ranges,
                &Base::Worktree,
                true,
                &cache,
                9,
            ),
            "already in context: lines.txt requested ranges (unchanged)"
        );
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn command_tool_schema_stays_fixed_for_the_whole_run() {
        let first = specs(true);
        let second = specs(true);
        assert_eq!(first, second);
        let names: Vec<&str> = first
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["function"]["name"].as_str())
            .collect();
        assert!(names.contains(&"run_command") && names.contains(&"read_command_output"));
        assert!(
            specs(false).to_string().contains("read_file")
                && !specs(false).to_string().contains("read_command_output")
        );
    }

    #[test]
    fn read_file_is_confined_to_repo() {
        let root = std::env::current_dir().unwrap();
        let ok = run_with(
            &root,
            "read_file",
            &json!({"path": "Cargo.toml", "end": 2}),
            &Base::Worktree,
            false,
        );
        assert!(ok.contains("[package]"), "{ok}");
        let bad = run_with(
            &root,
            "read_file",
            &json!({"path": "../../etc/passwd"}),
            &Base::Worktree,
            false,
        );
        assert!(bad.starts_with("error"), "{bad}");
        let bad = run_with(
            &root,
            "git_show",
            &json!({"rev": "--output=x"}),
            &Base::Worktree,
            false,
        );
        assert!(bad.starts_with("error"), "{bad}");
    }

    #[test]
    fn new_files_stay_inside_the_repo() {
        let root = std::env::current_dir().unwrap();
        assert!(new_file_path(&root, "scripts/not-there-yet/e2e.sh").is_ok());
        assert!(new_file_path(&root, "./src/brand_new.rs").is_ok());
        for bad in [
            "Cargo.toml",
            "../outside.sh",
            "src/../../outside.sh",
            "/tmp/x.sh",
            ".git/hooks/pre-commit",
            ".GIT/config",
            "",
        ] {
            assert!(new_file_path(&root, bad).is_err(), "{bad} must be refused");
        }
    }

    #[test]
    fn filter_diff_keeps_only_requested_file() {
        let raw = "diff --git a/a.rs b/a.rs\n+a\ndiff --git a/b.rs b/b.rs\n+b\n";
        assert_eq!(filter_diff(raw, "./b.rs"), "diff --git a/b.rs b/b.rs\n+b\n");
        assert!(filter_diff(raw, "c.rs").starts_with("no diff for c.rs"));
    }

    #[test]
    fn search_path_is_confined_and_unknown_tools_error() {
        let root = std::env::current_dir().unwrap();
        let bad = run_with(
            &root,
            "search",
            &json!({"pattern": "x", "path": ".."}),
            &Base::Worktree,
            false,
        );
        assert!(bad.starts_with("error"), "{bad}");
        let bad = run_with(&root, "rm_rf", &json!({}), &Base::Worktree, false);
        assert!(bad.starts_with("error: unknown tool"), "{bad}");
        let missing = run_with(&root, "read_file", &json!({}), &Base::Worktree, false);
        assert_eq!(missing, "error: missing path");
    }

    #[test]
    fn trunc_caps_output_and_marks_empty() {
        assert_eq!(trunc("  \n".into()), "(no output)");
        let long = trunc("x".repeat(MAX_OUT + 10));
        assert!(long.ends_with("…[truncated]"));
        assert!(long.len() < MAX_OUT + 20);
    }

    #[test]
    fn secrets_and_ignored_files_stay_away_from_the_ai() {
        for p in [
            ".env",
            "app/.env.local",
            "certs/server.pem",
            "id_ed25519",
            ".npmrc",
            "x.KEY",
        ] {
            assert!(looks_secret(p), "{p}");
        }
        for p in [
            ".env.example",
            "src/env.rs",
            "id_ed25519.pub",
            "keys.md",
            "README.md",
        ] {
            assert!(!looks_secret(p), "{p}");
        }

        let d = std::env::temp_dir().join(format!("ezcode-sec-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let git = |args: &[&str]| {
            Command::new("git")
                .arg("-C")
                .arg(&d)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .output()
                .unwrap()
        };
        git(&["init", "-q"]);
        std::fs::write(d.join(".gitignore"), "local.txt\n").unwrap();
        std::fs::write(d.join(".env"), "TOKEN=SECRET123\n").unwrap();
        std::fs::write(d.join(".env.example"), "TOKEN=\n").unwrap();
        std::fs::write(d.join("local.txt"), "mine\n").unwrap();
        std::fs::write(d.join("a.rs"), "// uses TOKEN\n").unwrap();
        git(&["add", ".gitignore", ".env", ".env.example", "a.rs"]);
        git(&["commit", "-qm", "init"]);
        std::fs::write(d.join(".env"), "TOKEN=SECRET456\n").unwrap();

        let read = |p: &str, allow: bool| {
            run_with(&d, "read_file", &json!({"path": p}), &Base::Worktree, allow)
        };
        assert!(
            read(".env", false).contains("does not send it"),
            "{}",
            read(".env", false)
        );
        assert!(read("local.txt", false).contains("ignored by git"));
        assert!(read(".env.example", false).contains("TOKEN="));
        assert!(read("a.rs", false).contains("uses TOKEN"));
        assert!(
            read(".env", true).contains("SECRET456"),
            "the switch allows it"
        );

        let found = run_with(
            &d,
            "search",
            &json!({"pattern": "TOKEN"}),
            &Base::Worktree,
            false,
        );
        assert!(
            found.contains("a.rs") && !found.contains("SECRET"),
            "{found}"
        );
        let diff = run_with(&d, "git_diff", &json!({}), &Base::Worktree, false);
        assert!(diff.contains(".env") && !diff.contains("SECRET"), "{diff}");
        let show = run_with(
            &d,
            "git_show",
            &json!({"rev": "HEAD"}),
            &Base::Worktree,
            false,
        );
        assert!(
            show.contains("a.rs") && !show.contains("SECRET123"),
            "{show}"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn renamed_secrets_stay_hidden_and_search_says_when_cut() {
        let raw = "diff --git a/certs/server.pem b/notes.txt\nsimilarity index 90%\nrename from certs/server.pem\nrename to notes.txt\n@@ -1 +1 @@\n-KEY1\n+KEY2\ndiff --git a/a.rs b/a.rs\n+ok\n";
        let out = redact_diff(None, raw);
        assert!(!out.contains("KEY") && out.contains("+ok"), "{out}");

        // merge commits (`diff --cc`) and multi-commit `git show` reset cleanly across commits
        let multi = "commit 0123456789abcdef\nAuthor: a\n\ndiff --cc .env\n--- a/.env\n+++ b/.env\n+SECRET_MERGE\ncommit fedcba9876543210\nAuthor: b\n\ndiff --git a/src/lib.rs b/src/lib.rs\n+visible\n";
        let out = redact_diff(None, multi);
        assert!(
            !out.contains("SECRET_MERGE") && out.contains("Author: b") && out.contains("+visible"),
            "{out}"
        );

        let d = std::env::temp_dir().join(format!("ezcode-cut-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Command::new("git")
            .arg("-C")
            .arg(&d)
            .args(["init", "-q"])
            .output()
            .unwrap();
        let many: String = (0..20).map(|i| format!("hit {i}\n")).collect();
        for f in 0..7 {
            std::fs::write(d.join(format!("f{f}.txt")), &many).unwrap();
        }
        Command::new("git")
            .arg("-C")
            .arg(&d)
            .args(["add", "."])
            .output()
            .unwrap();
        let found = run_with(
            &d,
            "search",
            &json!({"pattern": "hit"}),
            &Base::Worktree,
            false,
        );
        assert_eq!(found.lines().filter(|l| l.starts_with('f')).count(), 120);
        assert!(
            found.ends_with("…20 more matches, narrow the pattern or add a path"),
            "{found}"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn outline_finds_definitions_per_language() {
        let rs = "use x;\npub struct App {\n    a: u8,\n}\nimpl App {\n    pub(crate) fn new() -> Self {\n        let f = 1;\n    }\n}\nasync fn go() {}\n";
        let lines: Vec<usize> = outline("src/a.rs", rs)
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert_eq!(lines, vec![2, 5, 6, 10]);
        let py =
            "import os\nclass A:\n    def run(self):\n        x = 1\nasync def main():\n    pass\n";
        assert_eq!(outline("a.py", py).len(), 3);
        let ts = "export default function App() {\nconst add = (a, b) => a + b;\nlet n = 1;\nexport interface P {}\n";
        assert_eq!(outline("a.ts", ts).len(), 3);
        let md = "# Title\ntext\n## Part\n";
        assert_eq!(
            outline("README.md", md),
            vec![(1, "# Title".into()), (3, "## Part".into())]
        );
        assert!(outline("data.csv", "a,b\n").is_empty());
    }

    #[test]
    fn outline_tool_and_read_ranges() {
        let root = std::env::current_dir().unwrap();
        let o = run_with(
            &root,
            "outline",
            &json!({"path": "src/tools.rs"}),
            &Base::Worktree,
            false,
        );
        assert!(
            o.contains("pub fn outline(") && o.contains("fn open_text("),
            "{o}"
        );
        let r = run_with(
            &root,
            "read_file",
            &json!({"path": "Cargo.toml", "ranges": [[1, 2], [5, 5]]}),
            &Base::Worktree,
            false,
        );
        assert!(
            r.contains("--- lines 1-2") && r.contains("--- lines 5-5"),
            "{r}"
        );
        assert!(
            r.contains("    1| [package]") && !r.contains("    3| "),
            "{r}"
        );
        let bad = run_with(
            &root,
            "outline",
            &json!({"path": "../x"}),
            &Base::Worktree,
            false,
        );
        assert!(bad.starts_with("error"), "{bad}");
    }

    #[test]
    fn git_diff_includes_untracked_files_and_redacts_untracked_secrets() {
        let d = std::env::temp_dir().join(format!("ezcode-tools-untracked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let git_ok = |args: &[&str]| {
            let s = Command::new("git")
                .arg("-C")
                .arg(&d)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output()
                .unwrap();
            assert!(s.status.success(), "{args:?}");
        };
        git_ok(&["init", "-q"]);
        std::fs::write(d.join(".gitignore"), "ignored.log\n").unwrap();
        std::fs::write(d.join("tracked.rs"), "fn a() {}\n").unwrap();
        git_ok(&["add", ".gitignore", "tracked.rs"]);
        git_ok(&["commit", "-qm", "init"]);

        std::fs::write(d.join("agent_new.rs"), "pub fn new_api() {\n    42\n}\n").unwrap();
        std::fs::write(d.join(".env"), "API_SECRET=hunter2\n").unwrap();
        std::fs::write(d.join("ignored.log"), "noise\n").unwrap();

        let out = run_with(&d, "git_diff", &json!({}), &Base::Worktree, false);
        assert!(
            out.contains("diff --git a/agent_new.rs b/agent_new.rs")
                && out.contains("@@ -0,0 +1,3 @@")
                && out.contains("+pub fn new_api() {"),
            "{out}"
        );
        assert!(
            !out.contains("hunter2")
                && out.contains("a/.env b/.env: is ignored by git or looks like a secret"),
            "{out}"
        );
        assert!(!out.contains("ignored.log"), "{out}");

        let only_new = run_with(
            &d,
            "git_diff",
            &json!({"path": "agent_new.rs"}),
            &Base::Unstaged,
            false,
        );
        assert!(only_new.contains("+    42"), "{only_new}");

        let staged = run_with(
            &d,
            "git_diff",
            &json!({"base": "staged"}),
            &Base::Worktree,
            false,
        );
        assert!(!staged.contains("agent_new.rs"), "{staged}");

        let _ = std::fs::remove_dir_all(&d);
    }
}
