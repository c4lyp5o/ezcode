# Developer guide

How to build, test and release ezcode.

## What you need

- Rust 1.88 or newer. The code uses `if let … && let` chains, which need it.
- `git` on your `PATH`.

## Build and run

This builds a release binary and starts it on the current repository:

```bash
cargo build --release
./target/release/ezcode
```

In PowerShell:

```powershell
cargo build --release
.\target\release\ezcode.exe
```

## Check your change

Run all three before you open a pull request. CI runs the same.

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The tests need no network and no API key. They make temporary git repositories, draw the
screen with `ratatui`'s `TestBackend`, and stand in for the AI with a small local server.
Unit tests live next to the code they test; the screen tests are in `src/ui/tests.rs`.

## Measure the AI

This runs the AI review on nine small repositories (planted bugs, an injection attempt, a
test changed to match a bug, a break of the repository's own `AGENTS.md` rule, the same change
without that `AGENTS.md`, and a clean change), using the model in
your config. It costs a few requests, so normal `cargo test` and CI skip it.

```bash
cargo test --release -- --ignored eval_review --nocapture
```

You should see a table of cases, then a line such as `found 7/7 planted bugs, 0 false
alarm(s)`. Each case also shows input, output and cached tokens when the provider reports them, and the notes the AI wrote. Each run is added to `target/eval-history.tsv`. Run it before and after you
change a prompt or a tool, and compare.

A second eval measures the AI doing work. Each case is a Python repository with failing tests:

- a bug in the code, and a test left stale by an intended change;
- two bugs in two files, and the same with one round of tool calls per request, so the AI has
  to stop, leave a progress note and pick up on `continue`;
- a fix that the repository's `AGENTS.md` says needs a `CHANGELOG.md` line;
- a failing test whose cause is in another file, and a bug whose obvious fix breaks another test;
- a file that changes after the first answer, so the AI's edit no longer applies;
- a repository of about 50 files, with the cause two calls away from the failing test.

It needs `python3`.

```bash
cargo test --release -- --ignored eval_work --nocapture
```

The AI may run `python3 -m unittest`, directly or with `check_edits`; every other command is
declined. After each answer the eval applies its edits and runs the tests. If they still fail, it
sends `continue` with the edit results and the AI's progress note, up to three requests. You
should see a table of cases, then a line such as `solved 9/9 tasks`, with one line per request
showing its rounds, edits, progress note and test result. A case fails if the tests still fail,
if the AI changed a file the right fix leaves alone (such as the test, when the code is wrong),
or if it skipped a file the right fix changes. Each run is added to `target/eval-work-history.tsv`.

To measure what `check_edits` adds, run it again with checks declined:

```bash
EZCODE_EVAL_NO_CHECK=1 cargo test --release -- --ignored eval_work --nocapture
```

`cargo test` also checks, without a model, that each case fails as planted and passes with its
intended fix.

A third eval replays ezcode's own past fixes. For each one it clones this repository to a
temporary folder at the commit before the fix, adds only the fix's new tests, and removes the
later history, so the tests fail and the fix cannot be looked up. The AI may run `cargo test`,
`cargo check`, `cargo build` and `cargo clippy`. A case passes when the whole suite passes and
every test line the fix added is still there. Builds share `target/eval-replay`; the first run
compiles the dependencies, and a full run takes several minutes.

```bash
cargo test --release -- --ignored eval_replay --nocapture
```

You should see one row per fix, then a line such as `solved 6/8 past fixes`. Each run is added to
`target/eval-replay-history.tsv`. To check the cases without calling a model, so each fails as
set up and passes with its real fix:

```bash
EZCODE_EVAL_PREFLIGHT=1 cargo test --release -- --ignored eval_replay --nocapture
```

Every eval uses the model from your config. To run the same cases against another model on the
same endpoint, name it in `EZCODE_EVAL_MODEL`:

```bash
EZCODE_EVAL_MODEL=other-model cargo test --release -- --ignored eval_work --nocapture
```

Do not use `EZCODE_MODEL` for this. The commands the AI runs inherit it, and ezcode's own config
tests skip themselves when it is set, so a replayed fix can pass before the AI does anything.

## Code layout

| Path | What it does |
|---|---|
| `src/main.rs` | Command-line flags (`-h`, `-V`), terminal setup, event loop |
| `src/app.rs` | App state, key routing, auto-refresh, the shared two-press confirm |
| `src/app/files.rs` | Files view: open, highlight, edit, format and save a file |
| `src/app/mouse.rs` | Mouse clicks, scrolling and drag-to-copy selections |
| `src/app/ai.rs` | AI chat input, the context sent with a question, running a request |
| `src/app/hunks.rs` | Hunk and line actions: stage, unstage, discard, fold (`z` / `Z`) |
| `src/app/review.rs` | Notes, the AI fix flow, applied AI edits and `U` undo |
| `src/app/commit.rs` | Commit box and AI-drafted message |
| `src/app/search.rs` | Search across changed files or in the open file |
| `src/app/compare.rs` | Compare against a ref (with completion) and `H` commit log picker |
| `src/app/trust.rs` | Asking before a repository's formatter runs |
| `src/ui.rs` | Layout and drawing for every pane and popup |
| `src/ui/tests.rs` | Screen tests on temporary repositories, with a fake AI server |
| `src/theme.rs` | Dark (default) and light colours |
| `src/git.rs` | Git commands, diff parser, views and compare, hunk patches for `git apply` |
| `src/git/ops_tests.rs` | Round-trip tests of stage, unstage and discard against real temporary repos |
| `src/hl.rs` | Syntax highlighting with `syntect` |
| `src/editor.rs` | Text buffer: CRLF/LF kept, undo/redo, auto-indent |
| `src/fmt.rs` | Picks a formatter and runs it on the buffer |
| `src/config.rs` | Reads the global and repository config files and environment variables |
| `src/chat.rs` | Chat state, `.git/ezcode-chat.json` persistence, `path:line` links, word wrap |
| `src/check.rs` | `check_edits`: a temporary copy of the repository where the AI tries its edits and runs one check command |
| `src/memory.rs` | Repository AI memory, note parsing and compacted turn summaries |
| `src/memory/store.rs` | Shared memory lock, atomic state writes and chat checkpoint recovery |
| `src/notes.rs` | Review notes: saved in the git folder, Markdown export, OSC 52 clipboard |
| `src/project.rs` | The repository's `AGENTS.md` / `CLAUDE.md`, with `@path` includes, for the AI's system prompt |
| `src/propose.rs` | AI edit proposals: prompt, `@@@ EDIT` parser, apply-once that keeps CRLF |
| `src/run.rs` | Commands the AI asks to run: shell-free parsing, the `ai_commands` allowlist, running with a time limit, which passing commands count as checks worth remembering |
| `src/run/policy.rs` | Commands refused before the user is asked: paths outside the repo, secret files, destructive commands, options and variables that run other programs, containers the AI did not start |
| `src/eval.rs` | Live eval of the AI review (ignored by default) |
| `src/eval_work.rs` | Live eval of the AI fixing failing tests over several requests (ignored by default) |
| `src/eval_replay.rs` | Live eval that replays ezcode's past fixes: the fix's tests without the fix (ignored by default) |
| `src/llm.rs` | The AI loop over `/chat/completions`: up to `ai_max_steps` (50) tool rounds, then an answer round; replies cut off, empty or broken are asked for again, with history and tool-output limits sized to `ai_context` and `ai_compact_at` |
| `src/tools.rs` | The AI's read-only tools, kept inside the repository |

## Branches

- `development` is where work lands. Open pull requests against it.
- `master` is released code. It changes only by a pull request from `development`.

## Release

1. Set the new version in `Cargo.toml`. Set `Current: vX.Y.Z` and add a History line in
   `VERSION.md`. Move the `[Unreleased]` notes in `CHANGELOG.md` under the new version.
2. Merge `development` into `master` with a pull request.
3. Tag `master` as `vX.Y.Z` and push the tag.

`publish.yml` then checks the tag matches `Cargo.toml` and `VERSION.md`, runs the tests,
builds Windows (x64 and Arm), Linux (x64) and macOS (Apple silicon and Intel), writes
`SHA256SUMS`, and creates the GitHub release.
