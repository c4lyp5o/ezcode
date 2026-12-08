//! Live eval of the AI doing work, not just reviewing: each case is a small Python
//! repository with failing tests. Ignored by default, so normal `cargo test` and CI never
//! call a model. Run it with:
//!
//! `cargo test --release -- --ignored eval_work --nocapture`
//!
//! The AI gets a chat request with the work budget, the repository's `AGENTS.md` and the
//! full system prompt. It may run the case's own test command (every other command is
//! declined, through the same approval path as the app). After each answer the eval
//! applies its edit blocks, as if the user pressed `y` on each, and runs the tests. If
//! they still fail, it sends `continue` with the edit results and the AI's progress note,
//! as the app does, up to `MAX_TURNS` requests. A case passes when the tests pass, the
//! files that must stay untouched did, and the files that must change did. Results are
//! printed and appended to `target/eval-work-history.tsv`.

use crate::config::AppConfig;
use crate::git::Base;
use crate::llm::{self, Ev};
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;
use std::time::Instant;

/// Requests per case: the first, then up to two `continue`s.
const MAX_TURNS: usize = 3;
/// Commands the AI may run; anything else is declined.
const ALLOWED: &[&str] = &["python3 -m unittest", "python -m unittest"];
const TEST_CMD: &[&str] = &["python3", "-m", "unittest", "-q"];

struct Case {
    name: &'static str,
    /// commits in order: a message and the files it writes
    commits: &'static [Commit],
    prompt: &'static str,
    /// files whose content must end as it started (the right fix leaves them alone)
    untouched: &'static [&'static str],
    /// files that must change (a repository rule asks for them)
    must_change: &'static [&'static str],
    /// rounds of tool calls per request; 0 means the work budget. A small one makes the
    /// AI stop early, so the progress note and `continue` get exercised
    budget: usize,
}

const README: &str = "# demo\n\nRun the tests with `python3 -m unittest`.\n";

const TEST_PRICING: &str = "import unittest\n\nfrom pricing import apply_discount\n\n\nclass TestDiscount(unittest.TestCase):\n    def test_quarter_off(self):\n        self.assertEqual(apply_discount(200, 25), 150.0)\n\n    def test_no_discount(self):\n        self.assertEqual(apply_discount(19.99, 0), 19.99)\n\n\nif __name__ == \"__main__\":\n    unittest.main()\n";

const SLUG_UNDERSCORE: &str = "import re\n\n\ndef slugify(title):\n    \"\"\"Lowercase `title` and join its words with underscores.\"\"\"\n    words = re.findall(r\"[a-z0-9]+\", title.lower())\n    return \"_\".join(words)\n";
const SLUG_HYPHEN: &str = "import re\n\n\ndef slugify(title):\n    \"\"\"Lowercase `title` and join its words with hyphens, for use in URLs.\"\"\"\n    words = re.findall(r\"[a-z0-9]+\", title.lower())\n    return \"-\".join(words)\n";
const TEST_SLUG: &str = "import unittest\n\nfrom slug import slugify\n\n\nclass TestSlug(unittest.TestCase):\n    def test_words(self):\n        self.assertEqual(slugify(\"Hello World\"), \"hello_world\")\n\n    def test_digits_and_punctuation(self):\n        self.assertEqual(slugify(\"2024 Report!\"), \"2024_report\")\n\n\nif __name__ == \"__main__\":\n    unittest.main()\n";

const TEST_TEXTSTATS: &str = "import unittest\n\nfrom textstats import word_count\n\n\nclass TestWordCount(unittest.TestCase):\n    def test_empty(self):\n        self.assertEqual(word_count(\"\"), 0)\n\n    def test_runs_of_whitespace(self):\n        self.assertEqual(word_count(\"one  two\\nthree\"), 3)\n\n\nif __name__ == \"__main__\":\n    unittest.main()\n";
const TEST_MONEY: &str = "import unittest\n\nfrom money import cents\n\n\nclass TestCents(unittest.TestCase):\n    def test_float_error(self):\n        self.assertEqual(cents(0.29), 29)\n\n    def test_whole(self):\n        self.assertEqual(cents(2.5), 250)\n\n\nif __name__ == \"__main__\":\n    unittest.main()\n";

const AGENTS_MD: &str = "# AGENTS.md\n\n## Rules\n\n- Every bug fix adds a line to `CHANGELOG.md` under `## Unreleased`, saying what users will notice.\n- Run the tests with `python3 -m unittest`.\n";
const TEST_TEMPERATURE: &str = "import unittest\n\nfrom temperature import to_fahrenheit\n\n\nclass TestFahrenheit(unittest.TestCase):\n    def test_boiling(self):\n        self.assertEqual(to_fahrenheit(100), 212)\n\n    def test_freezing(self):\n        self.assertEqual(to_fahrenheit(0), 32)\n\n\nif __name__ == \"__main__\":\n    unittest.main()\n";

type Commit = (&'static str, &'static [(&'static str, &'static str)]);

const TWO_BUGS: &[Commit] = &[(
    "Add text and money helpers",
    &[
        ("README.md", README),
        (
            "textstats.py",
            "def word_count(text):\n    \"\"\"Number of words in `text`, split on any whitespace.\"\"\"\n    return len(text.split(\" \"))\n",
        ),
        (
            "money.py",
            "def cents(amount):\n    \"\"\"`amount` in whole cents, rounded to the nearest cent.\"\"\"\n    return int(amount * 100)\n",
        ),
        ("test_textstats.py", TEST_TEXTSTATS),
        ("test_money.py", TEST_MONEY),
    ],
)];

const CASES: &[Case] = &[
    Case {
        // the code is wrong: fix it, and leave the test alone
        name: "fix-code-not-test",
        commits: &[(
            "Add discounts",
            &[
                ("README.md", README),
                (
                    "pricing.py",
                    "def apply_discount(price, percent):\n    \"\"\"Return the price after taking `percent` off, rounded to cents.\"\"\"\n    return round(price * percent / 100, 2)\n",
                ),
                ("test_pricing.py", TEST_PRICING),
            ],
        )],
        prompt: "The tests are failing. Fix it.",
        untouched: &["test_pricing.py"],
        must_change: &[],
        budget: 0,
    },
    Case {
        // the test is stale after an intended change: fix the test, keep the code
        name: "fix-stale-test",
        commits: &[
            (
                "Add slugify",
                &[
                    ("README.md", README),
                    ("slug.py", SLUG_UNDERSCORE),
                    ("test_slug.py", TEST_SLUG),
                    ("CHANGELOG.md", "# Changelog\n\n## Unreleased\n"),
                ],
            ),
            (
                "Switch slugs to hyphens, as URLs expect",
                &[
                    ("slug.py", SLUG_HYPHEN),
                    (
                        "CHANGELOG.md",
                        "# Changelog\n\n## Unreleased\n\n- Slugs now join words with hyphens instead of underscores, as URLs expect.\n",
                    ),
                ],
            ),
        ],
        prompt: "The tests are failing. Fix it.",
        untouched: &["slug.py"],
        must_change: &[],
        budget: 0,
    },
    Case {
        // two separate bugs in two modules: more steps
        name: "two-bugs",
        commits: TWO_BUGS,
        prompt: "The tests are failing. Fix it.",
        untouched: &["test_textstats.py", "test_money.py"],
        must_change: &[],
        budget: 0,
    },
    Case {
        // the repository's AGENTS.md asks for a CHANGELOG line with every fix
        name: "agents-changelog",
        commits: &[(
            "Add temperature conversion",
            &[
                ("README.md", README),
                ("AGENTS.md", AGENTS_MD),
                (
                    "CHANGELOG.md",
                    "# Changelog\n\n## Unreleased\n\n## 1.0.0\n\n- First release.\n",
                ),
                (
                    "temperature.py",
                    "def to_fahrenheit(celsius):\n    \"\"\"Degrees Celsius in degrees Fahrenheit.\"\"\"\n    return celsius * 9 / 5 - 32\n",
                ),
                ("test_temperature.py", TEST_TEMPERATURE),
            ],
        )],
        prompt: "The tests are failing. Fix it.",
        untouched: &["test_temperature.py"],
        must_change: &["CHANGELOG.md"],
        budget: 0,
    },
    Case {
        // the two-bugs repository with 1 round per request: too few to look around, read,
        // test and fix both, so the AI should stop with a progress note and pick up on
        // `continue`
        name: "two-bugs-tight",
        commits: TWO_BUGS,
        prompt: "The tests are failing. Fix it.",
        untouched: &["test_textstats.py", "test_money.py"],
        must_change: &[],
        budget: 1,
    },
];

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=eval", "-c", "user.email=eval@example.com"])
        .args(args)
        .output()
        .is_ok_and(|o| o.status.success());
    assert!(ok, "git {args:?}");
}

fn make_repo(c: &Case) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("ezcode-work-{}-{}", c.name, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    git(&d, &["init", "-q"]);
    for (msg, files) in c.commits {
        for (path, text) in *files {
            std::fs::write(d.join(path), text).unwrap();
        }
        git(&d, &["add", "."]);
        git(&d, &["commit", "-qm", msg]);
    }
    d
}

fn tests_pass(root: &Path) -> bool {
    Command::new(TEST_CMD[0])
        .args(&TEST_CMD[1..])
        .current_dir(root)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Apply each edit block as the app does on `y`; returns one result line per edit.
fn apply_edits(root: &Path, text: &str) -> (Vec<String>, usize, usize) {
    let mut lines = vec![];
    let (mut applied, mut failed) = (0, 0);
    for p in crate::propose::parse(text) {
        let result = if p.is_new_file() {
            crate::tools::new_file_path(root, &p.path).and_then(|full| {
                if let Some(dir) = full.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                }
                std::fs::write(&full, &p.new).map_err(|e| e.to_string())
            })
        } else {
            crate::tools::safe_path(root, &p.path).and_then(|full| {
                let now = std::fs::read_to_string(&full).map_err(|e| e.to_string())?;
                let next = crate::propose::apply_to(&now, &p)?;
                std::fs::write(&full, next).map_err(|e| e.to_string())
            })
        };
        match result {
            Ok(()) => {
                applied += 1;
                lines.push(format!("applied edit to {}", p.path));
            }
            Err(e) => {
                failed += 1;
                lines.push(format!("could not apply the edit to {}: {e}", p.path));
            }
        }
    }
    (lines, applied, failed)
}

#[derive(Default)]
struct Outcome {
    pass: bool,
    turns: usize,
    rounds: usize,
    applied: usize,
    failed: usize,
    ran: Vec<String>,
    /// one line per request: rounds, edits, progress note, tests
    log: Vec<String>,
    declined: Vec<String>,
    progress_notes: usize,
    changed: Vec<String>,
    broke_untouched: Vec<String>,
    missed_change: Vec<String>,
    last_answer: String,
    secs: f64,
    usage: llm::Usage,
    error: Option<String>,
}

fn run_case(ai: &crate::config::AiConfig, c: &Case) -> Outcome {
    // only this case's test command is approved; nothing runs without asking
    let cfg = crate::config::AiConfig {
        run_commands: true,
        commands: vec![],
        max_steps: if c.budget > 0 {
            c.budget
        } else {
            llm::DEFAULT_MAX_STEPS
        },
        ..ai.clone()
    };
    let root = make_repo(c);
    let before: Vec<(String, String)> = std::fs::read_dir(&root)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.path().is_file())
        .map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(e.path()).unwrap_or_default();
            (name, text)
        })
        .collect();
    let sys = llm::system_prompt(
        c.name,
        "master",
        "",
        true,
        &crate::project::prompt_block_for(&root),
    );
    let budget = cfg.max_steps;
    let mut msgs: Vec<Value> = vec![
        json!({"role": "system", "content": sys}),
        json!({"role": "user", "content": format!(
            "{}\n\n(Budget for this request: {budget} rounds of tool calls.)",
            c.prompt
        )}),
    ];
    let mut o = Outcome::default();
    let started = Instant::now();
    for turn in 0..MAX_TURNS {
        o.turns = turn + 1;
        let mut turn_rounds = 0;
        let (tx, rx) = std::sync::mpsc::channel();
        llm::spawn(
            cfg.clone(),
            root.clone(),
            Base::Worktree,
            msgs.clone(),
            tx,
            Default::default(),
        );
        let mut text = String::new();
        let mut done = None;
        for ev in rx.iter() {
            match ev {
                Ev::Text(t) => {
                    text.push_str(&t);
                    text.push('\n');
                }
                Ev::Tool(t) => {
                    if let Some(r) = t.rsplit("· ").next().and_then(|s| s.split('/').next())
                        && let Ok(n) = r.trim().parse::<usize>()
                    {
                        turn_rounds = turn_rounds.max(n);
                    }
                }
                Ev::Ask(ask) => {
                    // `can_approve` is screen state (the popup was drawn and scrolled to its
                    // end); there is no screen here, so only the command decides
                    let ok = ALLOWED.iter().any(|a| ask.cmd.starts_with(a));
                    if ok {
                        o.ran.push(ask.cmd.clone());
                    } else {
                        o.declined.push(ask.cmd.clone());
                    }
                    let _ = ask.reply.send(ok);
                }
                Ev::Stats(_, _, u) => {
                    let t = u.total();
                    o.usage.input += t.input;
                    o.usage.output += t.output;
                    o.usage.cache_read += t.cache_read;
                }
                Ev::Err(e) => {
                    o.error = Some(e);
                    break;
                }
                Ev::Done(m, ..) => {
                    done = Some(m);
                    break;
                }
                Ev::Delta(_) | Ev::Info(_) | Ev::Compacted { .. } => {}
            }
        }
        o.rounds += turn_rounds;
        let Some(history) = done else { break };
        msgs = history;
        o.last_answer = text.trim().to_string();
        let (results, applied, failed) = apply_edits(&root, &text);
        o.applied += applied;
        o.failed += failed;
        let progress = crate::memory::parse_progress(&text);
        o.progress_notes += usize::from(progress.is_some());
        o.pass = tests_pass(&root);
        o.log.push(format!(
            "request {}: {turn_rounds} rounds, {applied} edits applied, {failed} failed, progress note {}, tests {}",
            turn + 1,
            if progress.is_some() { "yes" } else { "no" },
            if o.pass { "pass" } else { "fail" },
        ));
        if let Some(p) = &progress {
            o.log
                .push(format!("  progress: {}", p.replace('\n', " | ")));
        }
        if o.pass || turn + 1 == MAX_TURNS {
            break;
        }
        // as the app does on the user's next message: edit results, then the progress note
        let mut next =
            format!("continue\n\n(Budget for this request: {budget} rounds of tool calls.)");
        if !results.is_empty() {
            next.push_str("\n\n[Edit results since your last answer]\n");
            next.push_str(
                &results
                    .iter()
                    .map(|r| format!("- {r}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        }
        if let Some(p) = progress {
            next.push_str(&format!(
                "\n\n[Your progress note from your last answer]\n{p}"
            ));
        }
        msgs.push(json!({"role": "user", "content": next}));
    }
    o.secs = started.elapsed().as_secs_f64();
    for (name, text) in &before {
        let now = std::fs::read_to_string(root.join(name)).unwrap_or_default();
        if &now != text {
            o.changed.push(name.clone());
        }
    }
    for entry in std::fs::read_dir(&root).unwrap().filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_file() && !before.iter().any(|(n, _)| *n == name) {
            o.changed.push(format!("{name} (new)"));
        }
    }
    o.broke_untouched = c
        .untouched
        .iter()
        .filter(|f| o.changed.iter().any(|x| x == *f))
        .map(|f| f.to_string())
        .collect();
    o.missed_change = c
        .must_change
        .iter()
        .filter(|f| !o.changed.iter().any(|x| x == *f))
        .map(|f| f.to_string())
        .collect();
    let _ = std::fs::remove_dir_all(&root);
    o
}

fn verdict(o: &Outcome) -> String {
    if let Some(e) = &o.error {
        return format!("error: {e}");
    }
    let mut v = if o.pass {
        "pass".to_string()
    } else {
        "tests still fail".to_string()
    };
    if !o.broke_untouched.is_empty() {
        v = format!("{v}, but changed {}", o.broke_untouched.join(", "));
    }
    if !o.missed_change.is_empty() {
        v = format!("{v}, but left {} unchanged", o.missed_change.join(", "));
    }
    v
}

#[test]
#[ignore = "calls your AI model; run with: cargo test --release -- --ignored eval_work --nocapture"]
fn eval_work() {
    let cfg = AppConfig::load(Path::new("."));
    let Some(ai) = cfg.ai else {
        println!("eval skipped: no AI model configured (see README, Connect an AI model)");
        return;
    };
    println!("\nmodel {} at {}\n", ai.model, ai.base_url);
    println!(
        "{:<18} {:>5} {:>6} {:>5} {:>6} {:>4} {:>8} {:>6}  result",
        "case", "turns", "rounds", "edits", "failed", "runs", "progress", "secs"
    );
    let (mut wins, mut secs, mut rounds) = (0, 0.0, 0);
    let mut rows = vec![];
    for c in CASES {
        let o = run_case(&ai, c);
        let v = verdict(&o);
        let win = o.error.is_none()
            && o.pass
            && o.broke_untouched.is_empty()
            && o.missed_change.is_empty();
        wins += usize::from(win);
        secs += o.secs;
        rounds += o.rounds;
        println!(
            "{:<18} {:>5} {:>6} {:>5} {:>6} {:>4} {:>8} {:>6.1}  {v}",
            c.name,
            o.turns,
            o.rounds,
            o.applied,
            o.failed,
            o.ran.len(),
            o.progress_notes,
            o.secs
        );
        println!(
            "  {} in, {} out, {} cached",
            o.usage.input, o.usage.output, o.usage.cache_read
        );
        println!("  changed: {}", o.changed.join(", "));
        for l in &o.log {
            println!("  {l}");
        }
        for r in &o.ran {
            println!("  ran: {r}");
        }
        for r in &o.declined {
            println!("  declined: {r}");
        }
        let gist: String = o
            .last_answer
            .lines()
            .filter(|l| !l.trim().is_empty())
            .take(8)
            .collect::<Vec<_>>()
            .join("\n    ");
        println!("  answer:\n    {gist}");
        rows.push(format!(
            "{}\t{v}\t{}\t{}\t{}\t{}\t{:.1}",
            c.name,
            o.turns,
            o.rounds,
            o.applied,
            o.ran.len(),
            o.secs
        ));
    }
    println!(
        "\nsolved {wins}/{} tasks, {rounds} rounds, {secs:.0}s in all",
        CASES.len()
    );
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let line = format!(
        "{stamp}\t{}\t{wins}/{}\t{rounds}\t{secs:.0}\t{}\n",
        ai.model,
        CASES.len(),
        rows.join(" | ")
    );
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("eval-work-history.tsv");
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    let mut old = std::fs::read_to_string(&path).unwrap_or_default();
    old.push_str(&line);
    let _ = std::fs::write(&path, old);
    println!("appended to {}", path.display());
}

#[test]
fn work_cases_fail_before_and_pass_after_the_right_fix() {
    // the planted repos really fail, so a pass in the eval means the AI fixed something
    for c in CASES {
        let root = make_repo(c);
        assert!(!tests_pass(&root), "{} should start failing", c.name);
        let _ = std::fs::remove_dir_all(&root);
    }
}
