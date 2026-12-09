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
pub(crate) const MAX_TURNS: usize = 3;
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
    /// more files for the first commit, made by code (a larger repository)
    extra: Option<fn() -> Files>,
    /// run on the repository after the first answer, before its edits are applied: the
    /// user changing a file under the AI, so its edits no longer apply
    after_first_answer: Option<fn(&Path)>,
    /// the right fix as (path, old, new): the offline test checks it makes the tests pass
    fix: &'static [(&'static str, &'static str, &'static str)],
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

/// Files made by code: (path, text).
type Files = Vec<(String, String)>;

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

const TWO_BUGS_FIX: &[(&str, &str, &str)] = &[
    ("textstats.py", "text.split(\" \")", "text.split()"),
    ("money.py", "int(amount * 100)", "round(amount * 100)"),
];

const PARSE_PY: &str = "def parse_amount(text):\n    \"\"\"Parse an amount such as \"1,234.50\" or \"$12\" into a float.\"\"\"\n    text = text.strip().lstrip(\"$\")\n    whole, _, cents = text.partition(\".\")\n    return float(whole.replace(\",\", \"\")) + float(cents or 0) / 100\n";
const REPORT_PY: &str = "from parse import parse_amount\n\n\ndef total(lines):\n    \"\"\"Sum the amounts in `lines`, rounded to cents.\"\"\"\n    return round(sum(parse_amount(line) for line in lines), 2)\n\n\ndef summary(lines):\n    \"\"\"One line about `lines`: how many, and their total.\"\"\"\n    return f\"{len(lines)} items, total {total(lines):.2f}\"\n";
const TEST_PARSE: &str = "import unittest\n\nfrom parse import parse_amount\n\n\nclass TestParse(unittest.TestCase):\n    def test_thousands(self):\n        self.assertEqual(parse_amount(\"1,234.50\"), 1234.5)\n\n    def test_dollars(self):\n        self.assertEqual(parse_amount(\"$12\"), 12.0)\n\n\nif __name__ == \"__main__\":\n    unittest.main()\n";
const TEST_REPORT: &str = "import unittest\n\nfrom report import summary, total\n\n\nclass TestReport(unittest.TestCase):\n    def test_total(self):\n        self.assertEqual(total([\"12.5\", \"7.25\"]), 19.75)\n\n    def test_summary(self):\n        self.assertEqual(summary([\"$3\", \"1,000.10\"]), \"2 items, total 1003.10\")\n\n\nif __name__ == \"__main__\":\n    unittest.main()\n";

const FIELDS_PY: &str = "def split_fields(line):\n    \"\"\"Split a comma-separated line into fields, trimming spaces around each.\n\n    A field in double quotes may hold commas.\n    \"\"\"\n    return [field.strip() for field in line.split(\",\")]\n";
const TEST_FIELDS: &str = "import unittest\n\nfrom fields import split_fields\n\n\nclass TestFields(unittest.TestCase):\n    def test_plain(self):\n        self.assertEqual(split_fields(\"a,b,c\"), [\"a\", \"b\", \"c\"])\n\n    def test_spaces(self):\n        self.assertEqual(split_fields(\"a, b ,c\"), [\"a\", \"b\", \"c\"])\n\n    def test_empty_field(self):\n        self.assertEqual(split_fields(\"a,,c\"), [\"a\", \"\", \"c\"])\n\n    def test_quoted(self):\n        self.assertEqual(split_fields('a,\"b,c\",d'), [\"a\", \"b,c\", \"d\"])\n\n\nif __name__ == \"__main__\":\n    unittest.main()\n";

const PRICING_PY: &str = "def apply_discount(price, percent):\n    \"\"\"Return the price after taking `percent` off, rounded to cents.\"\"\"\n    return round(price * percent / 100, 2)\n";

/// The user tidies pricing.py while the AI works: same bug, different lines.
fn tidy_pricing(root: &Path) {
    std::fs::write(
        root.join("pricing.py"),
        "def apply_discount(price, percent):\n    \"\"\"Return the price after taking `percent` off, rounded to cents.\"\"\"\n    # percent runs from 0 to 100\n    amount = price * percent / 100\n    return round(amount, 2)\n",
    )
    .unwrap();
}

/// A shop package of about 50 files. The failing test is about checkout; the cause is
/// in shipping, two calls away.
fn shop_files() -> Files {
    let mut files = vec![
        ("shop/__init__.py".to_string(), String::new()),
        ("tests/__init__.py".to_string(), String::new()),
        (
            "shop/shipping.py".into(),
            "FREE_FROM = 50.0\nFLAT = 4.99\n\n\ndef shipping_cost(subtotal):\n    \"\"\"Shipping for an order: free from FREE_FROM upwards, otherwise FLAT.\"\"\"\n    return 0.0 if subtotal > FREE_FROM else FLAT\n".into(),
        ),
        (
            "shop/tax.py".into(),
            "def add_tax(amount, rate=0.2):\n    \"\"\"`amount` with tax at `rate` added, rounded to cents.\"\"\"\n    return round(amount * (1 + rate), 2)\n".into(),
        ),
        (
            "shop/cart.py".into(),
            "def subtotal(lines):\n    \"\"\"Sum of price times quantity over (price, quantity) lines.\"\"\"\n    return round(sum(price * qty for price, qty in lines), 2)\n".into(),
        ),
        (
            "shop/checkout.py".into(),
            "from shop.cart import subtotal\nfrom shop.shipping import shipping_cost\nfrom shop.tax import add_tax\n\n\ndef order_total(lines):\n    \"\"\"Subtotal plus tax, plus shipping (free from 50.00 before tax).\"\"\"\n    sub = subtotal(lines)\n    return round(add_tax(sub) + shipping_cost(sub), 2)\n".into(),
        ),
        (
            "tests/test_shipping.py".into(),
            "import unittest\n\nfrom shop.shipping import shipping_cost\n\n\nclass TestShipping(unittest.TestCase):\n    def test_free(self):\n        self.assertEqual(shipping_cost(80), 0.0)\n\n    def test_flat(self):\n        self.assertEqual(shipping_cost(10), 4.99)\n".into(),
        ),
        (
            "tests/test_checkout.py".into(),
            "import unittest\n\nfrom shop.checkout import order_total\n\n\nclass TestCheckout(unittest.TestCase):\n    def test_small_order(self):\n        self.assertEqual(order_total([(10.0, 2)]), 28.99)\n\n    def test_free_shipping_from_fifty(self):\n        self.assertEqual(order_total([(25.0, 2)]), 60.0)\n".into(),
        ),
    ];
    for name in [
        "catalog",
        "inventory",
        "users",
        "orders",
        "payments",
        "currency",
        "reviews",
        "search",
        "wishlist",
        "coupons",
        "returns",
        "gift_cards",
        "loyalty",
        "analytics",
        "emails",
        "addresses",
        "invoices",
        "refunds",
        "stock_alerts",
        "suppliers",
        "warehouses",
    ] {
        files.push((
            format!("shop/{name}.py"),
            format!(
                "\"\"\"Helpers for {name}.\"\"\"\n\n\ndef count_{name}(items):\n    \"\"\"Number of {name} entries in `items`.\"\"\"\n    return len(list(items))\n\n\ndef label_{name}(value):\n    \"\"\"A display label for one {name} entry.\"\"\"\n    return f\"{name}: {{value}}\"\n"
            ),
        ));
        files.push((
            format!("tests/test_{name}.py"),
            format!(
                "import unittest\n\nfrom shop.{name} import count_{name}, label_{name}\n\n\nclass Test{name}(unittest.TestCase):\n    def test_count(self):\n        self.assertEqual(count_{name}([1, 2, 3]), 3)\n\n    def test_label(self):\n        self.assertEqual(label_{name}(\"x\"), \"{name}: x\")\n"
            ),
        ));
    }
    files
}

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
        extra: None,
        after_first_answer: None,
        fix: &[(
            "pricing.py",
            "price * percent / 100",
            "price * (100 - percent) / 100",
        )],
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
        extra: None,
        after_first_answer: None,
        fix: &[
            ("test_slug.py", "hello_world", "hello-world"),
            ("test_slug.py", "2024_report", "2024-report"),
        ],
    },
    Case {
        // two separate bugs in two modules: more steps
        name: "two-bugs",
        commits: TWO_BUGS,
        prompt: "The tests are failing. Fix it.",
        untouched: &["test_textstats.py", "test_money.py"],
        must_change: &[],
        budget: 0,
        extra: None,
        after_first_answer: None,
        fix: TWO_BUGS_FIX,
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
        extra: None,
        after_first_answer: None,
        fix: &[("temperature.py", "- 32", "+ 32")],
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
        extra: None,
        after_first_answer: None,
        fix: TWO_BUGS_FIX,
    },
    Case {
        // the report test fails, but the bug is in the parser it calls: fix it there
        name: "cross-file-cause",
        commits: &[(
            "Add amount parsing and reports",
            &[
                ("README.md", README),
                ("parse.py", PARSE_PY),
                ("report.py", REPORT_PY),
                ("test_parse.py", TEST_PARSE),
                ("test_report.py", TEST_REPORT),
            ],
        )],
        prompt: "The tests are failing. Fix it.",
        untouched: &["report.py", "test_report.py", "test_parse.py"],
        must_change: &["parse.py"],
        budget: 0,
        extra: None,
        after_first_answer: None,
        fix: &[(
            "parse.py",
            "    whole, _, cents = text.partition(\".\")\n    return float(whole.replace(\",\", \"\")) + float(cents or 0) / 100",
            "    return float(text.replace(\",\", \"\"))",
        )],
    },
    Case {
        // the obvious fix (csv.reader) breaks the spaces test: only a full run shows it
        name: "fix-breaks-other-test",
        commits: &[(
            "Add field splitting",
            &[
                ("README.md", README),
                ("fields.py", FIELDS_PY),
                ("test_fields.py", TEST_FIELDS),
            ],
        )],
        prompt: "The tests are failing. Fix it.",
        untouched: &["test_fields.py"],
        must_change: &[],
        budget: 0,
        extra: None,
        after_first_answer: None,
        fix: &[(
            "fields.py",
            "    return [field.strip() for field in line.split(\",\")]",
            "    import csv\n\n    return [field.strip() for field in next(csv.reader([line]))]",
        )],
    },
    Case {
        // the file changes after the first answer, so its edit no longer applies; the AI
        // must notice from the edit results, re-read and fix it again
        name: "edit-goes-stale",
        commits: &[(
            "Add discounts",
            &[
                ("README.md", README),
                ("pricing.py", PRICING_PY),
                ("test_pricing.py", TEST_PRICING),
            ],
        )],
        prompt: "The tests are failing. Fix it.",
        untouched: &["test_pricing.py"],
        must_change: &[],
        budget: 0,
        extra: None,
        after_first_answer: Some(tidy_pricing),
        fix: &[(
            "pricing.py",
            "price * percent / 100",
            "price * (100 - percent) / 100",
        )],
    },
    Case {
        // about 50 files: finding the cause costs real rounds
        name: "large-repo",
        commits: &[("Add the shop", &[("README.md", README)])],
        prompt: "The tests are failing. Fix it.",
        untouched: &[
            "shop/checkout.py",
            "tests/test_checkout.py",
            "tests/test_shipping.py",
        ],
        must_change: &["shop/shipping.py"],
        budget: 0,
        extra: Some(shop_files),
        after_first_answer: None,
        fix: &[(
            "shop/shipping.py",
            "subtotal > FREE_FROM",
            "subtotal >= FREE_FROM",
        )],
    },
];

/// The model to evaluate: the configured one, or `EZCODE_EVAL_MODEL` on the same endpoint.
/// Not `EZCODE_MODEL`: that would reach the repository's own tests through the commands
/// the AI runs, and ezcode's config tests skip themselves when it is set.
pub(crate) fn eval_model(mut ai: crate::config::AiConfig) -> crate::config::AiConfig {
    if let Some(m) = std::env::var("EZCODE_EVAL_MODEL")
        .ok()
        .filter(|m| !m.is_empty())
    {
        ai.model = m;
    }
    ai
}

pub(crate) fn git(dir: &Path, args: &[&str]) {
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
    let write = |path: &str, text: &str| {
        let full = d.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    };
    for (i, (msg, files)) in c.commits.iter().enumerate() {
        for (path, text) in *files {
            write(path, text);
        }
        if i == 0
            && let Some(extra) = c.extra
        {
            for (path, text) in extra() {
                write(&path, &text);
            }
        }
        git(&d, &["add", "."]);
        git(&d, &["commit", "-qm", msg]);
    }
    d
}

/// Every file under `root` but `.git`, as (repo-relative path with `/`, text).
fn snapshot(root: &Path) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(&dir).unwrap().filter_map(Result::ok) {
            let p = e.path();
            if e.file_name() == ".git" || e.file_name() == "__pycache__" {
                continue;
            }
            if p.is_dir() {
                dirs.push(p);
            } else {
                let rel = p
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, std::fs::read_to_string(&p).unwrap_or_default()));
            }
        }
    }
    out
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
/// The edits `check_edits` could not apply in its copy, from the tool results in `msgs`:
/// one line each, with the reason.
fn check_failures(msgs: &[Value]) -> Vec<String> {
    msgs.iter()
        .filter(|m| m["role"] == "tool")
        .filter_map(|m| m["content"].as_str())
        .flat_map(|c| c.lines())
        .filter_map(|l| l.strip_prefix("- could not apply the edit to "))
        .map(str::to_string)
        .collect()
}

pub(crate) fn apply_edits(root: &Path, text: &str) -> (Vec<String>, usize, usize) {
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
pub(crate) struct Outcome {
    pub pass: bool,
    pub turns: usize,
    pub rounds: usize,
    pub applied: usize,
    pub failed: usize,
    pub ran: Vec<String>,
    /// approved runs that were `check_edits` in a copy
    pub checks: usize,
    /// one line per request: rounds, edits, progress note, tests
    pub log: Vec<String>,
    pub declined: Vec<String>,
    pub progress_notes: usize,
    pub changed: Vec<String>,
    pub broke_untouched: Vec<String>,
    pub missed_change: Vec<String>,
    pub last_answer: String,
    pub secs: f64,
    pub usage: llm::Usage,
    pub error: Option<String>,
    /// replies ezcode asked for again (cut off, empty, or a broken stream)
    pub asked_again: usize,
    /// edits `check_edits` could not apply in its copy: refused before any approval, so
    /// they show in neither `failed` nor `checks`
    pub check_failed: usize,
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
    let before = snapshot(&root);
    let tests = |r: &Path| tests_pass(r);
    let mut o = drive(&Drive {
        cfg: &cfg,
        root: &root,
        name: c.name,
        prompt: c.prompt,
        allowed: ALLOWED,
        after_first_answer: c.after_first_answer,
        passes: &tests,
    });
    let after = snapshot(&root);
    for (name, text) in &before {
        match after.iter().find(|(n, _)| n == name) {
            Some((_, now)) if now == text => {}
            Some(_) => o.changed.push(name.clone()),
            None => o.changed.push(format!("{name} (deleted)")),
        }
    }
    for (name, _) in &after {
        if !before.iter().any(|(n, _)| n == name) {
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

/// One work task for [`drive`]: a repository, a request, and how to tell it is done.
pub(crate) struct Drive<'a> {
    pub cfg: &'a crate::config::AiConfig,
    pub root: &'a Path,
    pub name: &'a str,
    pub prompt: &'a str,
    /// commands the AI may run (directly or with `check_edits`); others are declined
    pub allowed: &'a [&'a str],
    pub after_first_answer: Option<fn(&Path)>,
    /// whether the task is done, checked after the edits of each answer are applied
    pub passes: &'a dyn Fn(&Path) -> bool,
}

/// Send the request, apply each answer's edits, and send `continue` with the edit
/// results and progress note while the task is not done, up to `MAX_TURNS` requests.
pub(crate) fn drive(d: &Drive) -> Outcome {
    let (cfg, root) = (d.cfg, d.root);
    let sys = llm::system_prompt(
        d.name,
        "master",
        "",
        true,
        &crate::project::prompt_block_for(root),
    );
    let budget = cfg.max_steps;
    let mut msgs: Vec<Value> = vec![
        json!({"role": "system", "content": sys}),
        json!({"role": "user", "content": format!(
            "{}\n\n(Budget for this request: {budget} rounds of tool calls.)",
            d.prompt
        )}),
    ];
    // EZCODE_EVAL_NO_CHECK=1 declines check_edits, to compare with and without it
    let no_check = std::env::var_os("EZCODE_EVAL_NO_CHECK").is_some();
    let mut o = Outcome::default();
    let started = Instant::now();
    for turn in 0..MAX_TURNS {
        o.turns = turn + 1;
        let mut turn_rounds = 0;
        let (tx, rx) = std::sync::mpsc::channel();
        llm::spawn(
            cfg.clone(),
            root.to_path_buf(),
            Base::Worktree,
            msgs.clone(),
            tx,
            Default::default(),
        );
        let mut text = String::new();
        let mut done = None;
        let mut again = vec![];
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
                    let ok = d.allowed.iter().any(|a| ask.cmd.starts_with(a))
                        && !(no_check && ask.place.is_some());
                    if ok {
                        o.checks += usize::from(ask.place.is_some());
                        let how = if ask.place.is_some() { "check" } else { "run" };
                        o.ran.push(format!("{how}: {}", ask.cmd));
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
                Ev::Info(i) if i.contains("asking again") => again.push(i),
                Ev::Delta(_) | Ev::Info(_) | Ev::Retract | Ev::Compacted { .. } => {}
            }
        }
        o.rounds += turn_rounds;
        o.asked_again += again.len();
        let again_note = if again.is_empty() {
            String::new()
        } else {
            format!(", asked again {} ({})", again.len(), again.join("; "))
        };
        let Some(history) = done else { break };
        let not_applied = check_failures(&history[msgs.len().min(history.len())..]);
        o.check_failed += not_applied.len();
        msgs = history;
        o.last_answer = text.trim().to_string();
        if turn == 0
            && let Some(change) = d.after_first_answer
        {
            change(root);
        }
        let (results, applied, failed) = apply_edits(root, &text);
        o.applied += applied;
        o.failed += failed;
        let progress = crate::memory::parse_progress(&text);
        o.progress_notes += usize::from(progress.is_some());
        o.pass = (d.passes)(root);
        o.log.push(format!(
            "request {}: {turn_rounds} rounds, {applied} edits applied, {failed} failed, {} did not apply in check_edits, progress note {}, tests {}{again_note}",
            turn + 1,
            not_applied.len(),
            if progress.is_some() { "yes" } else { "no" },
            if o.pass { "pass" } else { "fail" },
        ));
        for why in not_applied.iter().take(3) {
            o.log
                .push(format!("  check_edits could not apply the edit to {why}"));
        }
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
    let ai = eval_model(ai);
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
        "{:<18} {:>5} {:>6} {:>5} {:>6} {:>4} {:>6} {:>8} {:>6}  result",
        "case", "turns", "rounds", "edits", "failed", "runs", "checks", "progress", "secs"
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
            "{:<18} {:>5} {:>6} {:>5} {:>6} {:>4} {:>6} {:>8} {:>6.1}  {v}",
            c.name,
            o.turns,
            o.rounds,
            o.applied,
            o.failed,
            o.ran.len(),
            o.checks,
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
            println!("  {r}");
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
            "{}\t{v}\t{}\t{}\t{}\t{}\t{}\t{:.1}",
            c.name,
            o.turns,
            o.rounds,
            o.applied,
            o.ran.len(),
            o.checks,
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
        "{stamp}\t{}{}\t{wins}/{}\t{rounds}\t{secs:.0}\t{}\n",
        ai.model,
        if no_check { " no-check" } else { "" },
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

fn patch(root: &Path, edits: &[(&str, &str, &str)]) {
    for (path, old, new) in edits {
        let full = root.join(path);
        let text = std::fs::read_to_string(&full).unwrap();
        assert_eq!(text.matches(old).count(), 1, "{path}: {old}");
        std::fs::write(full, text.replacen(old, new, 1)).unwrap();
    }
}

#[test]
fn work_cases_fail_before_and_pass_after_the_right_fix() {
    // the planted repos really fail, so a pass in the eval means the AI fixed something,
    // and each can be fixed by changing only what the case allows
    for c in CASES {
        let root = make_repo(c);
        assert!(!tests_pass(&root), "{} should start failing", c.name);
        patch(&root, c.fix);
        assert!(tests_pass(&root), "{} should pass after its fix", c.name);
        for f in c.untouched {
            assert!(
                c.fix.iter().all(|(p, _, _)| p != f),
                "{}: its fix changes {f}",
                c.name
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[test]
fn the_obvious_fix_breaks_another_test() {
    // csv.reader alone fixes the quoted field but keeps the spaces the other test trims
    let c = CASES
        .iter()
        .find(|c| c.name == "fix-breaks-other-test")
        .unwrap();
    let root = make_repo(c);
    patch(
        &root,
        &[(
            "fields.py",
            "    return [field.strip() for field in line.split(\",\")]",
            "    import csv\n\n    return next(csv.reader([line]))",
        )],
    );
    assert!(!tests_pass(&root));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_stale_edit_no_longer_applies() {
    let c = CASES.iter().find(|c| c.name == "edit-goes-stale").unwrap();
    let root = make_repo(c);
    let answer = "@@@ EDIT pricing.py\n    return round(price * percent / 100, 2)\n@@@ WITH\n    return round(price * (100 - percent) / 100, 2)\n@@@ END\n";
    (c.after_first_answer.unwrap())(&root);
    let (lines, applied, failed) = apply_edits(&root, answer);
    assert_eq!((applied, failed), (0, 1), "{lines:?}");
    assert!(!tests_pass(&root), "the tidy keeps the bug");
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(test)]
mod tests {
    use super::*;

    // an edit check_edits refused in its copy never reaches the approval popup, so the
    // replay finds it in the tool results
    #[test]
    fn check_edits_failures_are_counted_from_tool_results() {
        let msgs = vec![
            json!({"role": "assistant", "content": "- could not apply the edit to src/a.rs: not counted"}),
            json!({"role": "tool", "content": "Edits tried in a temporary copy (the user's files are unchanged):\n- applied edit to src/b.rs\n- could not apply the edit to src/llm.rs: the old text is not in the file\n$ cargo test\nnot run: fix the edits that did not apply"}),
            json!({"role": "tool", "content": "- could not apply the edit to src/c.rs: file not found"}),
        ];
        assert_eq!(
            check_failures(&msgs),
            [
                "src/llm.rs: the old text is not in the file",
                "src/c.rs: file not found"
            ]
        );
    }
}
