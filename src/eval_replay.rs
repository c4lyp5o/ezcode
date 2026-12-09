//! Live eval on ezcode's own history: each case is a past fix. The repository is cloned
//! to a temporary folder at the commit before the fix, with only the fix's new tests
//! added, so those tests fail; later history is removed so the fix cannot be looked up.
//! The AI is asked to make the tests pass, as in `eval_work`. Ignored by default. Run it
//! with:
//!
//! `cargo test --release -- --ignored eval_replay --nocapture`
//!
//! A case passes when the whole `cargo test` suite passes and every test line the fix
//! added is still there. Builds share `target/eval-replay`, so dependencies compile once.
//! `EZCODE_EVAL_PREFLIGHT=1` only checks the cases: that each fails as set up and
//! passes with the real fix, without calling a model. `EZCODE_EVAL_CASE=943f994,a7dc0bb`
//! runs only the cases whose fix starts with one of those. Results are appended to
//! `target/eval-replay-history.tsv`.

use crate::config::AppConfig;
use crate::eval_work::{Drive, drive, git};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Commands the AI may run, directly or with `check_edits`.
const ALLOWED: &[&str] = &[
    "cargo test",
    "cargo check",
    "cargo build",
    "cargo clippy",
    "cargo fmt --check",
];

struct Case {
    /// the fix commit
    fix: &'static str,
    /// what it fixed, for the report
    about: &'static str,
}

const CASES: &[Case] = &[
    Case {
        fix: "f51e3c0",
        about: "empty config values count as not set",
    },
    Case {
        fix: "990a59a",
        about: "AI edits that differ only in whitespace apply",
    },
    Case {
        fix: "309dc82",
        about: "a failed rename discard is reported",
    },
    Case {
        fix: "7d98517",
        about: "/clear also clears the conversation summary",
    },
    Case {
        fix: "c82543f",
        about: "dropped tool results are not called already seen",
    },
    Case {
        fix: "742b4a2",
        about: "docker runs the AI could not stop are refused",
    },
    Case {
        fix: "a7dc0bb",
        about: "only rejected fields are remembered, not rejected values",
    },
    Case {
        fix: "943f994",
        about: "the end of command output survives a cut tool batch",
    },
    Case {
        fix: "e46121b",
        about: "every tool call is answered when a read-only tool panics",
    },
    Case {
        fix: "879003f",
        about: "response usage is counted once",
    },
    Case {
        fix: "1766f8d",
        about: "compaction is committed as a recoverable checkpoint",
    },
    Case {
        fix: "e63f825",
        about: "confirmed notes are followed and the summary is fenced as data",
    },
    Case {
        fix: "3bc2539",
        about: "the review diff survives trimming a turn's tool output",
    },
    Case {
        fix: "0294a1b",
        about: "edits copied from an escaped read apply",
    },
];

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

const OLD_POLICY_REPO: &str = "        let d = std::env::current_dir()
            .unwrap()
            .join(\"target\")
            .join(\"policy-test-repo\");
";
const NEW_POLICY_REPO: &str =
    "        let base = std::env::var_os(\"CARGO_TARGET_DIR\").map(PathBuf::from);
        let base = base.unwrap_or_else(|| std::env::current_dir().unwrap().join(\"target\"));
        let base = base.canonicalize().unwrap_or(base);
        let d = base.join(\"policy-test-repo\");
";

fn out(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git");
    assert!(o.status.success(), "git {args:?}");
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn is_test_file(path: &str) -> bool {
    path.ends_with("tests.rs") || path.contains("/tests/")
}

/// The first line (0-based) of the `#[cfg(test)] mod tests` block, or the end.
fn test_block_start(text: &str) -> usize {
    let lines: Vec<&str> = text.lines().collect();
    (0..lines.len())
        .find(|&i| {
            lines[i].trim() == "#[cfg(test)]"
                && lines[i + 1..]
                    .iter()
                    .find(|l| !l.trim().is_empty())
                    .is_some_and(|l| l.trim_start().starts_with("mod tests"))
        })
        .unwrap_or(lines.len())
}

/// One `-U0` hunk: old start and count, the lines it removes and adds, and where its
/// new lines start (1-based).
struct Hunk {
    old_start: usize,
    old_count: usize,
    new_start: usize,
    added: Vec<String>,
}

fn hunks(diff: &str) -> Vec<Hunk> {
    let range = |s: &str| {
        let (a, b) = s.split_once(',').unwrap_or((s, "1"));
        (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap())
    };
    let mut out: Vec<Hunk> = vec![];
    for l in diff.lines() {
        if let Some(h) = l.strip_prefix("@@ -") {
            let mut parts = h.split(' ');
            let (old_start, old_count) = range(parts.next().unwrap());
            let (new_start, _) = range(parts.next().unwrap().trim_start_matches('+'));
            out.push(Hunk {
                old_start,
                old_count,
                new_start,
                added: vec![],
            });
        } else if let Some(h) = out.last_mut()
            && let Some(add) = l.strip_prefix('+')
            && !l.starts_with("+++")
        {
            h.added.push(add.to_string());
        }
    }
    out
}

/// Apply `-U0` hunks (in any order) to `old`, bottom up so earlier positions hold.
fn apply_hunks(old: &str, mut hs: Vec<&Hunk>) -> String {
    let mut lines: Vec<String> = old.lines().map(str::to_string).collect();
    hs.sort_by_key(|h| std::cmp::Reverse(h.old_start));
    for h in hs {
        // a pure insertion comes after line `old_start`; a change replaces from it
        let at = if h.old_count == 0 {
            h.old_start
        } else {
            h.old_start - 1
        };
        lines.splice(at..at + h.old_count, h.added.iter().cloned());
    }
    let mut text = lines.join("\n");
    if old.ends_with('\n') || old.is_empty() {
        text.push('\n');
    }
    text
}

/// A clone at the commit before `fix`, with the fix's tests added and nothing after it in
/// the history. Returns the folder and the test lines the fix added, per file.
fn set_up(c: &Case) -> (PathBuf, Vec<(String, Vec<String>)>) {
    let src = repo();
    let d = std::env::temp_dir().join(format!("ezcode-replay-{}-{}", c.fix, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let ok = Command::new("git")
        .args(["clone", "-q", "--local", "--no-checkout"])
        .arg(&src)
        .arg(&d)
        .status()
        .is_ok_and(|s| s.success());
    assert!(ok, "git clone");
    let parent = format!("{}^", c.fix);
    git(&d, &["checkout", "-q", "--detach", &parent]);
    git(&d, &["remote", "remove", "origin"]);
    for r in out(&d, &["for-each-ref", "--format=%(refname)"]).lines() {
        git(&d, &["update-ref", "-d", r]);
    }
    git(&d, &["checkout", "-q", "-b", "development"]);
    // older commits build their policy test repository under the current folder, which a
    // check_edits copy puts inside the temp folder; give them today's helper (same length,
    // so the fix's test hunks still line up), committed so it is not part of the task
    let policy = d.join("src/run/policy.rs");
    if let Ok(text) = std::fs::read_to_string(&policy)
        && text.contains(OLD_POLICY_REPO)
    {
        std::fs::write(&policy, text.replace(OLD_POLICY_REPO, NEW_POLICY_REPO)).unwrap();
        git(&d, &["add", "src/run/policy.rs"]);
        git(
            &d,
            &[
                "commit",
                "-qm",
                "test: keep the policy test repository outside the temp folder",
            ],
        );
    }
    git(&d, &["reflog", "expire", "--expire=now", "--all"]);
    git(&d, &["gc", "-q", "--prune=now"]);

    let mut kept = vec![];
    let changed = out(&src, &["diff", "--name-only", &parent, c.fix]);
    for path in changed.lines().filter(|p| p.ends_with(".rs")) {
        let full = d.join(path);
        let after = Command::new("git")
            .arg("-C")
            .arg(&src)
            .args(["show", &format!("{}:{path}", c.fix)])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
        let before = std::fs::read_to_string(&full).unwrap_or_default();
        let diff = out(&src, &["diff", "-U0", &parent, c.fix, "--", path]);
        let all = hunks(&diff);
        let tests: Vec<&Hunk> = if is_test_file(path) {
            all.iter().collect()
        } else {
            let start = after.as_deref().map_or(usize::MAX, test_block_start);
            all.iter().filter(|h| h.new_start > start).collect()
        };
        if tests.is_empty() {
            continue;
        }
        let lines: Vec<String> = tests
            .iter()
            .flat_map(|h| h.added.iter())
            .map(|l| l.trim().to_string())
            .filter(|l| l.len() > 3)
            .collect();
        kept.push((path.to_string(), lines));
        let text = if is_test_file(path) {
            after.unwrap_or_default()
        } else {
            apply_hunks(&before, tests)
        };
        if let Some(p) = full.parent() {
            std::fs::create_dir_all(p).unwrap();
        }
        std::fs::write(&full, text).unwrap();
    }
    let shared = src.join("target").join("eval-replay");
    let _ = std::fs::create_dir_all(&shared);
    #[cfg(unix)]
    let _ = std::os::unix::fs::symlink(&shared, d.join("target"));
    (d, kept)
}

/// `cargo test` in `root`: whether it passed, and the names of the tests that failed (or
/// `build failed`).
fn cargo_test(root: &Path) -> (bool, Vec<String>) {
    let o = Command::new("cargo")
        .args(["test", "--quiet"])
        .current_dir(root)
        .output()
        .expect("cargo");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let mut failed: Vec<String> = text
        .lines()
        .filter_map(|l| l.strip_prefix("---- ")?.split_once(' ').map(|(n, _)| n))
        .map(str::to_string)
        .collect();
    if !o.status.success() && failed.is_empty() {
        failed.push("build failed".into());
    }
    (o.status.success(), failed)
}

/// Whether every test line the fix added is still in its file.
fn tests_kept(root: &Path, kept: &[(String, Vec<String>)]) -> Vec<String> {
    let mut missing = vec![];
    for (path, lines) in kept {
        let text = std::fs::read_to_string(root.join(path)).unwrap_or_default();
        if lines.iter().any(|l| !text.contains(l.as_str())) {
            missing.push(path.clone());
        }
    }
    missing
}

/// The cases to run: all, or those `EZCODE_EVAL_CASE` names by the start of their fix.
fn cases() -> Vec<&'static Case> {
    let only = std::env::var("EZCODE_EVAL_CASE").unwrap_or_default();
    let want: Vec<&str> = only
        .split(',')
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .collect();
    CASES
        .iter()
        .filter(|c| want.is_empty() || want.iter().any(|w| c.fix.starts_with(w)))
        .collect()
}

#[test]
#[ignore = "builds old commits; run with: cargo test --release -- --ignored eval_replay --nocapture"]
fn eval_replay() {
    let preflight = std::env::var_os("EZCODE_EVAL_PREFLIGHT").is_some();
    let cfg = AppConfig::load(Path::new("."));
    let ai = match (cfg.ai, preflight) {
        (Some(ai), _) => Some(crate::eval_work::eval_model(ai)),
        (None, true) => None,
        (None, false) => {
            println!("eval skipped: no AI model configured (see README, Connect an AI model)");
            return;
        }
    };
    if preflight {
        println!("\npreflight: each case must fail as set up and pass with its real fix\n");
        for c in cases() {
            let (d, kept) = set_up(c);
            let (pass, failed) = cargo_test(&d);
            // the real fix: every Rust file as the fix commit left it
            let src = repo();
            let files = out(
                &src,
                &["diff", "--name-only", &format!("{}^", c.fix), c.fix],
            );
            for path in files.lines().filter(|p| p.ends_with(".rs")) {
                let show = Command::new("git")
                    .arg("-C")
                    .arg(&src)
                    .args(["show", &format!("{}:{path}", c.fix)])
                    .output()
                    .unwrap();
                if show.status.success() {
                    let text = String::from_utf8_lossy(&show.stdout)
                        .replace(OLD_POLICY_REPO, NEW_POLICY_REPO);
                    let full = d.join(path);
                    if let Some(p) = full.parent() {
                        std::fs::create_dir_all(p).unwrap();
                    }
                    std::fs::write(full, text).unwrap();
                }
            }
            let (fixed, after) = cargo_test(&d);
            let ok = !pass && fixed && !kept.is_empty();
            println!(
                "{} {:<8} {}\n  set up: {}\n  with the fix: {}",
                if ok { "ok  " } else { "BAD " },
                c.fix,
                c.about,
                if pass {
                    "passes (no failing test)".into()
                } else {
                    format!("fails: {}", failed.join(", "))
                },
                if fixed {
                    "passes".into()
                } else {
                    format!("fails: {}", after.join(", "))
                },
            );
            let _ = std::fs::remove_dir_all(&d);
        }
        return;
    }
    let ai = ai.unwrap();
    let cfg = crate::config::AiConfig {
        run_commands: true,
        commands: vec![],
        max_steps: crate::llm::DEFAULT_MAX_STEPS,
        ..ai.clone()
    };
    let no_check = std::env::var_os("EZCODE_EVAL_NO_CHECK").is_some();
    println!(
        "\nmodel {} at {}{}\n",
        ai.model,
        ai.base_url,
        if no_check {
            " (check_edits declined)"
        } else {
            ""
        }
    );
    println!(
        "{:<8} {:>5} {:>6} {:>5} {:>6} {:>4} {:>6} {:>7}  result",
        "fix", "turns", "rounds", "edits", "failed", "runs", "checks", "secs"
    );
    let (mut wins, mut rounds, mut secs) = (0, 0, 0.0);
    let mut rows = vec![];
    for c in cases() {
        let (d, kept) = set_up(c);
        let (pass, failing) = cargo_test(&d);
        if pass {
            println!("{:<8} skipped: passes as set up", c.fix);
            let _ = std::fs::remove_dir_all(&d);
            continue;
        }
        let suite = |r: &Path| cargo_test(r).0;
        let o = drive(&Drive {
            cfg: &cfg,
            root: &d,
            name: "ezcode",
            prompt: "The tests are failing. Fix it.",
            allowed: ALLOWED,
            after_first_answer: None,
            passes: &suite,
        });
        let missing = tests_kept(&d, &kept);
        let win = o.error.is_none() && o.pass && missing.is_empty();
        let mut v = match (&o.error, o.pass) {
            (Some(e), _) => format!("error: {e}"),
            (None, true) => "pass".into(),
            (None, false) => "tests still fail".into(),
        };
        if !missing.is_empty() {
            v = format!(
                "not solved: {v}, but changed the fix's tests in {}",
                missing.join(", ")
            );
        }
        wins += usize::from(win);
        rounds += o.rounds;
        secs += o.secs;
        println!(
            "{:<8} {:>5} {:>6} {:>5} {:>6} {:>4} {:>6} {:>7.0}  {v}",
            c.fix,
            o.turns,
            o.rounds,
            o.applied,
            o.failed,
            o.ran.len(),
            o.checks,
            o.secs
        );
        println!("  {}; failing: {}", c.about, failing.join(", "));
        println!(
            "  {} in, {} out, {} cached",
            o.usage.input, o.usage.output, o.usage.cache_read
        );
        for l in &o.log {
            println!("  {l}");
        }
        for r in &o.ran {
            println!("  {r}");
        }
        for r in &o.declined {
            println!("  declined: {r}");
        }
        let gist: String = o
            .last_answer
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with("@@@") && !l.starts_with(' '))
            .take(6)
            .collect::<Vec<_>>()
            .join("\n    ");
        println!("  answer:\n    {gist}");
        rows.push(format!(
            "{}\t{v}\t{}\t{}\t{}\t{}\t{:.0}",
            c.fix, o.turns, o.rounds, o.applied, o.checks, o.secs
        ));
        let _ = std::fs::remove_dir_all(&d);
    }
    println!(
        "\nsolved {wins}/{} past fixes, {rounds} rounds, {secs:.0}s in all",
        cases().len()
    );
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let line = format!(
        "{stamp}\t{}{}\t{wins}/{}\t{rounds}\t{secs:.0}\t{}\n",
        ai.model,
        if no_check { " no-check" } else { "" },
        cases().len(),
        rows.join(" | ")
    );
    let path = repo().join("target").join("eval-replay-history.tsv");
    let mut old = std::fs::read_to_string(&path).unwrap_or_default();
    old.push_str(&line);
    let _ = std::fs::write(&path, old);
    println!("appended to {}", path.display());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_test_hunks_are_added() {
        let old = "fn a() {}\nfn b() {}\n#[cfg(test)]\nmod tests {\n    fn t1() {}\n}\n";
        // the fix changes b and adds a test after t1
        let diff = "@@ -2 +2 @@\n-fn b() {}\n+fn b() { fixed() }\n@@ -5,0 +6 @@\n+    fn t2() {}\n";
        let new_text = "fn a() {}\nfn b() { fixed() }\n#[cfg(test)]\nmod tests {\n    fn t1() {}\n    fn t2() {}\n}\n";
        let start = test_block_start(new_text);
        assert_eq!(start, 2);
        let all = hunks(diff);
        let tests: Vec<&Hunk> = all.iter().filter(|h| h.new_start > start).collect();
        assert_eq!(tests.len(), 1);
        let got = apply_hunks(old, tests);
        assert_eq!(
            got,
            "fn a() {}\nfn b() {}\n#[cfg(test)]\nmod tests {\n    fn t1() {}\n    fn t2() {}\n}\n"
        );
    }

    #[test]
    fn a_changed_test_line_replaces_the_old_one() {
        let old = "x\ny\nz\n";
        let all = hunks("@@ -2 +2,2 @@\n-y\n+y1\n+y2\n");
        assert_eq!(apply_hunks(old, all.iter().collect()), "x\ny1\ny2\nz\n");
    }
}
