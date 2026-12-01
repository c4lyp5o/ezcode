use crate::git::{self, Base};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

const MAX_OUT: usize = 24_000;

pub fn specs() -> Value {
    let f = |name: &str, desc: &str, props: Value, req: Value| {
        json!({"type":"function","function":{"name":name,"description":desc,
            "parameters":{"type":"object","properties":props,"required":req}}})
    };
    json!([
        f(
            "read_file",
            "Read a file from the repository with line numbers. Returns at most 400 lines; use start/end to page, or ranges to read several parts at once.",
            json!({"path":{"type":"string"},"start":{"type":"integer","description":"1-based first line"},"end":{"type":"integer","description":"1-based last line"},
                "ranges":{"type":"array","description":"several [start, end] line ranges, e.g. [[10,40],[200,230]]","items":{"type":"array","items":{"type":"integer"}}}}),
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
            "List repository files (tracked and untracked, gitignore respected), optionally filtered by a substring.",
            json!({"contains":{"type":"string"}}),
            json!([])
        ),
        f(
            "search",
            "Search file contents with git grep (regex). Returns path:line:text matches.",
            json!({"pattern":{"type":"string"},"path":{"type":"string","description":"optional path/dir to limit the search"},"ignore_case":{"type":"boolean"}}),
            json!(["pattern"])
        ),
        f(
            "git_diff",
            "Show a unified diff. base: worktree (all changes vs HEAD, default), staged, unstaged, last_commit, branch (vs main/master merge-base). Untracked files are not included; read them with read_file.",
            json!({"base":{"type":"string","enum":["worktree","staged","unstaged","last_commit","branch"]},"path":{"type":"string","description":"only this file"}}),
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
    ])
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

/// Read a repository text file for the AI: confined to the repository, and refused when
/// it is ignored, secret-looking or binary. Returns (repo-relative path, text).
fn open_text(root: &Path, path: &str, allow_secrets: bool) -> Result<(String, String), String> {
    let full = safe_path(root, path)?;
    let rel_path = rel(root, &full);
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

const HIDDEN: &str = "is ignored by git or looks like a secret, so ezcode does not send it to the AI \
(the user can allow it with ai_read_secrets = true)";

/// Replace the diff of every secret-looking file with one line saying it is hidden.
fn redact_diff(raw: &str) -> String {
    let mut out = String::new();
    let mut hide = false;
    for line in raw.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            // check both sides: a rename such as `a/key.pem b/notes.txt` must stay hidden
            let both = rest.trim_end();
            let (old, new) = both.rsplit_once(" b/").unwrap_or((both, both));
            hide = looks_secret(old.trim_start_matches("a/")) || looks_secret(new);
            if hide {
                out.push_str(&format!("diff --git {}: {HIDDEN}\n", rest.trim_end()));
            }
        }
        if !hide {
            out.push_str(line);
        }
    }
    out
}

#[cfg(test)]
pub fn run(root: &Path, name: &str, args_json: &Value, default_base: &Base) -> String {
    run_with(root, name, args_json, default_base, false)
}

/// Run one AI tool. Unless `allow_secrets`, gitignored and secret-looking files are
/// refused, left out of search results, and hidden in diffs.
pub fn run_with(
    root: &Path,
    name: &str,
    args_json: &Value,
    default_base: &Base,
    allow_secrets: bool,
) -> String {
    let s = |k: &str| args_json.get(k).and_then(Value::as_str).map(str::to_string);
    let n = |k: &str| args_json.get(k).and_then(Value::as_u64);
    let out = (|| -> Result<String, String> {
        match name {
            "outline" => {
                let path = s("path").ok_or("missing path")?;
                let (rel_path, text) = open_text(root, &path, allow_secrets)?;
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
                let (rel_path, text) = open_text(root, &path, allow_secrets)?;
                let lines: Vec<&str> = text.lines().collect();
                if let Some(rs) = args_json.get("ranges").and_then(Value::as_array) {
                    let mut out = format!("{rel_path} ({} lines)\n", lines.len());
                    let mut budget = 400usize;
                    for r in rs {
                        let a = r.get(0).and_then(Value::as_u64).unwrap_or(1).max(1) as usize;
                        let b = r.get(1).and_then(Value::as_u64).map_or(a, |b| b as usize);
                        let b = b.min(lines.len()).min(a + budget.saturating_sub(1));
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
                        out.push_str("…400-line limit reached; ask for fewer or smaller ranges\n");
                    }
                    return Ok(out);
                }
                let start = n("start").unwrap_or(1).max(1) as usize;
                let end = (n("end").map(|e| e as usize).unwrap_or(start + 399))
                    .min(start + 399)
                    .min(lines.len());
                let mut out = format!("{rel_path} ({} lines)\n", lines.len());
                for (i, l) in lines.iter().enumerate().take(end).skip(start - 1) {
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
                let files: Vec<String> = git::all_files(root)
                    .into_iter()
                    .filter(|p| p.to_lowercase().contains(&needle))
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
                let mut gargs = vec!["grep", "-n", "-I", "--no-color", "-E", "--max-count", "20"];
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
                let keep = |l: &&str| {
                    allow_secrets || l.split_once(':').is_none_or(|(p, _)| !looks_secret(p))
                };
                let hits: Vec<&str> = out.lines().filter(keep).collect();
                let mut shown = hits
                    .iter()
                    .take(120)
                    .copied()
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
                let raw = git::raw_diff(root, &base);
                let out = match s("path") {
                    Some(p) => filter_diff(&raw, &p),
                    None => raw,
                };
                Ok(if allow_secrets {
                    out
                } else {
                    redact_diff(&out)
                })
            }
            "git_log" => {
                let count = n("n").unwrap_or(15).min(50).to_string();
                let mut a = vec!["log", "--oneline", "--decorate", "-n", &count];
                let p = s("path");
                if let Some(p) = &p {
                    a.extend(["--", p]);
                }
                Ok(run_git(root, &a))
            }
            "git_show" => {
                let rev = s("rev").ok_or("missing rev")?;
                if rev.starts_with('-') {
                    return Err("invalid rev".into());
                }
                let mut a = vec!["show", "--stat", "--patch", &rev];
                let p = s("path");
                if let Some(p) = &p {
                    a.extend(["--", p]);
                }
                let out = run_git(root, &a);
                Ok(if allow_secrets {
                    out
                } else {
                    redact_diff(&out)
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

fn filter_diff(raw: &str, path: &str) -> String {
    let path = path.trim_start_matches("./");
    let mut out = String::new();
    let mut keep = false;
    for line in raw.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            keep = line.trim_end().ends_with(&format!(" b/{path}"));
        }
        if keep {
            out.push_str(line);
        }
    }
    if out.is_empty() {
        format!("no diff for {path} in this base")
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_file_is_confined_to_repo() {
        let root = std::env::current_dir().unwrap();
        let ok = run(
            &root,
            "read_file",
            &json!({"path": "Cargo.toml", "end": 2}),
            &Base::Worktree,
        );
        assert!(ok.contains("[package]"), "{ok}");
        let bad = run(
            &root,
            "read_file",
            &json!({"path": "../../etc/passwd"}),
            &Base::Worktree,
        );
        assert!(bad.starts_with("error"), "{bad}");
        let bad = run(
            &root,
            "git_show",
            &json!({"rev": "--output=x"}),
            &Base::Worktree,
        );
        assert!(bad.starts_with("error"), "{bad}");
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
        let bad = run(
            &root,
            "search",
            &json!({"pattern": "x", "path": ".."}),
            &Base::Worktree,
        );
        assert!(bad.starts_with("error"), "{bad}");
        let bad = run(&root, "rm_rf", &json!({}), &Base::Worktree);
        assert!(bad.starts_with("error: unknown tool"), "{bad}");
        let missing = run(&root, "read_file", &json!({}), &Base::Worktree);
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
        let out = redact_diff(raw);
        assert!(!out.contains("KEY") && out.contains("+ok"), "{out}");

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
        let o = run(
            &root,
            "outline",
            &json!({"path": "src/tools.rs"}),
            &Base::Worktree,
        );
        assert!(
            o.contains("pub fn outline(") && o.contains("fn open_text("),
            "{o}"
        );
        let r = run(
            &root,
            "read_file",
            &json!({"path": "Cargo.toml", "ranges": [[1, 2], [5, 5]]}),
            &Base::Worktree,
        );
        assert!(
            r.contains("--- lines 1-2") && r.contains("--- lines 5-5"),
            "{r}"
        );
        assert!(
            r.contains("    1| [package]") && !r.contains("    3| "),
            "{r}"
        );
        let bad = run(&root, "outline", &json!({"path": "../x"}), &Base::Worktree);
        assert!(bad.starts_with("error"), "{bad}");
    }
}
