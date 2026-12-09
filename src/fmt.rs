use crate::config::AppConfig;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const FORMAT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Formatter {
    Preset(&'static str),
    Custom(String),
    None,
}

impl Formatter {
    pub fn name(&self) -> &str {
        match self {
            Formatter::Preset(s) => s,
            Formatter::Custom(cmd) => cmd.split_whitespace().next().unwrap_or("custom"),
            Formatter::None => "none",
        }
    }
}

fn ext_of(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rsplit_once('.')
        .map(|(_, e)| e.to_lowercase())
        .unwrap_or_default()
}

fn is_biome_ext(ext: &str) -> bool {
    matches!(
        ext,
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "json" | "jsonc" | "css"
    )
}

fn is_prettier_ext(ext: &str) -> bool {
    is_biome_ext(ext)
        || matches!(
            ext,
            "html"
                | "htm"
                | "md"
                | "markdown"
                | "scss"
                | "less"
                | "yaml"
                | "yml"
                | "vue"
                | "svelte"
                | "graphql"
        )
}

fn has_any(root: &Path, names: &[&str]) -> bool {
    names.iter().any(|n| root.join(n).exists())
}

fn bin_candidates(name: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        vec![
            format!("{name}.cmd"),
            format!("{name}.exe"),
            name.to_string(),
        ]
    }
    #[cfg(not(windows))]
    {
        vec![name.to_string()]
    }
}

fn find_repo_bin(root: &Path, name: &str) -> Option<PathBuf> {
    let local_dir = root.join("node_modules").join(".bin");
    bin_candidates(name)
        .into_iter()
        .map(|c| local_dir.join(c))
        .find(|p| p.is_file())
}

fn find_path_bin(name: &str) -> Option<PathBuf> {
    let candidates = bin_candidates(name);
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for c in &candidates {
            let p = dir.join(c);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// Find a binary in `node_modules/.bin` (handling `.cmd` / `.exe` on Windows) or in PATH.
fn find_bin(root: &Path, name: &str) -> Option<PathBuf> {
    find_repo_bin(root, name).or_else(|| find_path_bin(name))
}

fn preset_from_str(s: &str) -> Option<&'static str> {
    match s.trim().to_lowercase().as_str() {
        "biome" => Some("biome"),
        "prettier" => Some("prettier"),
        "rustfmt" => Some("rustfmt"),
        "gofmt" => Some("gofmt"),
        "ruff" => Some("ruff"),
        "black" => Some("black"),
        "clang-format" => Some("clang-format"),
        "shfmt" => Some("shfmt"),
        _ => None,
    }
}

/// Determine which formatter applies to `rel_path` in `root`.
pub fn resolve(root: &Path, rel_path: &str, cfg: &AppConfig) -> Formatter {
    let ext = ext_of(rel_path);
    let override_val = cfg
        .formatters
        .get(&ext)
        .or_else(|| cfg.formatters.get("*"))
        .or_else(|| cfg.formatters.get("default"));

    if let Some(val) = override_val {
        let trimmed = val.trim();
        if trimmed.is_empty() || matches!(trimmed.to_lowercase().as_str(), "none" | "off" | "false")
        {
            return Formatter::None;
        }
        if let Some(p) = preset_from_str(trimmed) {
            return Formatter::Preset(p);
        }
        return Formatter::Custom(trimmed.to_string());
    }

    // Auto-detect based on project config files and available binaries
    if is_biome_ext(&ext) || is_prettier_ext(&ext) {
        let has_biome_cfg = has_any(root, &["biome.json", "biome.jsonc"]);
        let has_prettier_cfg = has_any(
            root,
            &[
                ".prettierrc",
                ".prettierrc.json",
                ".prettierrc.yml",
                ".prettierrc.yaml",
                ".prettierrc.js",
                ".prettierrc.cjs",
                ".prettierrc.mjs",
                "prettier.config.js",
                "prettier.config.cjs",
                "prettier.config.mjs",
            ],
        );
        if is_biome_ext(&ext) && (has_biome_cfg || find_repo_bin(root, "biome").is_some()) {
            return Formatter::Preset("biome");
        }
        if has_prettier_cfg || find_repo_bin(root, "prettier").is_some() {
            return Formatter::Preset("prettier");
        }
        if is_biome_ext(&ext) && find_path_bin("biome").is_some() {
            return Formatter::Preset("biome");
        }
        if find_path_bin("prettier").is_some() {
            return Formatter::Preset("prettier");
        }
        return Formatter::None;
    }

    match ext.as_str() {
        "rs" => Formatter::Preset("rustfmt"),
        "go" => Formatter::Preset("gofmt"),
        "py" => {
            if find_bin(root, "ruff").is_some() {
                Formatter::Preset("ruff")
            } else {
                Formatter::Preset("black")
            }
        }
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" => Formatter::Preset("clang-format"),
        "sh" | "bash" => Formatter::Preset("shfmt"),
        _ => Formatter::None,
    }
}

/// Format `content` using the resolved formatter for `rel_path`.
/// Returns `Ok((formatted_text, formatter_name))` or `Err(message)`.
/// What the repository itself would make ezcode run to format `rel_path`, if anything:
/// a custom command from the repository's `.ezcode`, or a program inside the repository.
/// Commands from your global config and formatters on your `PATH` return `None`.
pub fn repo_program(root: &Path, rel_path: &str, cfg: &AppConfig) -> Option<String> {
    match resolve(root, rel_path, cfg) {
        Formatter::Custom(cmd) => {
            let ext = ext_of(rel_path);
            let key = [ext.as_str(), "*", "default"]
                .into_iter()
                .find(|k| cfg.formatters.contains_key(*k))?;
            cfg.repo_formatters
                .contains(key)
                .then(|| format!("{cmd}   (from the repository's .ezcode)"))
        }
        Formatter::Preset(name) => find_repo_bin(root, name).map(|bin| {
            let rel = bin.strip_prefix(root).unwrap_or(&bin);
            format!("{}   (inside the repository)", rel.display())
        }),
        Formatter::None => None,
    }
}

/// The Rust edition of the crate holding `rel_path`: the nearest `Cargo.toml` above it,
/// inside `root`, that names one (`edition.workspace = true` defers to a higher one).
fn rust_edition(root: &Path, rel_path: &str) -> Option<String> {
    let mut dir = root.join(rel_path).parent()?.to_path_buf();
    loop {
        if let Ok(text) = std::fs::read_to_string(dir.join("Cargo.toml")) {
            let found = text.lines().find_map(|l| {
                let v = l
                    .trim()
                    .strip_prefix("edition")?
                    .trim_start()
                    .strip_prefix('=')?;
                let year = v.trim().trim_matches(|c| c == '"' || c == '\'');
                (year.len() == 4 && year.chars().all(|c| c.is_ascii_digit()))
                    .then(|| year.to_string())
            });
            if found.is_some() {
                return found;
            }
        }
        if dir == root || !dir.pop() || !dir.starts_with(root) {
            return None;
        }
    }
}

pub fn format_buffer(
    root: &Path,
    rel_path: &str,
    content: &str,
    cfg: &AppConfig,
) -> Result<(String, String), String> {
    let fmt = resolve(root, rel_path, cfg);
    match fmt {
        Formatter::None => Err(format!(
            "no formatter for .{}; configure format.<ext> in {}",
            ext_of(rel_path),
            crate::config::config_path_hint()
        )),
        Formatter::Preset(name) => {
            let full_path = root.join(rel_path);
            let file_str = full_path.to_string_lossy().into_owned();
            let bin = find_bin(root, name).unwrap_or_else(|| PathBuf::from(name));
            let args: Vec<String> = match name {
                "biome" => vec!["format".into(), "--stdin-file-path".into(), file_str],
                "prettier" => vec!["--stdin-filepath".into(), file_str],
                // rustfmt reading stdin does not see Cargo.toml, so pass the crate's edition
                "rustfmt" => rust_edition(root, rel_path)
                    .map(|e| vec!["--edition".into(), e])
                    .unwrap_or_default(),
                "gofmt" => vec![],
                "ruff" => vec![
                    "format".into(),
                    "--stdin-filename".into(),
                    file_str,
                    "-".into(),
                ],
                "black" => vec!["-q".into(), "-".into()],
                "clang-format" => vec![format!("--assume-filename={file_str}")],
                "shfmt" => vec![],
                _ => vec![],
            };
            let mut cmd = Command::new(&bin);
            cmd.current_dir(root).args(&args);
            run_stdin_stdout(cmd, content, name)
        }
        Formatter::Custom(template) => {
            let full_path = root.join(rel_path);
            let cmd_str = expand_custom_placeholders(&template);
            let mut cmd = shell_cmd(&cmd_str);
            cmd.current_dir(root)
                .env("EZCODE_FILE", &full_path)
                .env("EZCODE_REL", rel_path)
                .env("EZCODE_ROOT", root);
            let label = template
                .split_whitespace()
                .next()
                .unwrap_or("custom")
                .to_string();
            run_stdin_stdout(cmd, content, &label)
        }
    }
}

/// Replace `{file}`, `{rel}`, and `{root}` (quoted or unquoted) with safe environment variable
/// references so paths with spaces or shell metacharacters never split or inject commands.
fn expand_custom_placeholders(template: &str) -> String {
    #[cfg(windows)]
    let pairs = [
        ("{file}", "\"!EZCODE_FILE!\""),
        ("{rel}", "\"!EZCODE_REL!\""),
        ("{root}", "\"!EZCODE_ROOT!\""),
    ];
    #[cfg(not(windows))]
    let pairs = [
        ("{file}", "\"$EZCODE_FILE\""),
        ("{rel}", "\"$EZCODE_REL\""),
        ("{root}", "\"$EZCODE_ROOT\""),
    ];
    let mut out = template.to_string();
    for (tok, var) in pairs {
        out = out
            .replace(&format!("\"{tok}\""), var)
            .replace(&format!("'{tok}'"), var)
            .replace(tok, var);
    }
    out
}

fn shell_cmd(cmd_str: &str) -> Command {
    #[cfg(windows)]
    {
        let mut c = Command::new("cmd");
        c.args(["/V:ON", "/C", cmd_str]);
        c
    }
    #[cfg(not(windows))]
    {
        let mut c = Command::new("sh");
        c.args(["-c", cmd_str]);
        c
    }
}

fn run_stdin_stdout(cmd: Command, input: &str, name: &str) -> Result<(String, String), String> {
    run_stdin_stdout_for(cmd, input, name, FORMAT_TIMEOUT)
}

fn run_stdin_stdout_for(
    mut cmd: Command,
    input: &str,
    name: &str,
    timeout: Duration,
) -> Result<(String, String), String> {
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let (mut child, tree) = crate::run::tree::spawn(&mut cmd)
        .map_err(|e| format!("{name} not found or failed to start: {e}"))?;

    let stdin = child.stdin.take();
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();

    let (status, out_bytes, err_bytes) = std::thread::scope(|s| {
        s.spawn(move || {
            if let Some(mut w) = stdin {
                let _ = w.write_all(input.as_bytes());
            }
        });
        let out_h = s.spawn(move || {
            let mut buf = Vec::new();
            if let Some(r) = &mut stdout {
                let _ = r.read_to_end(&mut buf);
            }
            buf
        });
        let err_h = s.spawn(move || {
            let mut buf = Vec::new();
            if let Some(r) = &mut stderr {
                let _ = r.read_to_end(&mut buf);
            }
            buf
        });
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break Ok(st),
                Ok(None) => {
                    if start.elapsed() >= timeout {
                        tree.kill();
                        let _ = child.kill();
                        let _ = child.wait();
                        break Err(format!("{name} timed out after {}s", timeout.as_secs_f64()));
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => break Err(format!("{name} failed: {e}")),
            }
        };
        // The formatter may exit while descendants still hold its output pipes.
        // Stop them before joining the drain threads.
        tree.kill();
        let out_bytes = out_h.join().unwrap_or_default();
        let err_bytes = err_h.join().unwrap_or_default();
        (status, out_bytes, err_bytes)
    });

    let status = status?;
    if !status.success() {
        let err = String::from_utf8_lossy(&err_bytes).trim().to_string();
        let msg = if err.is_empty() {
            format!("{name} exited with {status}")
        } else {
            let first = err.lines().next().unwrap_or(&err);
            format!("{name}: {first}")
        };
        return Err(msg);
    }
    let formatted = String::from_utf8_lossy(&out_bytes).into_owned();
    Ok((formatted, name.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_rust_edition_for_rustfmt() {
        let d = std::env::temp_dir().join(format!("ezcode-ed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("crates/a/src")).unwrap();
        std::fs::write(
            d.join("Cargo.toml"),
            "[workspace.package]\nedition = \"2024\"\n",
        )
        .unwrap();
        std::fs::write(
            d.join("crates/a/Cargo.toml"),
            "[package]\nedition.workspace = true\n",
        )
        .unwrap();
        assert_eq!(
            rust_edition(&d, "crates/a/src/lib.rs").as_deref(),
            Some("2024")
        );
        std::fs::write(
            d.join("crates/a/Cargo.toml"),
            "[package]\nedition = '2021'\n",
        )
        .unwrap();
        assert_eq!(
            rust_edition(&d, "crates/a/src/lib.rs").as_deref(),
            Some("2021")
        );
        assert_eq!(rust_edition(&d.join("crates"), "x.rs"), None);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn resolves_biome_and_prettier_by_project_files() {
        let d = std::env::temp_dir().join(format!("ezcode-fmt-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut cfg = AppConfig::default();

        std::fs::write(d.join("biome.json"), "{}").unwrap();
        assert_eq!(resolve(&d, "src/app.ts", &cfg), Formatter::Preset("biome"));

        // Explicit user override wins over auto-detection
        cfg.formatters.insert("ts".into(), "prettier".into());
        assert_eq!(
            resolve(&d, "src/app.ts", &cfg),
            Formatter::Preset("prettier")
        );

        // Custom command override
        cfg.formatters.insert("txt".into(), "tr a-z A-Z".into());
        assert_eq!(
            resolve(&d, "notes.txt", &cfg),
            Formatter::Custom("tr a-z A-Z".into())
        );

        #[cfg(not(windows))]
        {
            let (out, label) = format_buffer(&d, "notes.txt", "hello\n", &cfg).unwrap();
            assert_eq!(out, "HELLO\n");
            assert_eq!(label, "tr");
        }

        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn repo_program_flags_only_repo_controlled_formatters() {
        let root = std::env::temp_dir().join(format!("ezcode-rp-{}", std::process::id()));
        std::fs::create_dir_all(root.join("node_modules/.bin")).unwrap();
        let mut cfg = AppConfig::default();
        cfg.formatters.insert("txt".into(), "tr a-z A-Z".into());
        cfg.formatters.insert("sql".into(), "sql-formatter".into());
        cfg.repo_formatters.insert("txt".into());
        let txt = repo_program(&root, "notes.txt", &cfg).expect("repo command asks");
        assert!(
            txt.starts_with("tr a-z A-Z") && txt.contains(".ezcode"),
            "{txt}"
        );
        assert_eq!(
            repo_program(&root, "q.sql", &cfg),
            None,
            "global command never asks"
        );
        assert_eq!(repo_program(&root, "x.unknown", &cfg), None);

        let bin = if cfg!(windows) {
            "prettier.cmd"
        } else {
            "prettier"
        };
        std::fs::write(root.join("node_modules/.bin").join(bin), "").unwrap();
        let css = repo_program(&root, "a.css", &cfg).expect("repo program asks");
        assert!(
            css.contains("node_modules") && css.contains("inside the repository"),
            "{css}"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    #[cfg(not(windows))]
    fn custom_formatter_handles_spaces_metachars_and_large_stdin_without_deadlock() {
        let d = std::env::temp_dir().join(format!("ezcode-fmt-safe {}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let marker = d.join("pwned");
        let mut cfg = AppConfig::default();
        // Echo the file path as a comment header and cat stdin; must not execute $(...) in filename
        cfg.formatters
            .insert("py".into(), "printf '# %s\\n' {rel} && cat".into());
        let tricky_rel = format!("sub dir/$(touch '{}').py", marker.display());
        let big = "x = 1\n".repeat(30_000); // > 180 KB, larger than OS pipe buffer
        let (out, _) = format_buffer(&d, &tricky_rel, &big, &cfg).unwrap();
        assert!(!marker.exists(), "filename metacharacters must not execute");
        assert!(out.starts_with(&format!("# {tricky_rel}\n")));
        assert_eq!(out.len(), tricky_rel.len() + 3 + big.len());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    #[cfg(unix)]
    fn formatter_timeout_stops_descendants_that_hold_output_pipes() {
        let cmd = shell_cmd("sleep 30 & wait");
        let start = Instant::now();
        let err = run_stdin_stdout_for(cmd, "", "slow formatter", Duration::from_millis(200))
            .expect_err("formatter must time out");
        assert!(err.contains("timed out"), "{err}");
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "descendant held the output pipe for {:?}",
            start.elapsed()
        );
    }

    #[test]
    #[cfg(unix)]
    fn successful_formatter_stops_descendants_that_hold_output_pipes() {
        let cmd = shell_cmd("sleep 30 & exit 0");
        let start = Instant::now();
        run_stdin_stdout_for(cmd, "", "forking formatter", Duration::from_secs(2))
            .expect("formatter should finish");
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "descendant held the output pipe for {:?}",
            start.elapsed()
        );
    }
}
