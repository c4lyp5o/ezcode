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
Tests live next to the code they test.

## Code layout

| Path | What it does |
|---|---|
| `src/main.rs` | Command-line flags (`-h`, `-V`), terminal setup, event loop |
| `src/app.rs` | App state, keys and mouse, auto-refresh, hunk actions, notes and AI flows |
| `src/ui.rs` | Layout and drawing for every pane and popup, and the screen tests |
| `src/theme.rs` | Dark (default) and light colours |
| `src/git.rs` | Git commands, diff parser, views and compare, hunk patches for `git apply` |
| `src/hl.rs` | Syntax highlighting with `syntect` |
| `src/editor.rs` | Text buffer: CRLF/LF kept, undo/redo, auto-indent |
| `src/fmt.rs` | Picks a formatter and runs it on the buffer |
| `src/config.rs` | Reads the global and repository config files and environment variables |
| `src/chat.rs` | Chat state, `path:line` links, word wrap |
| `src/notes.rs` | Review notes: saved in the git folder, Markdown export, OSC 52 clipboard |
| `src/propose.rs` | AI edit proposals: prompt, `@@@ EDIT` parser, apply-once that keeps CRLF |
| `src/llm.rs` | The AI loop over `/chat/completions`, up to 16 tool rounds |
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
