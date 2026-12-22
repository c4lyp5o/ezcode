//! When the model endpoint is an ezllm gateway, ezcode uses what it knows: the
//! model's context window and effort levels, an id for every request, and what
//! this run of ezcode has cost. Against any other endpoint nothing here sends a
//! byte beyond one handshake. The wire is ezllm's docs/API.md, "Apps that know
//! ezllm".
use crate::config::AiConfig;
use serde_json::Value;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// The response header that carries ezllm's id for a request.
pub const CALL_HEADER: &str = "x-ezllm-call";

/// What the gateway said about the models this key may use.
#[derive(Debug, Default)]
pub struct Ezllm {
    pub cards: HashMap<String, Card>,
}

/// One model or combo, as ezllm describes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    /// The context window the operator declared; None when not set.
    pub context: Option<usize>,
    /// The effort levels ezllm learned the model takes; None when unknown.
    pub efforts: Option<Vec<String>>,
    /// The model can't run without reasoning.
    pub effort_required: bool,
}

type Key = (String, u64);

/// One answer per endpoint and key for the life of the process.
static FOUND: Mutex<Vec<(Key, Option<Arc<Ezllm>>)>> = Mutex::new(Vec::new());
/// What this run of ezcode has cost on ezllm, as of the last AI run: USD, calls.
static SPENT: Mutex<Option<(Option<f64>, u64)>> = Mutex::new(None);

thread_local! {
    /// ezllm's id for the last request this thread sent.
    static LAST_CALL: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn key(cfg: &AiConfig) -> Key {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    cfg.api_key.hash(&mut h);
    (cfg.base_url.trim_end_matches('/').to_string(), h.finish())
}

/// The gateway, if the endpoint is one. Asks once per endpoint and key; the
/// first call waits for the handshake (a few seconds at most).
pub fn found(cfg: &AiConfig) -> Option<Arc<Ezllm>> {
    let k = key(cfg);
    if let Some((_, v)) = lock(&FOUND).iter().find(|(c, _)| *c == k) {
        return v.clone();
    }
    // No answer at all (the endpoint is down) is asked again next time.
    let v = detect(cfg)?.map(Arc::new);
    let mut found = lock(&FOUND);
    if !found.iter().any(|(c, _)| *c == k) {
        found.push((k, v.clone()));
    }
    v
}

/// The gateway, if the handshake already found one. Never waits.
pub fn known(cfg: &AiConfig) -> Option<Arc<Ezllm>> {
    let k = key(cfg);
    lock(&FOUND)
        .iter()
        .find(|(c, _)| *c == k)
        .and_then(|(_, v)| v.clone())
}

fn known_card(cfg: &AiConfig) -> Option<Card> {
    known(cfg)?.cards.get(&cfg.model).cloned()
}

/// The model's context window: the one the user set, else the one ezllm
/// declares for it, else the default.
pub fn context(cfg: &AiConfig) -> usize {
    if cfg.context_set {
        return cfg.context;
    }
    known_card(cfg)
        .and_then(|c| c.context)
        .map_or(cfg.context, |n| {
            n.clamp(crate::llm::MIN_CONTEXT, crate::llm::MAX_CONTEXT)
        })
}

/// The effort to send: `want` if the model takes it, else the nearest level it
/// takes. Unchanged when ezllm doesn't know the model's levels.
pub fn effort(cfg: &AiConfig, want: &str) -> String {
    known_card(cfg)
        .and_then(|c| {
            c.efforts
                .as_deref()
                .and_then(|v| pick_effort(want, v, c.effort_required))
        })
        .unwrap_or_else(|| want.to_string())
}

/// This run of ezcode: every request of it carries the same id.
pub fn session() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        format!("ezcode-{:x}-{:x}", nanos, std::process::id())
    })
}

pub fn app() -> String {
    format!("ezcode/{}", env!("CARGO_PKG_VERSION"))
}

/// Labels a request for ezllm: which app sent it, and this run of ezcode.
/// Nothing for an endpoint that isn't ezllm.
pub fn tag<B>(req: ureq::RequestBuilder<B>, cfg: &AiConfig) -> ureq::RequestBuilder<B> {
    LAST_CALL.with(|c| *c.borrow_mut() = None);
    if known(cfg).is_none() {
        return req;
    }
    req.header("X-Ezllm-App", &app())
        .header("X-Ezllm-Session", session())
}

/// Keeps ezllm's id for the request this thread just sent.
pub fn note_call<B>(resp: &ureq::http::Response<B>) {
    let id = resp
        .headers()
        .get(CALL_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    LAST_CALL.with(|c| *c.borrow_mut() = id);
}

/// An error, with ezllm's id for the request that failed, so it can be found
/// on ezllm's Requests page.
pub fn with_call(error: String) -> String {
    match LAST_CALL.with(|c| c.borrow().clone()) {
        Some(id) if error != "cancelled" => format!("{error} (ezllm call {id})"),
        _ => error,
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(4)))
        .http_status_as_error(false)
        .build()
        .into()
}

fn get(cfg: &AiConfig, path: &str) -> Option<(u16, Value)> {
    let url = format!("{}/{path}", cfg.base_url.trim_end_matches('/'));
    let mut req = agent().get(&url);
    if !cfg.api_key.is_empty() {
        req = req.header("Authorization", format!("Bearer {}", cfg.api_key));
    }
    let mut resp = req.call().ok()?;
    let status = resp.status().as_u16();
    let text = resp.body_mut().read_to_string().ok()?;
    Some((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
}

/// Tests' fake models answer only the requests they expect, so the handshake
/// goes only to the ones a test lists here.
#[cfg(test)]
pub static ASKED_IN_TESTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Is the endpoint ezllm? None when it didn't answer at all.
fn detect(cfg: &AiConfig) -> Option<Option<Ezllm>> {
    #[cfg(test)]
    if !lock(&ASKED_IN_TESTS)
        .iter()
        .any(|u| u == cfg.base_url.trim_end_matches('/'))
    {
        return Some(None);
    }
    let (status, hello) = get(cfg, "ezllm")?;
    if status != 200 || hello["api"].as_u64() != Some(1) {
        return Some(None);
    }
    let mut ez = Ezllm::default();
    if let Some((200, models)) = get(cfg, "ezllm/models") {
        ez.cards = parse_cards(&models);
    }
    Some(Some(ez))
}

pub fn parse_cards(models: &Value) -> HashMap<String, Card> {
    let mut cards = HashMap::new();
    for m in models["data"].as_array().into_iter().flatten() {
        let Some(id) = m["id"].as_str() else { continue };
        let efforts = m["reasoning"]["values"]
            .as_array()
            .map(|v| {
                v.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_lowercase)
                    .collect::<Vec<_>>()
            })
            .filter(|v| !v.is_empty());
        cards.insert(
            id.to_string(),
            Card {
                context: m["context_size"]
                    .as_u64()
                    .map(|n| n as usize)
                    .filter(|&n| n > 0),
                efforts,
                effort_required: m["reasoning"]["required"].as_bool().unwrap_or(false),
            },
        );
    }
    cards
}

/// Effort levels from least to most. "none" and "off" come before every
/// level, so a model that takes them never gets one by rounding down.
const ORDER: [&str; 8] = [
    "none", "off", "minimal", "low", "medium", "high", "xhigh", "max",
];

/// The effort to send, given the levels the model takes: the one set if it is
/// there, else the nearest one below it, else the lowest one above it. A
/// model that needs reasoning never gets "none" or "off".
pub fn pick_effort(set: &str, takes: &[String], required: bool) -> Option<String> {
    let rank = |e: &str| ORDER.iter().position(|o| o.eq_ignore_ascii_case(e));
    let usable: Vec<&String> = takes
        .iter()
        .filter(|e| !(required && rank(e).is_some_and(|r| r < 2)))
        .collect();
    if let Some(e) = usable.iter().find(|e| e.eq_ignore_ascii_case(set)) {
        return Some(e.to_string());
    }
    let want = rank(set)?;
    let ranked = |below: bool| {
        usable
            .iter()
            .filter_map(|e| rank(e).map(|r| (r, *e)))
            .filter(move |(r, _)| if below { *r < want } else { *r > want })
    };
    ranked(true)
        .max_by_key(|(r, _)| *r)
        .or_else(|| ranked(false).min_by_key(|(r, _)| *r))
        .map(|(_, e)| e.clone())
}

/// Asks ezllm what this run of ezcode has cost so far, for the AI panel.
pub fn refresh_spent(cfg: &AiConfig) {
    if known(cfg).is_none() {
        return;
    }
    if let Some((200, s)) = get(cfg, &format!("ezllm/sessions/{}", session())) {
        *lock(&SPENT) = Some((s["cost_usd"].as_f64(), s["calls"].as_u64().unwrap_or(0)));
    }
}

/// `ezllm $0.42`, or `ezllm` before the first run or on unpriced models.
/// None when the endpoint isn't ezllm.
pub fn label(cfg: &AiConfig) -> Option<String> {
    known(cfg)?;
    Some(match *lock(&SPENT) {
        Some((Some(usd), _)) => format!("ezllm {}", money(usd)),
        _ => "ezllm".into(),
    })
}

pub fn money(usd: f64) -> String {
    if usd < 0.01 {
        format!("${usd:.4}")
    } else {
        format!("${usd:.2}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn effort_is_the_one_set_or_the_nearest_the_model_takes() {
        let takes = s(&["none", "low", "high"]);
        assert_eq!(pick_effort("high", &takes, false).as_deref(), Some("high"));
        assert_eq!(pick_effort("medium", &takes, false).as_deref(), Some("low"));
        assert_eq!(pick_effort("xhigh", &takes, false).as_deref(), Some("high"));
        assert_eq!(
            pick_effort("minimal", &s(&["low", "high"]), false).as_deref(),
            Some("low")
        );
        assert_eq!(pick_effort("none", &takes, true).as_deref(), Some("low"));
        assert_eq!(pick_effort("unheard-of", &takes, false), None);
    }

    #[test]
    fn cards_read_what_ezllm_sends() {
        let cards = parse_cards(&json!({"data": [
            {"id": "acme/glm", "context_size": 200000, "reasoning": {"values": ["none", "HIGH"], "required": false}},
            {"id": "coder", "context_size": null, "reasoning": null},
        ]}));
        assert_eq!(
            cards["acme/glm"],
            Card {
                context: Some(200_000),
                efforts: Some(s(&["none", "high"])),
                effort_required: false
            }
        );
        assert_eq!(cards["coder"], Card::default());
    }

    #[test]
    fn an_endpoint_that_doesnt_answer_is_asked_again() {
        let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", dead.local_addr().unwrap());
        drop(dead);
        lock(&ASKED_IN_TESTS).push(url.clone());
        let cfg = AiConfig {
            base_url: url,
            api_key: String::new(),
            model: "m".into(),
            read_secrets: false,
            max_steps: 1,
            prompt_cache: false,
            max_output_tokens: None,
            reasoning_effort: None,
            run_commands: false,
            commands: vec![],
            timeout_secs: 30,
            context: crate::llm::DEFAULT_CONTEXT,
            context_set: false,
            compact_at: crate::llm::DEFAULT_COMPACT_AT,
        };
        assert!(found(&cfg).is_none());
        assert!(
            !lock(&FOUND).iter().any(|(k, _)| *k == key(&cfg)),
            "not kept as a plain endpoint"
        );
    }

    #[test]
    fn one_session_per_run() {
        assert_eq!(session(), session());
        assert!(session().starts_with("ezcode-") && session().len() <= 128);
    }
}
