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
- **Keep AI tools read-only** and confined to the repo root (`src/tools.rs`), except reads the user approves in a folder outside it (`llm::read_route`): `y` for one read, `a` for the folder until ezcode closes, held in memory only. Such a folder is the git repository holding the path, or its folder, strictly inside the home or temp folder, and never one of `tools::private_dirs` (keys, logins, ezcode's config) or a folder holding one (`tools::outside_folder`). There, `looks_secret` and `looks_private` files stay hidden even with `ai_read_secrets`, and edits, commands and `git_*` tools stay in the repository. The AI may only *propose* edits as text (`src/propose.rs`); ezcode writes one only when the user accepts it with `y`. Gitignored and secret-looking files never reach the AI (`tools::looks_secret`) unless the user sets `ai_read_secrets = true`.
- **`run_command` is the one exception, and only with the user's approval** (`src/run.rs`, `llm::run_command`). Every run needs `y` in the popup, unless the command starts with an entry of the user's own `ai_commands` that names the program itself (`npx` alone allows nothing), or with one the user allowed with `a` in the popup this session. `a` is offered only for a check or a `grep`/`rg` that reads no ignored or hidden files (`run::allow_all_prefix`), covers only commands that still are one (`run::allowed_this_session`), and lives in memory until ezcode closes, never on disk. Keep these guarantees:
  - `ai_commands` and `ai_run_commands` come only from the user's global config or environment, never a repository's `.ezcode` (`config::is_repo_blocked_key`).
  - No shell. Commands are split into words, and `|`, `&`, `;`, `<`, `>`, `$` and backticks are refused, so what the popup shows is exactly what runs.
  - The popup always shows the whole command, wrapped, never cut off.
  - The popup warns in red when the command runs inline code through a shell or interpreter, or holds encoded or generated code (`run::warnings`, computed from the parsed words in the AI thread, never from the display text). The system prompt forbids the AI from encoding or obfuscating commands, and tells it to stay within the repository and the task (no `env`, other containers, services or global packages unless asked) and to stop what it started.
  - It runs in the repo root with stdin closed and a time limit, in its own process group (a job object on Windows), so its end, the time limit and cancel all stop everything it started. The AI's API key variables are removed from its environment, and so are secret-looking ones (`run::secret_env`) unless `ai_read_secrets`; their values are masked in the output.
  - Declining, cancelling, or ezcode closing all count as "no". Nothing runs by default.
  - `run::policy::check` refuses some commands before the user is asked, and `ai_commands` cannot override it: paths outside the repo (temp folder allowed) or in `.git`; secret-looking files (`tools::looks_secret`) unless `ai_read_secrets`; deleting files; git commands that change the repo or reach a remote; admin, remote shells, killing processes, system services; system and global installs; database clients outside the AI's own containers; non-local network requests; shells with inline commands in any spelling (`bash -lc`, `pwsh -enc`); options, environment variables and wrappers that make a program run another (`rg --pre`, `GIT_PAGER`, `LD_PRELOAD`, `xargs`); docker commands on containers the AI did not start this session (`Chat::owned`); and `docker run`/`create` it cannot track (an unknown option, a wrapper, or a path), so every container the AI starts is one it can stop. Wrappers (`env`, `timeout`, `npx`, `uv run`) are unwrapped first, and a wrapper option the policy cannot read is refused, so a value never passes for the command. Add a test in `src/run/policy.rs` for every rule you change.
- **`check_edits` runs a command in a copy, never in the repository** (`src/check.rs`, `llm::check_edits`). It applies the AI's edit blocks in a temporary copy of the repo (tracked plus unignored files; secret-looking ones only with `ai_read_secrets`), then runs one command there with the same `policy::check` (rooted at the copy), the same approval popup (which says it is a copy) and the same `ai_commands` rule as `run_command`. It never writes the user's files, starts no containers, and deletes the copy when it ends. Its edits still reach the user only as proposals.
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
