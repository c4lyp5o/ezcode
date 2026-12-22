# Version

Current: v0.6.0

`Cargo.toml` is the single source of truth for the crate version. A unit test checks that `VERSION.md` matches `Cargo.toml`, and the publish workflow checks both against the git tag.

## History

- `v0.6.0` — The AI checks its edits and finishes the work. `check_edits` runs your tests on its edits in a temporary copy, it follows the repository's `AGENTS.md` and documented commands, thinks harder after a failed check, compacts at 90% of the window (`ai_compact_at`), reads outside the repository when you allow it, and asks again when a reply is cut off, empty or broken. On an ezllm gateway it uses the model's window and effort levels, names the call id in errors, and shows what the run cost.
- `v0.5.0` — The AI can run your tests and remembers your project. A `run_command` tool asks before each command (or uses your own `ai_commands`), runs it without a shell in a contained process tree, and refuses risky commands outright. Per-folder memory (`/remember`, `/memory`, `/forget`) with auto-compaction and `/compact`, a `/` command menu, a reasoning-effort lever (default `low`), `ai_context` with a context gauge, folded code blocks in answers, and parallel tool rounds with prompt caching.
- `v0.4.0` — Agent review workflow, speed and hardening. Whole-file stage/unstage (`Y`) and discard (`X`), hunk folding (`z` / `Z`), whitespace toggle (`w`), commit picker (`H`), cross-file search, unreviewed jumps (`}` / `{`), per-repo chat persistence, untracked files in AI `git_diff`, incremental highlighting, and hardened repo config, formatters and secret redaction.
- `v0.3.1` — Mouse and help. Drag to select and copy (code without line numbers), click and scroll the file list, notes, AI panel and AI edits. A roomier `?` help in sections. `y` on an AI edit works while the chat input is open.
- `v0.3.0` — A sturdier AI harness. Retries busy servers and never cuts off a long answer. An `outline` tool and multi-range reads find code in fewer rounds. Per-task budgets, a cost line after each run, an optional `model_fast`, a prompt injection guard, and AI edits that survive whitespace differences. A live eval suite measures the review (5/5 planted bugs found, 0 false alarms on the reference model).
- `v0.2.1` — The AI always answers: 40 tool rounds by default (`ai_max_steps`), a forced answer round, `Enter` to answer now, and a halfway reminder, so a repo review finishes in minutes instead of stopping with nothing. Renamed secret files stay hidden from the AI. Windows paths use one kind of slash.
- `v0.2.0` — Review flow and an AI that proposes but never writes. Stage, unstage or discard hunks and single lines; compare branches; search; commit with an AI-drafted message. Review notes for coding agents, AI review notes and AI fixes you approve with `y` (and undo with `U`). Streaming answers, secrets kept from the AI, and a prompt before a repository's formatter runs.
- `v0.1.0` — Initial release. Diff-first terminal IDE with syntax highlighting, five diff bases, built-in editor, Prettier/Biome/custom formatters, read-only AI agent loop, and dark/light themes.
