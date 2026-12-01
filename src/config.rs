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
    /// optional quicker model for light tasks: commit drafts, explain, summary
    pub model_fast: Option<String>,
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

/// FNV-1a: a hash that stays the same across Rust versions, for saved fingerprints.
pub fn fnv64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Where trusted repositories are listed: next to the global config file.
pub fn trust_file() -> Option<PathBuf> {
    global_config_paths()
        .first()
        .and_then(|p| p.parent())
        .map(|d| d.join("trusted-repos"))
}

fn trust_line(root: &Path, sig: u64) -> String {
    format!("{sig:016x} {}", root.display())
}

/// True when `root` was trusted with this exact repository config.
pub fn is_trusted(file: &Path, root: &Path, sig: u64) -> bool {
    let want = trust_line(root, sig);
    std::fs::read_to_string(file).is_ok_and(|t| t.lines().any(|l| l.trim_end() == want))
}

/// Trust `root` with its current repository config, replacing any older entry for it.
pub fn trust(file: &Path, root: &Path, sig: u64) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let suffix = format!(" {}", root.display());
    let mut lines: Vec<String> = std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim_end().ends_with(&suffix))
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
        let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
        out.insert(full_key, val);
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
        let mut kv = HashMap::new();
        for path in global_config_paths().into_iter().rev() {
            if let Ok(text) = std::fs::read_to_string(&path) {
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
        kv.extend(repo_kv.iter().map(|(k, v)| (k.clone(), v.clone())));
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
            model_fast: pick(&["EZCODE_MODEL_FAST"], &["model_fast", "ai.model_fast"]),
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
}
