# AGENTS.md

Repo guide for AI coding agents working on ezcode.

## What ezcode is

A code review tool for the terminal, in Rust (`ratatui` and `syntect`). It opens on what changed in a git repository, so you can review a coding agent's work: stage or throw away hunks, leave notes, compare branches, edit and format files, and ask an AI that proposes edits but never writes them.

One binary with no runtime dependencies, for Windows, Linux and macOS.

## Branches

- `development` — integration branch. Target all pull requests here.
- `master` — released code. Updated via PR from `development` and tagged `vX.Y.Z`.
- Never commit directly to `master`. Never create a `main` branch.

## Hard rules

- **Run checks before finishing:**
  - `cargo fmt --check`
  - `cargo clippy --all-targets -- -D warnings`
  - `cargo test`
- **Keep `Cargo.toml` and `VERSION.md` in sync.** `version_matches_version_md` enforces this.
- **Keep AI tools strictly read-only** and confined to the repo root (`src/tools.rs`). The AI may only *propose* edits as text (`src/propose.rs`); ezcode writes one only when the user accepts it with `y`. Gitignored and secret-looking files never reach the AI (`tools::looks_secret`) unless the user sets `ai_read_secrets = true`.
- **Preserve Windows compatibility.** Never assume Unix-only shells, `/` separators on disk, or LF-only line endings.
- **Follow the ez house style** for UI changes: dark default with light pair (`src/theme.rs`), one sky-blue accent, no violet/magenta, thin borders and underline selection marks.
- **No roadmaps, plans, or scratch notes** committed to the repo.

## Layout

See [DEVELOPER.md](DEVELOPER.md#code-layout). Update that table when you add or move a module.

## Writing docs

User docs are easy, straightforward and for everyone. The model is [README.md](README.md), above all its **Quick start** and **Connect an AI model** sections. Open it and match it. The same rules as every ez app, such as [ezllm](https://github.com/c4lyp5o/ezllm).

- **Structure**: one section, one job, titled with the task ("Connect an AI model"). What you need, then numbered steps that start with a verb, then what success looks like ("You should see …"), then "Not working?". When setups differ, let the reader pick one up front and skip the rest. Troubleshooting is a table: *you see* / *do this*, with the exact text ezcode shows.
- **Tone**: talk to "you" in plain words. Explain a term the first time (*hunk*, *view*). Say what a step costs or changes. State a warning as a fact with its reason, right where it matters. No hype, jokes or apologies.
- **Cadence**: short sentences, one idea each; paragraphs of one to three lines. Say what a block does, then show the block. Each block is one action that pastes whole, with no comments inside. Cut any sentence that does not help with the next step.
- **Scope**: describe the current version only. Building and releasing go in [DEVELOPER.md](DEVELOPER.md), changes in [CHANGELOG.md](CHANGELOG.md). One fact in one place.
- **Examples** use neutral names (`acme`, `my-app`, `example.com`, `/home/you`), never anyone's real setup.
- **Before it ships**: run every command as printed; match keys, labels and messages to the code word for word; check that links resolve.
