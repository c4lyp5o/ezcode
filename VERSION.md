# Version

Current: v0.2.0

`Cargo.toml` is the single source of truth for the crate version. A unit test checks that `VERSION.md` matches `Cargo.toml`, and the publish workflow checks both against the git tag.

## History

- `v0.2.0` — Review flow and an AI that proposes but never writes. Stage, unstage or discard hunks and single lines; compare branches; search; commit with an AI-drafted message. Review notes for coding agents, AI review notes and AI fixes you approve with `y` (and undo with `U`). Streaming answers, secrets kept from the AI, and a prompt before a repository's formatter runs.
- `v0.1.0` — Initial release. Diff-first terminal IDE with syntax highlighting, five diff bases, built-in editor, Prettier/Biome/custom formatters, read-only AI agent loop, and dark/light themes.
