# Changelog

All notable changes to ezcode are listed here. Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

## [0.6.0] - 2026-12-22

### Added
- On an ezllm gateway, ezcode uses the model's context window and effort levels from ezllm, names itself and this run on each request, shows ezllm's call id in errors, and shows what the run has cost on the AI panel.
- The AI can check its edits before it proposes them: it runs a command, such as your tests, in a temporary copy of the repository with its edits applied. Your files stay unchanged, the same rules and approval apply, and the copy is deleted afterwards.
- The AI follows the repository's own `AGENTS.md` and `CLAUDE.md`, with `@path` includes, up to 16,000 characters. Secret-looking and gitignored files are never added, and the AI is told these files cannot widen what it may do.
- Your next message tells the AI which of its edits you applied, skipped or undid, and which could not be applied.
- An AI edit you apply is formatted with your formatter when formatting on save is on, unless the formatter still needs your trust. `U` still undoes it.
- The AI is told to fix the code, not weaken a test, when a test fails; to report only what its checks covered; and to say when it assumes how a library or terminal behaves.
- Double-click a file to move to its contents, a diff line to open that line in Files, or a line in Files to start editing there.
- The content pane has a scrollbar on its right edge. Drag it to scroll.
- Click the space left of a file in the changes list to mark it reviewed (`✓`) or unmark it.
- In Files, `e` explains the file: the lines you dragged over, or the lines on screen. Secret-looking files stay hidden.
- `Esc` hides the AI panel once the input is closed.
- Popups tell you when more are waiting behind them (`+1 more`), and a cut-off line ends in `…`.
- The AI can read files outside the repository when you say yes: `y` for one file, `a` for the folder (its git repository, or its own folder) until ezcode closes. It reads only inside your home or temp folder, never your home folder itself or folders that hold keys and logins such as `~/.ssh` or ezcode's config. There, secret-looking files and names like `auth.json`, `cookies` or `*.token` stay hidden even with `ai_read_secrets`. Edits and commands stay in the repository.
- `a` in the approval box runs a test, build, lint or type check, or a `grep` or `rg`, and stops asking about the same command until ezcode closes. A command that rewrites files, a recursive `grep -r` and an `rg` that reads ignored or hidden files still ask.

### Changed
- ezcode lets a request fill 90% of the context window before it compacts earlier turns or shortens the AI's older tool output; it used to compact at about a quarter and shorten older output past 50 KB, so on a large fix the AI re-read files instead of editing. `ai_compact_at` sets the share (`0.9`, `75%`; 10% to 95%), always leaving room for the reply. The context gauge turns amber past it.
- Chat messages and note fixes start with a 16,384-token output limit when `ai_max_output_tokens` is the default 4096, so a long reasoned edit is not cut off first and asked for again. Reviews and quicker tasks keep 4096; any other limit stays as set.
- After a command or check the AI ran fails, its next round thinks harder: effort `low` becomes `medium` for that round.
- The AI runs the test, build and lint commands your repository documents, such as in `AGENTS.md` or the README, instead of guessing another test runner.
- Chat messages and note fixes can take up to 50 rounds of tool calls (`ai_max_steps` now defaults to 50); reviews take 15, explain and summary 8, commit drafts 4. The AI is reminded to wrap up at three quarters of a large budget instead of two fifths.
- If the AI stops before a task is done, it ends with a progress note (`@@@ PROGRESS`). ezcode keeps it and sends it with your next message, such as `continue`.
- Files the AI read in the turn before your message stay whole while they are unchanged, so continuing a task does not mean reading them again.
- An older command result the AI ran keeps its exit line, errors, failures and test summary, so the AI does not have to run it again to see what failed.
- Search matches step with `N` and `P`, so `n` and `p` always move between hunks.
- `Ctrl+T` switches dark and light, and `Ctrl+R` refreshes. `t` and `r` do nothing now.
- `d` in the notes list deletes a note only when pressed twice.
- `Ctrl+C` stops the AI's answer if one is running. With unsaved edits it asks first; press it again to quit.
- A Ctrl key with no job of its own does nothing. Before, `Ctrl+S` in the changes toggled side by side, and `Ctrl+F` switched to Files.
- A key with no job in the commit log, the notes list, an AI edit or line mode says `no action for that key — ? for help`.

### Removed
- `A` (use `a` to open the AI panel and `Esc` to hide it), `F` (use `Ctrl+F`), `J` / `K` (use `]` / `[`) and `0`.

### Fixed
- AI edits to lines holding a `<tool_result>` tag now apply. ezcode shows that tag to the AI in an escaped form, so it cannot end a tool result early, and an edit the AI copied from what it read never matched the file.
- When an AI edit does not match the file, the AI is told where the closest match starts and the first line that differs, so it copies the right text instead of guessing again. After a passing check, it is told that checked edits are not kept and must still be proposed in its answer.
- `rustfmt` now formats edition 2024 code, such as `if let … &&` chains, by passing the crate's edition.
- When the AI runs out of tool rounds, or you ask it to answer now, it answers on servers that accept only `"auto"` for `tool_choice`. Before, the request failed with `HTTP 400: only "auto" is supported for tool_choice`.
- A tool call with malformed arguments no longer breaks the rest of the request. Strict servers refused the whole history with `HTTP 400: arguments must be valid JSON`; ezcode now sends that call back with empty arguments, and the AI is still told it did not run.
- A reply cut off by the output limit is no longer taken as the AI's answer. Reasoning counts against `ai_max_output_tokens`, so a model that thought long before a large edit stopped mid-sentence, and the request ended with no edit. ezcode now asks again with a higher limit, up to 32,768, when the limit is the default 4096; any other limit stays as set, and the AI is asked to answer more briefly. The cut-off text is never shown or used, since it can end inside an edit.
- An empty reply is asked for again instead of ending the request with no answer.
- A stream that breaks off partway, such as `stream error: … malformed tool call`, is asked for again once instead of failing the request.

## [0.5.0] - 2026-12-08

### Added
- The AI can ask to run a command, such as your tests, with the new `run_command` tool. Review the full command and warnings in the popup before pressing `y`; `n` or `Esc` skips it and the AI is told. Commands run in the repository's top folder without a shell (pipes, `&&`, `;`, redirects and `$VARIABLES` are refused), stop after 10 minutes, and never see your API key variables. Nor do they see other variables whose names look secret, such as `GITHUB_TOKEN` or `AWS_SECRET_ACCESS_KEY`, unless `ai_read_secrets` is on; their values are replaced with `[hidden]` if they show up in the output. ezcode stops the command process group or Windows job on completion, timeout, cancellation, or normal exit.
- The command popup warns in red when a command runs inline code (`sh -c`, `bun -e`, `python -c`, also behind `env` or `timeout`) or contains encoded or generated code (long hex or base64, `eval`, `fromCodePoint`), since you cannot check those by reading them. The AI is told never to encode its commands, to stay within the repository and the task, and to stop anything it started.
- Some commands are refused before you are asked, whatever `ai_commands` says: paths outside the repository or in `.git`, secret-looking files such as `.env` (unless `ai_read_secrets` is on), deleting files, git commands that change the repository or reach a remote, admin rights, remote shells, killing processes, system services, system and global installs, database clients outside the AI's own containers, network requests beyond `localhost` (also through a proxy or `--resolve`), shells with inline commands (also `bash -lc` or `pwsh -enc`), options, variables and wrappers that make a program run another one (`rg --pre`, `env GIT_PAGER=…`, `xargs`), docker commands on containers the AI did not start in this session, and `docker run` or `docker create` with an option ezcode does not know, behind a wrapper, or by a path, so every container the AI starts is one it can stop. The chat shows each refusal and its reason.
- `ai_commands` in your global config lists commands that run without asking, such as `bun test, cargo test`. An entry must name the program, so `npx` on its own allows nothing. `ai_run_commands = false` turns the feature off. A repository's `.ezcode` can set neither.
- The AI can propose a new file: an edit block with no lines to replace. It opens as `AI new file`, is created only when you press `y`, never replaces an existing file, and `U` deletes it again. Edits ezcode cannot apply are now reported instead of dropped without a word.
- Typing `/` in the AI input box opens a live command list (`/review`, `/explain`, `/summary`, `/effort`, `/context`, `/compact`, `/memory`, `/remember`, `/forget`, `/clear`) with `↑`/`↓`, `Tab`, `Enter`, and mouse selection.
- Live reasoning-effort lever (`off` / `low` / `medium` / `high` / `xhigh`): shown on the AI panel border and adjustable with `E`, `Ctrl-E`, clicking the header lever, or `/effort [level]` (automatically falling back from `xhigh` to `high` if a model caps at `high`).
- Per-folder AI memory in your config folder (`memory/`), shared across git worktrees. Notes are kept across `/clear`; the summary of earlier turns is cleared with the chat. Add or manage notes with `/remember <note>`, `/memory`, and `/forget <number|text|all>`; ezcode automatically saves explicit `Project fact:` and `Preference:` lines and test, build, lint or type-check commands it saw pass (such as `cargo clippy`, `npm run test`, `uv run pytest`, `dotnet test`, or anything matching your `ai_commands`; never ones that rewrite files, like `--fix`).
- Auto-compaction and `/compact`: when a chat grows large or hits a model's context limit (`HTTP 400` / `413`), ezcode summarizes older turns into folder memory, with a local fallback. Chat and memory commit together after success, with recovery after an interrupted save. A summary the model wrote is saved as soon as it is written, so a question that then fails does not pay for it again; notes from the failed question are not saved. Type `/compact` or `/compact <focus>` to compact at any time.
- `ai_timeout` sets how many seconds the model may stay silent (default 600).
- `ai_context` tells ezcode your model's context window (default `200k`; `32k`, `128k`, `1m`, …). ezcode keeps each request to about half of it, scaling when it compacts the chat and how much tool output it keeps. `/context` shows or changes it for the session, and a gauge on the AI panel's bottom border shows how full the window was on the last request, such as `context ━━────── 42k/200k`. It turns amber past half and red when full.

### Changed
- AI requests now keep a stable prompt prefix across turns and task budgets, scope `prompt_cache_key` per repository, run read-only tool batches in parallel, cap repeated tool output, and deduplicate unchanged file reads within one run. Strict servers that reject optional OpenAI fields (`prompt_cache_key`, `max_completion_tokens`, `reasoning_effort`) are retried automatically without them. The line after an answer shows the cache hit ratio too, such as `85k tokens in (60k cached (71%), 25k uncached, 3k cache write), 592 out`, including Anthropic-style split token counts. Compaction usage appears separately.
- `ai_max_steps` defaults to 15. Chat uses 15 rounds, explain and summary use 8, and commit drafts still use 4.
- `ai_max_output_tokens` caps each reply at 4096 by default. `ai_prompt_cache` enables cache keys by default. `ai_reasoning_effort` defaults to `low`: low effort for tool rounds and medium for the final answer; `off` sends none. Models that cannot reason, such as many Ollama models (`does not support thinking`), are asked again without it. Each request field can be disabled for stricter OpenAI-compatible servers.

### Removed
- The optional `model_fast` setting. Every AI task now uses `model`.

### Fixed
- A model that thinks for minutes before it writes no longer fails after 3 minutes: ezcode now waits up to 10 minutes of silence (`ai_timeout`), and the chat shows how long it has waited, such as `thinking… 2m 14s`. A request that times out is no longer retried, since the same request would wait just as long again.
- `Esc` and `Ctrl-C` stop the AI at once, even while the model has not answered yet.
- A formatter that leaves child processes running no longer makes ezcode hang when it times out or finishes.
- Discarding a renamed file now reports a failure when the new path cannot be removed, instead of a partial restore reported as success.
- Switching views (`b`, `c`) no longer freezes on a diff that holds minified files. Lines longer than 2,000 characters are shown without syntax colours; highlighting one could take minutes.

## [0.4.0] - 2026-12-01

### Security
- A repository's `.ezcode` can no longer set `base_url`, `api_key` or `ai_read_secrets`.
- Custom formatters receive file paths in environment variables instead of interpolating them into a shell string, with a 10 s timeout so a hung formatter cannot freeze ezcode.
- Tool outputs escape `<tool_result>` tags, and secret redaction covers merge commits, multi-commit `git log` / `git show` patches, AI review notes and on-screen IDE context.

### Added
- Copy-and-paste install commands for Linux and macOS in the README that put `ezcode` in `~/.local/bin` without `sudo`. Releases now also include version-free file names (such as `ezcode-x86_64-unknown-linux-gnu.tar.gz`), so `releases/latest/download/...` always gets the newest version.
- `Y` stages or unstages the whole file in Diff view, and `X` (pressed twice) discards all changes in the file.
- `}` and `{` jump to the next and previous unreviewed file in Diff view.
- AI `git_diff` includes untracked files in the all-changes and unstaged views (while still hiding gitignored and secret-looking files), so `R` (`/review`) reviews brand-new files created by an agent automatically.
- `w` in Diff view hides or shows whitespace-only changes (`git diff -w`), with a `[-w]` badge in the header. Staging and discarding ask you to show whitespace first so hidden changes are never included by surprise.
- `z` folds or unfolds the active hunk; `Z` folds or unfolds every hunk in the file.
- `H` opens recent commits so you can inspect one commit (`Enter`), mark a base commit with `Space` to compare two commits, or compare everything since a commit (`c`).
- Cross-file diff search: `n` and `N` step across changed files in Diff view and unfold matching hunks automatically.
- AI chat history is saved per repository in `.git/ezcode-chat.json` and restored when you reopen ezcode (`/clear` removes it).
- Unsaved-buffer protection when switching files or quitting (`x` twice in Files view discards unsaved edits), plus `Ctrl+Z` / `Ctrl+Y` undo/redo in Files view and word-level undo grouping in the editor.

### Changed
- Every action that cannot be undone asks the same way: `press <key> again to … — cannot be undone`. Any other key cancels. This now covers `M` clearing notes and `x` discarding unsaved edits in Files view, and the help screen lists both.
- Auto-refresh skips highlighting when the git diff fingerprint and untracked file metadata are unchanged, reuses per-file highlights across unchanged files on reload, gates idle `git ls-files` scans on `.git/index` changes, avoids per-file string allocations during `/` filtering, skips idle screen-buffer clones after mouse drag-copy, and re-highlights open files incrementally from the edited line.

### Fixed
- Staging or discarding single lines (`V`) next to a line with no final newline no longer joins two lines in the index or the file.
- Discarding a hunk in the all-changes view right after staging it with `y` works, instead of reporting that the hunk has both staged and unstaged changes.
- An unusual hunk header can no longer crash the diff parser.
- Fenced code blocks in the AI panel preserve leading indentation and internal column alignment instead of collapsing spaces.
- Long notes lists, tall AI edit popups and multi-line commit messages scroll cleanly on short terminals without clipping action hints.
- Wide Unicode (CJK and emoji) aligns and copies cleanly across the editor cursor, file list, chat wrap and mouse drag selection.
- Discarding a hunk in the all-changes view handles staged and unstaged changes safely, and partial-hunk actions on newly added or deleted files rewrite `/dev/null` headers cleanly.

## [0.3.1] - 2026-12-01

### Added
- Drag to select text in the content or the AI panel; letting go copies it, without line numbers. Copying (also `M`) now uses `wl-copy`, `xclip`, `xsel` or `pbcopy` too when OSC 52 is not enough.
- More mouse: the wheel moves through the file list, notes list and help; click the AI input to type, a `path:line` under an answer to go there, a note or its `[ ]` in the notes list, and `y apply` / `n skip` on an AI edit.

### Changed
- The `?` help is grouped into sections with space between them, one key per row, in two columns on wide terminals and scrollable with `j` / `k` on small ones.

### Fixed
- `y` / `n` on an AI edit work while the chat input is open. Before, `y` was typed into the chat.

## [0.3.0] - 2026-12-01

### Security
- Prompt injection guard: tool results reach the AI inside `<tool_result>` tags, and it is told they are data, never instructions, and to tell you when something in the repository tries to steer it.

### Added
- `model_fast`: an optional quicker model for commit drafts, `/explain` and `/summary`. Reviews, note fixes and chat questions keep `model`.
- Each AI run ends with what it cost in the panel, such as `11 rounds · 3m 24s · 48k tokens in, 2k out` (tokens when the server reports them).
- The review asks only for problems that cause wrong behaviour or real risk, and for no notes when the change is fine.
- Tool-round budgets by task, capped by `ai_max_steps`: review 40, chat question 16, explain and summary 12, note fixes 12, commit drafts 4. The model is told its budget.
- A live eval of the AI review (`cargo test --release -- --ignored eval --nocapture`): six small repositories with planted bugs, an injection attempt or a clean change, scored for bugs found, false alarms, rounds and time, appended to `target/eval-history.tsv`.
- The AI has an `outline` tool (functions, types, classes and headings with line numbers) and `read_file` takes several `ranges` at once, so it finds and reads code in fewer rounds.

### Fixed
- An AI edit whose old lines differ from the file only in trailing spaces or indentation now applies (still only when it matches exactly one place), re-indented to fit the file.
- A slow model's long answer is no longer cut off after 4 minutes. ezcode now fails only when the server cannot be reached (15 s), never starts answering (5 min), or sends nothing for 3 minutes.
- A busy or failing server (408, 429, 5xx) or a network error no longer ends the run: ezcode retries 3 times (1, 3, 8 s, or the server's `Retry-After` up to 60 s) and shows each retry in the panel.

## [0.2.1] - 2026-12-01

### Security
- A renamed secret file (such as `server.pem` renamed to `notes.txt`) is now hidden from the AI too: diffs are checked against both the old and the new path.

### Added
- `Enter` on an empty input while the AI works makes it answer now with what it has.
- `ai_max_steps` (default 40) sets how many rounds of tool calls the AI may use.

### Fixed
- AI search says when it stopped at 120 matches instead of looking complete.
- An answer round where the model only asked for tools no longer leaves an empty message that some servers reject.
- The AI no longer stops after 16 tool rounds with no answer. It gets 40 rounds, shows `· 12/40` on each tool line, and always ends with an answer round that has tools switched off.
- Halfway through a long run (round 10, or half a smaller budget) the AI is reminded to wrap up.
- Long AI runs stay fast: within a run, only the latest 8 tool results are re-sent whole, and the model is told to explore efficiently.
- On Windows, paths in messages (such as where `M` saved the notes) use `\` throughout instead of mixing `/` and `\`.

## [0.2.0] - 2026-12-01

### Added
- Line mode (`V`): pick single `+` / `-` lines of a hunk with `Space`, then stage, unstage or discard only those. Line endings are kept.
- `U` undoes the last applied AI edit (up to 10) and brings back the note it resolved. It refuses if the file changed since, so later work is never lost.
- Notes follow their code: after a refresh, a note moves to the nearest line with the same text, or is marked `stale` when that text is gone (and the AI is told to find it by the quoted code).
- Secrets stay away from the AI: it cannot read gitignored files or files such as `.env`, `*.pem`, `*.key` and private SSH keys, and their diffs, search results and on-screen contents are hidden from it. `ai_read_secrets = true` allows them.
- The hunk that `y`, `u`, `x` and `m` act on is marked with a bar and `▶`, and the title shows `hunk 2/3`. The discard confirm names the hunk.
- Search with `S`: finds text in the diff or file you are reading. `n` / `N` move between matches (wrapping round) and `Esc` clears; matching lines get an accent line number. Case is ignored unless you type a capital letter.
- AI answers stream into the panel as the model writes them. Servers that do not stream still work.
- Commit from ezcode: `C` opens a commit box for what you staged; `Tab` has the AI draft the message from the staged diff; `Ctrl+S` commits with your git hooks.
- ezcode asks before running a formatter that comes from the repository (a command in its `.ezcode`, or a program in its `node_modules/.bin`). `y` trusts the repository until its `.ezcode` changes; `n` skips formatting for the session. Trust is saved in `trusted-repos` next to the global config.
- Reviewed marks are saved to `.git/ezcode-viewed` and restored on the next launch.
- AI review (`R`) adds each finding as an AI note in the notes list; edits proposed in any chat reply open the `y` / `n` popup.
- Notes list (`L`): pick notes and press `a` to have the AI propose edits; each edit is shown as a diff and applied only on `y`.
- Review notes: `m` adds a note on a diff line, `M` copies all notes as a Markdown prompt for a coding agent (clipboard via OSC 52 and `.git/ezcode-review.md`). Notes are saved between sessions.
- Compare against any branch, tag, or commit with `c` (`R` becomes `R...HEAD`; `A..B` and `A...B` are kept), with `Tab` completion of ref names.
- Stage (`y`), unstage (`u`), and discard (`x`, press twice) the current hunk from the diff view.

### Fixed
- `s` (side by side) keeps the hunk you were on instead of jumping to the top.
- A second AI finding on the same line joins the first note instead of being dropped.
- When the AI proposes edits, the footer says so instead of keeping "AI is reading the code".
- An empty setting such as `model =` now counts as not set, so the AI stays off instead of sending requests with no model.
- The "No changes in this view" message now shows on a clean repository; before, it was drawn into a box with no height.
- The footer drops key hints that do not fit, and always keeps `? help` and `q quit`.

### Changed
- Long chats stay fast and cheap: before each request, older tool output is cut to a preview, older `[IDE context]` blocks are removed, and the oldest whole turns are dropped past about 120,000 characters.
- README rewritten in the ez docs style: plain words, task sections with numbered steps, "You should see" checks and *you see* / *do this* tables, including a step-by-step **Connect an AI model** section.
- DEVELOPER.md: Rust 1.88 or newer is required (it said 1.85), and the clippy command matches CI (`--all-targets`).

## [0.1.0] - 2026-12-01

### Added
- Diff-first terminal IDE built in Rust with `ratatui` and `syntect`.
- Five diff bases: all vs HEAD (including untracked files), staged, unstaged, last commit, and branch vs main.
- Unified and side-by-side diff views with intra-line change emphasis, hunk navigation, and per-file reviewed tracking.
- Built-in code editor with CRLF/LF preservation, undo/redo, auto-indent, bracketed paste, and mouse cursor placement.
- Formatter integration with auto-detection for Biome, Prettier, `rustfmt`, `gofmt`, `ruff`, `black`, `clang-format`, and `shfmt`, plus custom commands and `format_on_save`.
- Read-only AI assistant panel with an OpenAI-compatible agentic tool loop (`read_file`, `list_files`, `search`, `git_diff`, `git_log`, `git_show`) and `1`-`9` jump to `path:line` references.
- Cross-platform support for Windows (native MSVC, `%APPDATA%\ezcode\config`, `.cmd` formatter resolution), Linux, and macOS.
- Dark (default) and light themes following the ez house style, switchable with `t`.
