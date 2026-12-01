# ezcode

[![test](https://github.com/c4lyp5o/ezcode/actions/workflows/test.yml/badge.svg)](https://github.com/c4lyp5o/ezcode/actions/workflows/test.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A diff-first terminal IDE in Rust. Opens on the git diff so you can review coding agent changes, edit files with formatters, and ask an AI assistant about the repository.

Single binary. Runs on Windows, Linux, and macOS.

## What it does

- **Diff-first view** — opens on all changes vs `HEAD` (staged, unstaged, and untracked). Switch between unified and side-by-side (`s`) with syntax highlighting and intra-line emphasis.
- **Five diff bases** — cycle with `b` / `B` across all vs `HEAD`, staged, unstaged, last commit, and branch vs main. Mark files reviewed with `v`; marks are kept between sessions (in `.git/ezcode-viewed`) and reset automatically if a file changes again.
- **Compare branches** — press `c` and type a branch, tag, or commit to see what changed since it (`main` shows `main...HEAD`, like a pull request). Type `A..B` or `A...B` to compare any two refs without checking out. `Tab` completes ref names; `b` returns to the normal bases.
- **Review notes for your agent** — press `m` to leave a note on the line at the top of the diff; noted lines show `●`. Press `M` to copy every note as one Markdown prompt (`path:line: note` plus the code) to the clipboard and `.git/ezcode-review.md`, ready to paste into your coding agent. Press `M` again to clear them. Notes are kept between sessions.
- **AI fixes your notes, you approve** — press `L` for the notes list, pick notes with `Space`, and press `a`. The AI reads the code with its read-only tools and proposes edits; each one pops up as a small diff that you apply with `y` or skip with `n`. Applied notes are resolved. The AI never writes files itself.
- **Hunk actions** — stage (`y`), unstage (`u`), or discard (`x`, press twice) the hunk at the top of the view. Line endings are kept exactly. On an untracked file, `y` stages it and `x` deletes it.
- **Built-in editor** — press `i` to edit at the cursor line. Preserves `CRLF`/`LF` line endings, supports undo/redo (`Ctrl+Z`/`Ctrl+Y`), auto-indent, paste, and mouse cursor placement.
- **Formatters** — auto-detects Biome, Prettier, `rustfmt`, `gofmt`, `ruff`, `black`, `clang-format`, and `shfmt`, or runs any custom stdin-to-stdout command. Press `Ctrl+F` (or `F`) to format, or enable `format_on_save`.
- **AI assistant** — press `a` for an OpenAI-compatible chat panel with a read-only agentic tool loop (`read_file`, `list_files`, `search`, `git_diff`, `git_log`, `git_show`). Jump to `path:line` references with `1`–`9`. `R` (review) turns each finding into an AI note in the `L` list, so you pick which ones it should fix. Ask for any change in chat ("add a `--json` flag") and the edits it proposes open the same `y` / `n` popup.
- **Dark and light themes** — dark by default; press `t` to switch to light.

## Quick start

### Windows

Download `ezcode-vX.Y.Z-x86_64-pc-windows-msvc.zip` from [Releases](https://github.com/c4lyp5o/ezcode/releases), extract `ezcode.exe` onto your `PATH`, and run it inside any git repository:

```powershell
ezcode
```

Or install from source with Cargo:

```powershell
cargo install --git https://github.com/c4lyp5o/ezcode
ezcode
```

### Linux and macOS

Download the archive for your platform from [Releases](https://github.com/c4lyp5o/ezcode/releases) or install with Cargo:

```bash
cargo install --git https://github.com/c4lyp5o/ezcode
ezcode
```

Open a specific directory:

```bash
ezcode /path/to/my-app
```

## Key bindings

Press `?` inside ezcode for the full reference.

| Key | Action |
|---|---|
| `j` / `k`, `↑` / `↓` | Scroll content or move selection in the file list |
| `n` / `p` | Next / previous hunk (diff) or changed block (file) |
| `]` / `[` | Next / previous file |
| `Tab` | Switch focus between file list and content |
| `b` / `B` | Cycle diff base |
| `c` | Compare against a branch, tag, or `A..B` range |
| `s` | Toggle unified and side-by-side diff |
| `v` | Toggle file reviewed |
| `y` / `u` | Stage / unstage the hunk at the top of the view |
| `x` | Discard that hunk (press twice; cannot be undone) |
| `m` / `M` | Note on the line at the top / copy all notes for your agent |
| `L` | Notes list: `Space` pick, `a` ask AI to fix, `Enter` jump, `d` delete |
| `f` | Switch between Diff and Files view |
| `Enter` | Open the file at the current diff line |
| `i` | Enter Edit mode (`Esc` leaves Edit mode) |
| `Ctrl+S` | Save file |
| `Ctrl+F` / `F` | Format current file |
| `Ctrl+Z` / `Ctrl+Y` | Undo / redo in Edit mode |
| `a` / `A` | Ask AI / toggle AI panel |
| `e` / `R` | Explain current diff / review all changes |
| `1`–`9` | Jump to `path:line` reference in the AI response |
| `t` | Toggle dark and light theme |
| `/` | Filter file list |
| `q` / `Q` | Quit (`Q` quits without saving) |

## Formatters

ezcode resolves formatters in this order:

1. Extension rule in config (`format.ts = biome` or a custom command).
2. Project config in the repository (`biome.json` / `biome.jsonc` before `.prettierrc*` / `prettier.config.*`).
3. Local `node_modules/.bin/biome` or `node_modules/.bin/prettier` (including `.cmd` shims on Windows).
4. Language defaults on `PATH`: `rustfmt`, `gofmt`, `ruff`, `black`, `clang-format`, `shfmt`.

Custom commands receive the buffer on stdin and write the formatted result to stdout. Placeholders `{file}`, `{rel}`, and `{root}` are expanded.

## Configuration

ezcode loads a global config file and then merges any repo-local override.

| Platform | Global config path |
|---|---|
| Windows | `%APPDATA%\ezcode\config` (or `%USERPROFILE%\.config\ezcode\config`) |
| macOS | `~/.config/ezcode/config` (or `~/Library/Application Support/ezcode/config`) |
| Linux | `$XDG_CONFIG_HOME/ezcode/config` or `~/.config/ezcode/config` |
| Per-repo | `.ezcode` or `.ezcode.conf` in the repository root |

See [`config.example`](config.example) for a complete template:

```ini
theme = dark

format_on_save = true
tab_width = 4

base_url = https://api.openai.com/v1
api_key = sk-your-key
model = gpt-4o-mini

format.ts,tsx,js,jsx,json = biome
format.css,html,md,yaml = prettier
format.rs = rustfmt
format.py = ruff
format.sql = sql-formatter --language postgresql
```

Environment variables override config files: `EZCODE_BASE_URL`, `EZCODE_API_KEY` (or `OPENAI_API_KEY`), `EZCODE_MODEL`, `EZCODE_THEME`, `EZCODE_FORMAT_ON_SAVE`, and `EZCODE_TAB_WIDTH`.

## Docs

| File | Contents |
|---|---|
| [DEVELOPER.md](DEVELOPER.md) | Building, testing, layout, and release flow |
| [CHANGELOG.md](CHANGELOG.md) | Release history |
| [VERSION.md](VERSION.md) | Current version and release notes |
| [AGENTS.md](AGENTS.md) | Guide for AI coding agents |
| [LICENSE](LICENSE) | MIT license |

