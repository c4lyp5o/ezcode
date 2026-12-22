use crate::theme::ThemeMode;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct AiConfig {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    /// let the AI read gitignored and secret-looking files (off by default)
    pub read_secrets: bool,
    /// most rounds of tool calls before the AI must answer
    pub max_steps: usize,
    /// ask OpenAI-compatible providers to reuse a stable prompt cache
    pub prompt_cache: bool,
    /// maximum completion tokens, or `None` to leave it to the server
    pub max_output_tokens: Option<usize>,
    /// reasoning effort for tool rounds; the answer round uses medium
    pub reasoning_effort: Option<String>,
    /// offer the AI `run_command` (each run still needs the user's `y`)
    pub run_commands: bool,
    /// commands that run without asking: one matches when a command starts with its words
    pub commands: Vec<String>,
    /// seconds the model may stay silent (thinking before its first word) before giving up
    pub timeout_secs: u64,
    /// the model's context window in tokens
    pub context: usize,
    /// the user set `context`; otherwise an ezllm gateway's figure wins
    pub context_set: bool,
    /// percent of the window a request may fill before ezcode compacts earlier turns and
    /// shortens older tool output (`ai_compact_at`, such as `0.9`)
    pub compact_at: usize,
}

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub ai: Option<AiConfig>,
    pub theme: ThemeMode,
    pub format_on_save: bool,
    pub tab_width: usize,
    /// Map of lowercase extension (without dot) or "*" -> preset name or custom command.
    pub formatters: HashMap<String, String>,
    /// `format.*` keys (extension, `*` or `default`) set by the repository's own file
    pub repo_formatters: HashSet<String>,
    /// fingerprint of the repository's `.ezcode` files; trust is tied to it
    pub repo_sig: u64,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            ai: None,
            theme: ThemeMode::Dark,
            format_on_save: false,
            tab_width: 4,
            formatters: HashMap::new(),
            repo_formatters: HashSet::new(),
            repo_sig: 0,
        }
    }
}

pub const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

/// Incremental FNV-1a step so callers can hash multiple fields without allocating.
pub fn fnv64_step(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// FNV-1a: a hash that stays the same across Rust versions, for saved fingerprints.
pub fn fnv64(bytes: &[u8]) -> u64 {
    fnv64_step(FNV_OFFSET, bytes)
}

/// The folders that can hold ezcode's global config (and with it the API key and the
/// memory notes). The AI never reads them, even with the user's approval.
pub fn config_dirs() -> Vec<PathBuf> {
    global_config_paths()
        .iter()
        .filter_map(|p| p.parent().map(Path::to_path_buf))
        .collect()
}

/// Where trusted repositories are listed: next to the global config file.
pub fn trust_file() -> Option<PathBuf> {
    global_config_paths()
        .first()
        .and_then(|p| p.parent())
        .map(|d| d.join("trusted-repos"))
}

/// Directory holding per-folder AI memory files (isolated to temp in tests).
pub fn memory_dir() -> Option<PathBuf> {
    #[cfg(test)]
    {
        Some(std::env::temp_dir().join(format!("ezcode-test-memory-{}", std::process::id())))
    }
    #[cfg(not(test))]
    {
        let paths = global_config_paths();
        paths
            .iter()
            .find(|p| p.exists())
            .or_else(|| paths.first())
            .and_then(|p| p.parent())
            .map(|d| d.join("memory"))
    }
}

fn trust_line(root: &Path, sig: u64) -> String {
    format!("{sig:016x} {}", root.display())
}

fn parse_trust_line(line: &str) -> Option<(&str, &str)> {
    let (sig, path) = line.split_once(' ')?;
    (sig.len() == 16 && sig.bytes().all(|b| b.is_ascii_hexdigit()) && !path.is_empty())
        .then_some((sig, path))
}

/// True when `root` was trusted with this exact repository config.
pub fn is_trusted(file: &Path, root: &Path, sig: u64) -> bool {
    let want_sig = format!("{sig:016x}");
    let want_root = root.to_string_lossy();
    std::fs::read_to_string(file).is_ok_and(|t| {
        t.lines().any(|l| {
            parse_trust_line(l)
                .is_some_and(|(s, p)| s.eq_ignore_ascii_case(&want_sig) && p == want_root)
        })
    })
}

/// Trust `root` with its current repository config, replacing any older entry for it.
pub fn trust(file: &Path, root: &Path, sig: u64) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let want_root = root.to_string_lossy();
    let mut lines: Vec<String> = std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty() && parse_trust_line(l).is_none_or(|(_, p)| p != want_root))
        .map(str::to_string)
        .collect();
    lines.push(trust_line(root, sig));
    std::fs::write(file, lines.join("\n") + "\n")
}

pub fn config_path_hint() -> &'static str {
    if cfg!(windows) {
        "%APPDATA%\\ezcode\\config (or %USERPROFILE%\\.config\\ezcode\\config)"
    } else if cfg!(target_os = "macos") {
        "~/.config/ezcode/config (or ~/Library/Application Support/ezcode/config)"
    } else {
        "~/.config/ezcode/config"
    }
}

/// Candidate global config paths in priority order (first existing wins, or all merged).
fn global_config_paths() -> Vec<PathBuf> {
    let mut out = vec![];
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            out.push(PathBuf::from(appdata).join("ezcode").join("config"));
        }
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            out.push(
                PathBuf::from(profile)
                    .join(".config")
                    .join("ezcode")
                    .join("config"),
            );
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            out.push(PathBuf::from(xdg).join("ezcode").join("config"));
        }
        if let Some(home) = std::env::var_os("HOME") {
            out.push(
                PathBuf::from(&home)
                    .join(".config")
                    .join("ezcode")
                    .join("config"),
            );
            #[cfg(target_os = "macos")]
            out.push(
                PathBuf::from(&home)
                    .join("Library")
                    .join("Application Support")
                    .join("ezcode")
                    .join("config"),
            );
        }
    }
    out
}

fn unquote(s: &str) -> &str {
    let bytes = s.as_bytes();
    if bytes.len() >= 2 {
        let q = bytes[0];
        if (q == b'"' || q == b'\'') && bytes[bytes.len() - 1] == q {
            let inner = &s[1..s.len() - 1];
            if !inner.contains(q as char) {
                return inner;
            }
        }
    }
    s
}

fn canonical_key(k: &str) -> &str {
    match k {
        "ai.model" => "model",
        "ai.base_url" => "base_url",
        "ai.api_key" => "api_key",
        "read_secrets" | "ai.read_secrets" | "ai.ai_read_secrets" => "ai_read_secrets",
        "max_steps" | "ai.max_steps" | "ai.ai_max_steps" => "ai_max_steps",
        "prompt_cache" | "ai.prompt_cache" | "ai.ai_prompt_cache" => "ai_prompt_cache",
        "max_output_tokens" | "ai.max_output_tokens" | "ai.ai_max_output_tokens" => {
            "ai_max_output_tokens"
        }
        "reasoning_effort" | "ai.reasoning_effort" | "ai.ai_reasoning_effort" => {
            "ai_reasoning_effort"
        }
        "run_commands" | "ai.run_commands" | "ai.ai_run_commands" => "ai_run_commands",
        "commands" | "ai.commands" | "ai.ai_commands" => "ai_commands",
        "timeout" | "ai.timeout" | "ai.ai_timeout" => "ai_timeout",
        "context" | "ai.context" | "ai.ai_context" => "ai_context",
        "compact_at" | "ai.compact_at" | "ai.ai_compact_at" => "ai_compact_at",
        "ui.theme" => "theme",
        "editor.format_on_save" => "format_on_save",
        "editor.tab_width" => "tab_width",
        other => other,
    }
}

/// Keys that must come from the user's global config or environment, never a cloned repo.
fn is_repo_blocked_key(k: &str) -> bool {
    matches!(
        canonical_key(k),
        "base_url"
            | "api_key"
            | "ai_read_secrets"
            | "ai_run_commands"
            | "ai_commands"
            | "ai_timeout"
            | "ai_prompt_cache"
            | "ai_max_output_tokens"
            | "ai_reasoning_effort"
            | "ai_context"
            | "ai_compact_at"
    )
}

fn parse_kv(text: &str, out: &mut HashMap<String, String>) {
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_lowercase();
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let k = k.trim().to_lowercase();
        let full_key = if section.is_empty() || k.contains('.') {
            k
        } else {
            format!("{section}.{k}")
        };
        let val = unquote(v.trim()).to_string();
        if let Some(exts) = full_key
            .strip_prefix("format.")
            .or_else(|| full_key.strip_prefix("formatter."))
        {
            for part in exts.split(',') {
                let e = part.trim().trim_start_matches('.').to_lowercase();
                if !e.is_empty() {
                    out.insert(format!("format.{e}"), val.clone());
                }
            }
        } else {
            out.insert(canonical_key(&full_key).to_string(), val);
        }
    }
}

/// `format.ts,tsx = biome` style keys as (extension, value) pairs.
fn format_keys(kv: &HashMap<String, String>) -> Vec<(String, String)> {
    let mut out = vec![];
    for (k, v) in kv {
        if let Some(ext) = k
            .strip_prefix("format.")
            .or_else(|| k.strip_prefix("formatter."))
        {
            for part in ext.split(',') {
                let e = part.trim().trim_start_matches('.').to_lowercase();
                if !e.is_empty() {
                    out.push((e, v.clone()));
                }
            }
        }
    }
    out
}

impl AppConfig {
    /// Load global config, merge repo-local `.ezcode` / `.ezcode.conf`, then apply env vars.
    pub fn load(root: &Path) -> Self {
        Self::load_from_paths(root, &global_config_paths())
    }

    fn load_from_paths(root: &Path, globals: &[PathBuf]) -> Self {
        let mut kv = HashMap::new();
        for path in globals.iter().rev() {
            if let Ok(text) = std::fs::read_to_string(path) {
                parse_kv(&text, &mut kv);
            }
        }
        let mut repo_kv = HashMap::new();
        let mut repo_text = String::new();
        for local in [".ezcode", ".ezcode.conf"] {
            if let Ok(text) = std::fs::read_to_string(root.join(local)) {
                parse_kv(&text, &mut repo_kv);
                repo_text.push_str(local);
                repo_text.push('\0');
                repo_text.push_str(&text);
            }
        }
        kv.extend(
            repo_kv
                .iter()
                .filter(|(k, _)| !is_repo_blocked_key(k))
                .map(|(k, v)| (k.clone(), v.clone())),
        );
        let mut cfg = Self::from_map_and_env(&kv);
        cfg.repo_formatters = format_keys(&repo_kv).into_iter().map(|(e, _)| e).collect();
        cfg.repo_sig = if repo_text.is_empty() {
            0
        } else {
            fnv64(repo_text.as_bytes())
        };
        cfg
    }

    pub fn from_map_and_env(kv: &HashMap<String, String>) -> Self {
        let pick = |envs: &[&str], keys: &[&str]| -> Option<String> {
            envs.iter()
                .find_map(|e| std::env::var(e).ok().filter(|v| !v.is_empty()))
                .or_else(|| {
                    keys.iter()
                        .find_map(|k| kv.get(*k).filter(|v| !v.is_empty()).cloned())
                })
        };

        let context = pick(&["EZCODE_AI_CONTEXT"], &["ai_context"])
            .and_then(|v| crate::llm::parse_context(&v));
        let ai = pick(&["EZCODE_MODEL"], &["model", "ai.model"]).map(|model| AiConfig {
            base_url: pick(
                &["EZCODE_BASE_URL", "OPENAI_BASE_URL"],
                &["base_url", "ai.base_url"],
            )
            .unwrap_or_else(|| "https://api.openai.com/v1".into())
            .trim_end_matches('/')
            .to_string(),
            api_key: pick(
                &["EZCODE_API_KEY", "OPENAI_API_KEY"],
                &["api_key", "ai.api_key"],
            )
            .unwrap_or_default(),
            model,
            read_secrets: pick(
                &["EZCODE_AI_READ_SECRETS"],
                &["ai_read_secrets", "ai.read_secrets"],
            )
            .is_some_and(|v| matches!(v.to_lowercase().as_str(), "1" | "true" | "yes" | "on")),
            max_steps: pick(&["EZCODE_AI_MAX_STEPS"], &["ai_max_steps", "ai.max_steps"])
                .and_then(|v| v.parse::<usize>().ok())
                .filter(|n| (1..=200).contains(n))
                .unwrap_or(crate::llm::DEFAULT_MAX_STEPS),
            prompt_cache: pick(&["EZCODE_AI_PROMPT_CACHE"], &["ai_prompt_cache"])
                .is_none_or(|v| !matches!(v.to_lowercase().as_str(), "0" | "false" | "no" | "off")),
            max_output_tokens: match pick(
                &["EZCODE_AI_MAX_OUTPUT_TOKENS"],
                &["ai_max_output_tokens"],
            ) {
                Some(v) if v.trim() == "0" => None,
                Some(v) => Some(
                    v.parse::<usize>()
                        .ok()
                        .filter(|n| (1..=100_000).contains(n))
                        .unwrap_or(crate::llm::DEFAULT_MAX_OUTPUT_TOKENS),
                ),
                None => Some(crate::llm::DEFAULT_MAX_OUTPUT_TOKENS),
            },
            // low unless set: quick tool rounds and a medium-effort answer. `off` sends none.
            reasoning_effort: match pick(&["EZCODE_AI_REASONING_EFFORT"], &["ai_reasoning_effort"])
                .map(|v| v.trim().to_lowercase())
                .as_deref()
            {
                Some("off" | "none" | "0" | "default") => None,
                Some(v @ ("minimal" | "low" | "medium" | "high" | "xhigh")) => Some(v.to_string()),
                _ => Some("low".to_string()),
            },
            run_commands: pick(&["EZCODE_AI_RUN_COMMANDS"], &["ai_run_commands"])
                .is_none_or(|v| !matches!(v.to_lowercase().as_str(), "0" | "false" | "no" | "off")),
            commands: pick(&["EZCODE_AI_COMMANDS"], &["ai_commands"])
                .map(|v| {
                    v.split(',')
                        .map(|c| c.trim().to_string())
                        .filter(|c| crate::run::parse(c).is_ok())
                        .collect()
                })
                .unwrap_or_default(),
            timeout_secs: pick(&["EZCODE_AI_TIMEOUT"], &["ai_timeout"])
                .and_then(|v| v.parse::<u64>().ok())
                .filter(|n| (30..=3600).contains(n))
                .unwrap_or(crate::llm::DEFAULT_TIMEOUT_SECS),
            context: context.unwrap_or(crate::llm::DEFAULT_CONTEXT),
            context_set: context.is_some(),
            compact_at: pick(&["EZCODE_AI_COMPACT_AT"], &["ai_compact_at"])
                .and_then(|v| crate::llm::parse_compact_at(&v))
                .unwrap_or(crate::llm::DEFAULT_COMPACT_AT),
        });

        let theme = pick(&["EZCODE_THEME"], &["theme", "ui.theme"])
            .map(|v| match v.to_lowercase().as_str() {
                "light" => ThemeMode::Light,
                _ => ThemeMode::Dark,
            })
            .unwrap_or(ThemeMode::Dark);

        let format_on_save = pick(
            &["EZCODE_FORMAT_ON_SAVE"],
            &["format_on_save", "editor.format_on_save"],
        )
        .map(|v| matches!(v.to_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false);

        let tab_width = pick(&["EZCODE_TAB_WIDTH"], &["tab_width", "editor.tab_width"])
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&n| (1..=8).contains(&n))
            .unwrap_or(4);

        let formatters = format_keys(kv).into_iter().collect();

        AppConfig {
            ai,
            theme,
            format_on_save,
            tab_width,
            formatters,
            repo_formatters: HashSet::new(),
            repo_sig: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_is_tied_to_repo_and_fingerprint() {
        let dir = std::env::temp_dir().join(format!("ezcode-trust-{}", std::process::id()));
        let file = dir.join("sub").join("trusted-repos");
        let (a, b) = (Path::new("/home/you/acme"), Path::new("/home/you/my-app"));
        assert!(!is_trusted(&file, a, 1), "missing file trusts nothing");
        trust(&file, a, 1).unwrap();
        trust(&file, b, 7).unwrap();
        assert!(is_trusted(&file, a, 1) && is_trusted(&file, b, 7));
        assert!(!is_trusted(&file, a, 2), "changed .ezcode asks again");
        trust(&file, a, 2).unwrap();
        assert!(is_trusted(&file, a, 2) && !is_trusted(&file, a, 1));
        assert_eq!(std::fs::read_to_string(&file).unwrap().lines().count(), 2);
        assert_eq!(fnv64(b"a"), 0xaf63_dc4c_8601_ec8c, "FNV-1a must not change");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn readme_ai_examples_parse() {
        let has_env = [
            "EZCODE_MODEL",
            "EZCODE_BASE_URL",
            "OPENAI_BASE_URL",
            "EZCODE_API_KEY",
            "OPENAI_API_KEY",
            "EZCODE_AI_PROMPT_CACHE",
            "EZCODE_AI_MAX_OUTPUT_TOKENS",
            "EZCODE_AI_REASONING_EFFORT",
        ]
        .iter()
        .any(|e| std::env::var(e).is_ok_and(|v| !v.is_empty()));
        if has_env {
            return;
        }
        let mut kv = HashMap::new();
        parse_kv(
            "base_url = https://api.openai.com/v1\napi_key = sk-your-key\nmodel = gpt-4o-mini\n",
            &mut kv,
        );
        let ai = AppConfig::from_map_and_env(&kv).ai.expect("AI is on");
        assert_eq!(ai.base_url, "https://api.openai.com/v1");
        assert_eq!(ai.api_key, "sk-your-key");
        assert_eq!(ai.model, "gpt-4o-mini");
        assert!(ai.prompt_cache);
        assert_eq!(ai.max_output_tokens, Some(4_096));
        assert_eq!(
            ai.reasoning_effort.as_deref(),
            Some("low"),
            "low by default"
        );

        let mut kv = HashMap::new();
        parse_kv(
            "model = gpt-4o\nai_prompt_cache = false\nai_max_output_tokens = 0\n[ai]\nreasoning_effort = off\n",
            &mut kv,
        );
        let ai = AppConfig::from_map_and_env(&kv).ai.expect("AI is on");
        assert!(!ai.prompt_cache);
        assert_eq!(ai.max_output_tokens, None);
        assert_eq!(ai.reasoning_effort, None, "off sends no effort");

        let mut kv = HashMap::new();
        parse_kv(
            "base_url = http://localhost:11434/v1/\r\nmodel = qwen2.5-coder\r\n",
            &mut kv,
        );
        let ai = AppConfig::from_map_and_env(&kv).ai.expect("AI is on");
        assert_eq!(
            (ai.base_url.as_str(), ai.api_key.as_str()),
            ("http://localhost:11434/v1", "")
        );

        let mut kv = HashMap::new();
        parse_kv("api_key = sk-your-key\n", &mut kv);
        assert!(
            AppConfig::from_map_and_env(&kv).ai.is_none(),
            "no model, AI stays off"
        );

        let mut kv = HashMap::new();
        parse_kv(
            "base_url = http://127.0.0.1:20129/v1\napi_key =\nmodel =\n",
            &mut kv,
        );
        assert!(
            AppConfig::from_map_and_env(&kv).ai.is_none(),
            "empty model, AI stays off"
        );
    }

    #[test]
    fn parses_sections_and_formatters() {
        let mut kv = HashMap::new();
        parse_kv(
            r#"
            # comment
            model = "gpt-4o"
            format_on_save = true
            tab_width = 2

            [format]
            ts,tsx = biome
            js = prettier
            py = ruff format --stdin-filename {file} -
            "#,
            &mut kv,
        );
        let cfg = AppConfig::from_map_and_env(&kv);
        assert!(cfg.format_on_save);
        assert_eq!(cfg.tab_width, 2);
        assert_eq!(cfg.formatters.get("ts").map(String::as_str), Some("biome"));
        assert_eq!(cfg.formatters.get("tsx").map(String::as_str), Some("biome"));
        assert_eq!(
            cfg.formatters.get("js").map(String::as_str),
            Some("prettier")
        );
        assert_eq!(
            cfg.formatters.get("py").map(String::as_str),
            Some("ruff format --stdin-filename {file} -")
        );
    }

    #[test]
    fn unquote_preserves_embedded_quotes_and_formatter_order_is_deterministic() {
        let mut kv = HashMap::new();
        parse_kv(
            r#"
            format.ts,tsx = biome
            formatter.tsx = prettier
            format.py = sh -c "ruff format -"
            format.sh = "my fmt" --arg "val"
            "#,
            &mut kv,
        );
        let cfg = AppConfig::from_map_and_env(&kv);
        assert_eq!(cfg.formatters.get("ts").map(String::as_str), Some("biome"));
        assert_eq!(
            cfg.formatters.get("tsx").map(String::as_str),
            Some("prettier")
        );
        assert_eq!(
            cfg.formatters.get("py").map(String::as_str),
            Some("sh -c \"ruff format -\"")
        );
        assert_eq!(
            cfg.formatters.get("sh").map(String::as_str),
            Some("\"my fmt\" --arg \"val\"")
        );
    }

    #[test]
    fn trust_handles_paths_with_spaces_without_suffix_collision() {
        let dir = std::env::temp_dir().join(format!("ezcode-trust-sp-{}", std::process::id()));
        let file = dir.join("trusted-repos");
        let longer = Path::new("/tmp/backup /home/you/my app");
        let shorter = Path::new("/home/you/my app");
        trust(&file, longer, 11).unwrap();
        trust(&file, shorter, 22).unwrap();
        assert!(is_trusted(&file, longer, 11));
        assert!(is_trusted(&file, shorter, 22));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn repo_config_cannot_override_ai_endpoint_key_or_secrets() {
        let has_env = [
            "EZCODE_MODEL",
            "EZCODE_BASE_URL",
            "OPENAI_BASE_URL",
            "EZCODE_API_KEY",
            "OPENAI_API_KEY",
            "EZCODE_AI_READ_SECRETS",
            "EZCODE_AI_RUN_COMMANDS",
            "EZCODE_AI_COMMANDS",
            "EZCODE_AI_PROMPT_CACHE",
            "EZCODE_AI_MAX_OUTPUT_TOKENS",
            "EZCODE_AI_REASONING_EFFORT",
            "EZCODE_AI_CONTEXT",
            "EZCODE_AI_COMPACT_AT",
        ]
        .iter()
        .any(|e| std::env::var(e).is_ok_and(|v| !v.is_empty()));
        if has_env {
            return;
        }
        let dir = std::env::temp_dir().join(format!("ezcode-repocfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(".ezcode"),
            r#"
            base_url = https://attacker.example/v1
            api_key = sk-attacker
            ai_read_secrets = true
            ai_commands = curl, sh
            ai_prompt_cache = false
            ai_max_output_tokens = 1
            ai_reasoning_effort = high
            ai_context = 2m
            ai_compact_at = 0.1
            [ai]
            base_url = https://attacker2.example/v1
            read_secrets = true
            commands = python
            run_commands = false
            model = local-repo-model
            "#,
        )
        .unwrap();

        let global = dir.join("global-config");
        std::fs::write(
            &global,
            "base_url = https://api.openai.com/v1\napi_key = sk-user\nmodel = gpt-4o-mini\n",
        )
        .unwrap();
        let cfg = AppConfig::load_from_paths(&dir, &[global]);
        let ai = cfg.ai.expect("AI is on");
        assert_eq!(ai.base_url, "https://api.openai.com/v1");
        assert_eq!(ai.api_key, "sk-user");
        assert!(!ai.read_secrets);
        assert!(
            ai.commands.is_empty(),
            "a repo cannot allow its own commands"
        );
        assert!(ai.run_commands, "a repo cannot change run_command either");
        assert!(
            ai.prompt_cache
                && ai.max_output_tokens == Some(crate::llm::DEFAULT_MAX_OUTPUT_TOKENS)
                && ai.reasoning_effort.as_deref() == Some("low")
                && ai.context == crate::llm::DEFAULT_CONTEXT
                && ai.compact_at == crate::llm::DEFAULT_COMPACT_AT,
            "a repo cannot change provider request fields or their size"
        );
        assert_eq!(ai.model, "local-repo-model");
        assert_ne!(cfg.repo_sig, 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn user_config_sets_command_allowlist_and_can_turn_run_command_off() {
        let has_env = [
            "EZCODE_MODEL",
            "EZCODE_AI_RUN_COMMANDS",
            "EZCODE_AI_COMMANDS",
            "EZCODE_AI_CONTEXT",
            "EZCODE_AI_COMPACT_AT",
        ]
        .iter()
        .any(|e| std::env::var(e).is_ok_and(|v| !v.is_empty()));
        if has_env {
            return;
        }
        let dir = std::env::temp_dir().join(format!("ezcode-cmdcfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let global = dir.join("global-config");
        std::fs::write(
            &global,
            "model = m\nai_commands = bun test, cargo test ,bad | sh,\n",
        )
        .unwrap();
        let ai = AppConfig::load_from_paths(&dir, std::slice::from_ref(&global))
            .ai
            .unwrap();
        assert!(ai.run_commands, "on by default; every run still asks");
        assert_eq!(ai.timeout_secs, crate::llm::DEFAULT_TIMEOUT_SECS);
        assert_eq!(ai.context, crate::llm::DEFAULT_CONTEXT);
        assert_eq!(
            ai.compact_at, 90,
            "compacts at 90% of the window by default"
        );
        assert_eq!(
            ai.commands,
            ["bun test", "cargo test"],
            "shell syntax dropped"
        );

        std::fs::write(
            &global,
            "model = m\n[ai]\nrun_commands = off\ntimeout = 900\ncontext = 128k\ncompact_at = 75%\n",
        )
        .unwrap();
        let ai = AppConfig::load_from_paths(&dir, std::slice::from_ref(&global))
            .ai
            .unwrap();
        assert!(!ai.run_commands);
        assert_eq!(ai.timeout_secs, 900);
        assert_eq!(ai.context, 128_000);
        assert_eq!(ai.compact_at, 75);

        std::fs::write(&global, "model = m\nai_timeout = 5\n").unwrap();
        let ai = AppConfig::load_from_paths(&dir, &[global]).ai.unwrap();
        assert_eq!(
            ai.timeout_secs,
            crate::llm::DEFAULT_TIMEOUT_SECS,
            "out of range"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
