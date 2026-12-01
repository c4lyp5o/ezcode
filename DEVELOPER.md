# Developer Guide

Build, test, lint, and release instructions for ezcode.

## Requirements

- Rust 1.85+ (edition 2024)
- `git` on `PATH`

## Commands

Run the test suite:

```bash
cargo test
```

Check formatting and lints:

```bash
cargo fmt --check
cargo clippy -- -D warnings
```

Build and run a release binary against the current repository:

```bash
cargo build --release
./target/release/ezcode
```

On Windows PowerShell:

```powershell
cargo build --release
.\target\release\ezcode.exe
```

## Layout

| Path | Responsibility |
|---|---|
| `src/main.rs` | CLI flags (`-h`, `-V`), terminal setup/teardown, event loop |
| `src/app.rs` | Application state, key/mouse handlers, auto-refresh |
| `src/ui.rs` | `ratatui` widgets, layout, diff/editor/chat rendering, render tests |
| `src/theme.rs` | Dark (default) and light colour palettes |
| `src/git.rs` | Git command runner, diff parser, intra-line emphasis, ref compare, hunk patches for `git apply` |
| `src/hl.rs` | `syntect` syntax highlighting for dark and light themes |
| `src/editor.rs` | Text buffer, CRLF/LF preservation, undo/redo, auto-indent |
| `src/fmt.rs` | Formatter auto-detection and stdin-to-stdout runner |
| `src/config.rs` | Global and repo-local configuration loader |
| `src/chat.rs` | Chat state, `path:line` reference extraction, word wrap |
| `src/notes.rs` | Review notes: storage in the git dir, Markdown export, OSC 52 clipboard |
| `src/propose.rs` | AI edit proposals: prompt, `@@@ EDIT` block parser, exact-once apply that keeps CRLF |
| `src/llm.rs` | OpenAI-compatible agentic tool loop (up to 16 rounds) |
| `src/tools.rs` | Read-only repo-confined tools for the AI loop |

## Tests

Unit and render tests live alongside each module (`src/git.rs`, `src/editor.rs`, `src/fmt.rs`, `src/config.rs`, `src/chat.rs`, `src/hl.rs`, `src/tools.rs`, `src/notes.rs`, `src/propose.rs`, `src/ui.rs`). They use `ratatui::backend::TestBackend` and temporary git repos, so they run offline with no external services required.

## Branches and Releases

- Open pull requests against `development`.
- CI runs `test.yml` (fmt, clippy, test) on Windows, Linux, and macOS.
- To release:
  1. Update `version` in `Cargo.toml`, `Current: vX.Y.Z` in `VERSION.md`, and `CHANGELOG.md`.
  2. Merge `development` into `master`.
  3. Push tag `vX.Y.Z` on `master`. `publish.yml` verifies the version, runs tests, builds release archives for Windows (x64 and arm64), Linux (x64), and macOS (arm64 and x64), writes `SHA256SUMS`, and creates the GitHub Release.
