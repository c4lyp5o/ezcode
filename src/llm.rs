use crate::config::{AiConfig, config_path_hint};
use crate::git::Base;
use crate::tools;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

const MAX_STEPS: usize = 16;

pub type Config = AiConfig;

pub fn setup_help() -> String {
    format!(
        "AI is not configured. Set an OpenAI-compatible endpoint via env or {} (or repo .ezcode):\n  EZCODE_BASE_URL  (default https://api.openai.com/v1)\n  EZCODE_API_KEY   (or OPENAI_API_KEY)\n  EZCODE_MODEL     (required)\nconfig file lines look like:  model = gpt-4o",
        config_path_hint()
    )
}

pub enum Ev {
    /// intermediate or final assistant text
    Text(String),
    /// a tool call being executed (short label)
    Tool(String),
    /// finished; carries the full conversation for the next turn
    Done(Vec<Value>),
    Err(String),
}

pub fn system_prompt(repo: &str, branch: &str) -> String {
    format!(
        "You are the AI assistant inside ezcode, a terminal IDE for reading code. The user mostly reviews changes made by coding agents, so the diff matters most. \
Repository: {repo} (branch {branch}). You have read-only tools (read_file, list_files, search, git_diff, git_log, git_show); use them to verify before claiming things, \
rather than guessing. You cannot modify files, but you can propose edits: write each as a block of `@@@ EDIT <path>`, the exact existing lines (must appear once in the file), `@@@ WITH`, the replacement lines, then `@@@ END`. The user sees each block as a diff and applies it or not. \
To flag an issue for the user's review list, write `@@@ NOTE path:line short description` on its own line. Be concise and concrete. Cite code as `path:line` (repo-relative) so the user can jump to it. \
Each user message may end with an [IDE context] block describing what the user is currently looking at."
    )
}

pub fn spawn(
    cfg: Config,
    root: PathBuf,
    base: Base,
    mut msgs: Vec<Value>,
    tx: Sender<Ev>,
    cancel: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(240)))
            .http_status_as_error(false)
            .build()
            .into();
        let url = format!("{}/chat/completions", cfg.base_url);
        for step in 0..MAX_STEPS {
            if cancel.load(Ordering::Relaxed) {
                let _ = tx.send(Ev::Err("cancelled".into()));
                return;
            }
            let body = json!({"model": cfg.model, "messages": msgs, "tools": tools::specs()});
            let mut req = agent.post(&url).header("Content-Type", "application/json");
            if !cfg.api_key.is_empty() {
                req = req.header("Authorization", format!("Bearer {}", cfg.api_key));
            }
            let mut resp = match req.send_json(&body) {
                Ok(r) => r,
                Err(e) => {
                    let _ = tx.send(Ev::Err(format!("request failed: {e}")));
                    return;
                }
            };
            let status = resp.status().as_u16();
            let v: Value = match resp.body_mut().read_json() {
                Ok(v) => v,
                Err(e) => {
                    let _ = tx.send(Ev::Err(format!("bad response (HTTP {status}): {e}")));
                    return;
                }
            };
            if status >= 400 {
                let m = v["error"]["message"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| v.to_string());
                let _ = tx.send(Ev::Err(format!("HTTP {status}: {m}")));
                return;
            }
            let msg = v["choices"][0]["message"].clone();
            if msg.is_null() {
                let _ = tx.send(Ev::Err("empty response from model".into()));
                return;
            }
            if let Some(t) = msg["content"].as_str().filter(|t| !t.trim().is_empty()) {
                let _ = tx.send(Ev::Text(t.to_string()));
            }
            let calls = msg["tool_calls"].as_array().cloned().unwrap_or_default();
            // keep only the fields every OpenAI-compatible server accepts back
            let mut keep = json!({"role": "assistant", "content": msg["content"]});
            if !calls.is_empty() {
                keep["tool_calls"] = Value::Array(calls.clone());
            }
            msgs.push(keep);
            if calls.is_empty() {
                let _ = tx.send(Ev::Done(msgs));
                return;
            }
            for c in calls {
                let name = c["function"]["name"].as_str().unwrap_or("").to_string();
                let args: Value = c["function"]["arguments"]
                    .as_str()
                    .and_then(|a| serde_json::from_str(a).ok())
                    .unwrap_or_else(|| json!({}));
                let _ = tx.send(Ev::Tool(tools::label(&name, &args)));
                let out = tools::run(&root, &name, &args, &base);
                msgs.push(json!({"role": "tool", "tool_call_id": c["id"], "content": out}));
            }
            if step == MAX_STEPS - 1 {
                let _ = tx.send(Ev::Text(format!("(stopped after {MAX_STEPS} tool rounds)")));
                let _ = tx.send(Ev::Done(msgs));
                return;
            }
        }
    });
}
