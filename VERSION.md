# Version

Current: v0.2.1

`Cargo.toml` is the single source of truth for the crate version. A unit test checks that `VERSION.md` matches `Cargo.toml`, and the publish workflow checks both against the git tag.

## History

- `v0.2.1` — The AI always answers: 40 tool rounds by default (`ai_max_steps`), a forced answer round, `Enter` to answer now, and a halfway reminder, so a repo review finishes in minutes instead of stopping with nothing. Renamed secret files stay hidden from the AI. Windows paths use one kind of slash.
- `v0.2.0` — Review flow and an AI that proposes but never writes. Stage, unstage or discard hunks and single lines; compare branches; search; commit with an AI-drafted message. Review notes for coding agents, AI review notes and AI fixes you approve with `y` (and undo with `U`). Streaming answers, secrets kept from the AI, and a prompt before a repository's formatter runs.
- `v0.1.0` — Initial release. Diff-first terminal IDE with syntax highlighting, five diff bases, built-in editor, Prettier/Biome/custom formatters, read-only AI agent loop, and dark/light themes.
