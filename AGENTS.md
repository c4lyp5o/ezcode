# AGENTS.md

Repo guide for AI coding agents working on ezcode.

## What ezcode is

A diff-first terminal IDE in Rust (`ratatui` + `syntect`). It opens on the git diff so you can review changes from coding agents, edit files with formatters (Biome, Prettier, `rustfmt`, or custom commands), and ask an AI assistant about the repo.

Runs on Windows, Linux, and macOS as a single binary with zero runtime dependencies.

## Branches

- `development` — integration branch. Target all pull requests here.
- `master` — released code. Updated via PR from `development` and tagged `vX.Y.Z`.
- Never commit directly to `master`. Never create a `main` branch.

## Hard rules

- **Run checks before finishing:**
  - `cargo fmt --check`
  - `cargo clippy -- -D warnings`
  - `cargo test`
- **Keep `Cargo.toml` and `VERSION.md` in sync.** `version_matches_version_md` enforces this.
- **Keep AI tools strictly read-only** and confined to the repo root (`src/tools.rs`). The AI may only *propose* edits as text (`src/propose.rs`); ezcode writes one only when the user accepts it with `y`.
- **Preserve Windows compatibility.** Never assume Unix-only shells, `/` separators on disk, or LF-only line endings.
- **Follow the ez house style** for UI changes: dark default with light pair (`src/theme.rs`), one sky-blue accent, no violet/magenta, thin borders and underline selection marks.
- **No roadmaps, plans, or scratch notes** committed to the repo.

## Layout

| Path | Role |
|---|---|
| `src/main.rs` | Entry point, CLI flags, terminal lifecycle, event loop |
| `src/app.rs` | App state, keybindings, mouse handling, edit/diff/file/chat orchestration |
| `src/ui.rs` | `ratatui` layout and rendering for header, sidebar, diff, editor, chat, help |
| `src/theme.rs` | Dark and light colour tokens (ez house style) |
| `src/git.rs` | Git diff loading, parser, five diff bases, untracked files, intra-line emphasis, ref compare, hunk patches for `git apply` |
| `src/hl.rs` | `syntect` syntax highlighter (dark and light themes) |
| `src/editor.rs` | Text buffer with CRLF/LF preservation, undo/redo, auto-indent, paste |
| `src/fmt.rs` | Formatter resolution (Biome, Prettier, rustfmt, custom) and stdin/stdout runner |
| `src/config.rs` | Cross-platform config loader (OS config dir + repo `.ezcode`) |
| `src/chat.rs` | Chat panel state, `path:line` reference extraction, word wrapping |
| `src/notes.rs` | Review notes: storage in the git dir, Markdown export, OSC 52 clipboard |
| `src/propose.rs` | AI edit proposals: prompt, `@@@ EDIT` block parser, exact-once apply that keeps CRLF |
| `src/llm.rs` | OpenAI-compatible `/chat/completions` agentic tool loop |
| `src/tools.rs` | Repo-confined read-only tools for the AI loop |

## Writing docs

- Plain words, short sentences, concrete facts.
- Code blocks must be pasteable whole — no `#` comments inside code blocks.
- Use neutral examples (`acme`, `my-app`, `example.com`).
- One fact in one place: `README.md` is the front door, `DEVELOPER.md` covers building and releasing.
