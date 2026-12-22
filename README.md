# ezcode

ezcode is a code review tool that runs in your terminal. It opens on what changed in your
git repository, so you can read what a coding agent did, keep the good parts and throw away
the rest. You can also edit and format files, and ask an AI about the code.

It is one program with nothing else to install, for Windows, Linux and macOS.

[![test](https://github.com/c4lyp5o/ezcode/actions/workflows/test.yml/badge.svg)](https://github.com/c4lyp5o/ezcode/actions/workflows/test.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

## What it does

- **Opens on the changes.** Every change since your last commit, staged or not, and new
  files too. `s` shows old and new side by side, `w` hides whitespace-only changes, and
  `z` folds a hunk (`Z` folds all in the file).
- **Keep or throw away each change.** `y` stages a block of changed lines, `x` throws it
  away. `V` lets you pick single lines. Line endings stay exactly as they were.
- **Commits without leaving.** `C` commits what you staged. `Tab` asks the AI to draft the
  message from the staged changes, and you edit it first.
- **Remembers what you reviewed.** `v` marks a file reviewed. The mark stays after you
  quit, and clears if the file changes again.
- **Compares branches and commits.** `c` shows what changed since another branch, tag or
  commit, like a pull request. `H` opens recent commits so you can inspect one or compare
  two without a checkout.
- **Notes for your agent.** `m` leaves a note on a line. `M` copies all notes as one
  prompt to paste into your coding agent.
- **An AI that proposes, not writes.** Connect a model and it can review the changes,
  write notes and propose edits. Each edit opens as a small diff, and nothing is written
  until you press `y`. It can run your tests too, each time only after you press `y`.
- **Edits and formats.** `i` edits the file at that line. `Ctrl+F` formats it with Biome,
  Prettier, `rustfmt` or your own command.
- **Dark and light.** Dark by default; `Ctrl+T` switches.

## Quick start

### 1. Install

You need `git`. Pick one:

- **[With Cargo](#with-cargo)**: any system with Rust 1.88 or newer.
- **[From a release](#from-a-release)**: no Rust needed.

#### With Cargo

This builds ezcode and puts it in Cargo's folder, `~/.cargo/bin` (on Windows,
`%USERPROFILE%\.cargo\bin`). The Rust installer adds that folder to your `PATH`.

```bash
cargo install --git https://github.com/c4lyp5o/ezcode
```

#### From a release

No Rust needed. These commands download the latest release and put `ezcode` in
`~/.local/bin`, a folder in your home, so you do not need `sudo`. Run the same commands
again to upgrade.

On Linux (x86_64):

```bash
curl -Lo ezcode.tar.gz https://github.com/c4lyp5o/ezcode/releases/latest/download/ezcode-x86_64-unknown-linux-gnu.tar.gz
tar xf ezcode.tar.gz ezcode
mkdir -p ~/.local/bin
install ezcode ~/.local/bin/
rm ezcode ezcode.tar.gz
```

On a Mac with Apple silicon (M1 or newer):

```bash
curl -Lo ezcode.tar.gz https://github.com/c4lyp5o/ezcode/releases/latest/download/ezcode-aarch64-apple-darwin.tar.gz
tar xf ezcode.tar.gz ezcode
mkdir -p ~/.local/bin
install ezcode ~/.local/bin/
rm ezcode ezcode.tar.gz
```

On a Mac with an Intel chip, use the same commands with
`ezcode-x86_64-apple-darwin.tar.gz` in the first line.

Check that it works:

```bash
ezcode --version
```

You should see `ezcode` and its version number.

Ubuntu and most Linux systems add `~/.local/bin` to your `PATH` when you log in. If you
see `command not found`, add it yourself and open a new terminal. On a Mac, or with zsh:

```bash
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zshrc
```

With bash on Linux:

```bash
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.bashrc
```

On Windows, download `ezcode-x86_64-pc-windows-msvc.zip` (or
`ezcode-aarch64-pc-windows-msvc.zip` on Arm) from the
[Releases page](https://github.com/c4lyp5o/ezcode/releases), unpack it, and put
`ezcode.exe` in a folder on your `PATH`.

Every release also lists each file with its version in the name, and `SHA256SUMS` to
check them.

### 2. Open a repository

Go to a git repository and start ezcode:

```bash
cd /home/you/my-app
ezcode
```

You should see the changed files on the left and the first file's changes on the right.
The header shows how many files changed.

No changes yet? The right side says `No changes in this view`. Press `c` and type a branch
name to see that branch's changes instead.

Press `?` for every key, and `q` to quit.

### 3. Connect an AI model

This is optional. Everything else works without it. See
[Connect an AI model](#connect-an-ai-model).

### Not working?

| You see | Do this |
|---|---|
| `ezcode: /home/you/my-app is not inside a git repository` | Start ezcode inside a git repository, or run `git init` there first. |
| `command not found: ezcode`, or `not recognized` on Windows | The install folder is not on your `PATH`. Add `~/.local/bin` (release) or `~/.cargo/bin` (Cargo), or the folder you put `ezcode` in. |

## Review an agent's changes

A *hunk* is one block of changed lines, with a few unchanged lines around it. The hunk at
the top of the screen is the one keys act on. ezcode marks it with a bar on the left and
`▶` on its first line, and the title shows which one it is, such as `hunk 2/3`.

1. Start ezcode in the repository the agent worked in.
2. Read the changes. `n` and `p` jump to the next and previous hunk. `]` and `[` jump to
   the next and previous file, and `}` and `{` jump straight to the next and previous
   unreviewed file. `S` searches across changed files (`N` and `P` step through matches).
   `z` folds a hunk (`Z` folds all in the file), and `w` hides whitespace-only changes.
3. Keep or throw away changes. `y` stages the hunk (`Y` stages the whole file, or unstages
   it in the staged view). `x` throws the hunk away (`X` throws the whole file's changes
   away): press either twice, because this cannot be undone. To keep only part of a hunk,
   press `V`, pick lines with `j` / `k` and `Space`, then press `y` or `x`. If `w` is
   hiding whitespace, press `w` first so you see every change you stage or discard.
4. Press `v` when a file is done. ezcode marks it reviewed and moves to the next file you
   have not reviewed.
5. Press `m` where you want something changed, and type a note. Notes follow their code
   when lines move. If the code is gone, the note is marked `stale`.
6. Send your notes. `M` copies them as one prompt for your coding agent. Or press `L`,
   pick notes with `Space`, and press `a` to have ezcode's AI propose fixes.

7. Press `C` to commit what you staged. Type a message, or press `Tab` for an AI draft
   you can edit. `Enter` starts a new line and `Ctrl+S` commits. Your git hooks run as
   usual.

### Choose what to compare

ezcode compares against your last commit unless you pick something else. `b` and `B`
cycle through these:

| View | What it shows |
|---|---|
| all changes vs HEAD (the default) | Staged, unstaged and new files |
| staged | What `git commit` would commit now |
| unstaged | Changes you have not staged, and new files |
| last commit | What your last commit changed |
| branch vs main | Everything since your branch left `origin/main`, `origin/master`, `main` or `master`, the first one found |

`y`, `Y`, `x` and `X` work in the first and the unstaged view. `u` and `Y` unstage in the
staged view.

To compare against anything else, press `c` and type a branch, tag or commit. `Tab`
completes the name.

- `main` shows `main...HEAD`: what your branch added since it left `main`, as a pull
  request would.
- `A..B` or `A...B` compares two refs, without a checkout.

Press `H` to pick from recent commits instead of typing a hash. `Enter` inspects one
commit, `Space` marks a base commit so `Enter` on another compares the two, and `c`
compares everything since that commit.

`b` brings back the views above. You cannot stage or throw away changes in a compare.

## Connect an AI model

The AI panel, review notes and AI fixes need a model. ezcode talks to any server that
speaks the OpenAI Chat Completions API. Without one, everything else still works.

You need three things:

- **Base URL**: the address of the API, the part before `/chat/completions`.
- **API key**: from your provider. A local server may not need one.
- **Model**: the model's name, exactly as your provider writes it. The model must support
  tool calls.

Find yours here:

| Provider | `base_url` | `api_key` | `model`, for example |
|---|---|---|---|
| OpenAI | `https://api.openai.com/v1` | your OpenAI key | `gpt-4o-mini` |
| OpenRouter | `https://openrouter.ai/api/v1` | your OpenRouter key | `openai/gpt-4o-mini` |
| [ezllm](https://github.com/c4lyp5o/ezllm) | `http://127.0.0.1:20129/v1` | your ezllm key | `myprovider/model-name` |
| Ollama, on your computer | `http://localhost:11434/v1` | leave it out | `qwen2.5-coder` |

The AI reads your code with its tools and sends what it reads to this address. For code
that must stay on your computer, use a local server such as Ollama.

ezcode keeps secrets out of it. The AI cannot read files that git ignores, or files that
usually hold keys: `.env` (but not `.env.example`), `*.pem`, `*.key`, private SSH keys,
`.npmrc`, `.netrc` and `credentials.json`. Their diffs and search results are hidden too.

### 1. Write the config file

Pick your system.

**Linux and macOS.** This makes the file and lets only you read it. Put your own values in
the three lines first.

```bash
mkdir -p ~/.config/ezcode
cat > ~/.config/ezcode/config <<'EOF'
base_url = https://api.openai.com/v1
api_key = sk-your-key
model = gpt-4o-mini
EOF
chmod 600 ~/.config/ezcode/config
```

**Windows.** Run this in PowerShell. Put your own values in first.

```powershell
New-Item -ItemType Directory -Force "$env:APPDATA\ezcode" | Out-Null
Set-Content "$env:APPDATA\ezcode\config" "base_url = https://api.openai.com/v1`napi_key = sk-your-key`nmodel = gpt-4o-mini"
```

For Ollama, leave out the `api_key` line.

### 2. Check it

Start ezcode inside any git repository and press `a`.

```bash
ezcode
```

The panel title shows `AI · gpt-4o-mini`, with your model's name. Type `hi` and press
`Enter`.

You should see the model's answer. Long code blocks fold into a single line, such as
`Show rust · 24 lines`. Click that line to open or close the block. With the chat input
focused, use `Tab` or `Shift-Tab` to select a block and `Ctrl-O` to open or close it.
Press `Esc` to leave the input, and `Esc` again to hide the AI panel.

### 3. Try a review

Press `R`. The AI reads the changes and adds each finding to your notes. Press `L` to see
them, `Space` to pick the ones to fix, and `a` to ask for edits. Each edit opens as a small
diff: `y` applies it, `n` skips it. `U` undoes the last edit you applied.

When you apply an edit and formatting on save is on, ezcode formats the file with your formatter,
unless that formatter still needs your trust (see [Edit and format a file](#edit-and-format-a-file)).
Your next message tells the AI which edits you applied, skipped or undid, and which could not be
applied, so it does not guess.

A chat message or a note fix can take up to 50 rounds of tool calls, so the AI can finish work
such as fixing failing tests in one go. Questions usually take a few. If the AI stops before the
task is done, it ends with a progress note (`@@@ PROGRESS`: what is done, what is next, what is
open), and the chat says `progress saved`. Type `continue` and it picks up from that note. Files
it read just before that are still unchanged stay in its context, so it does not read them again.

You can also ask for a change in the chat, such as "add a `--json` flag". Edits the AI
proposes open the same way.

The AI can also propose a new file, such as a test script. It opens as `AI new file` and
is created only when you press `y`. It cannot replace a file that already exists. `U`
deletes the new file again.

### Not working?

| You see | Do this |
|---|---|
| Panel title `AI · not configured` | `model` is missing. Check the file is where step 1 puts it and has a `model = …` line. |
| `HTTP 401: …` | The API key is wrong or missing. |
| `HTTP 404: …` | The model name is wrong, or `base_url` is missing its last part (often `/v1`). |
| `request failed: …` | ezcode cannot reach `base_url`, even after 3 retries. Check the address. For Ollama, check it is running. |
| `⚙ retrying in 3s (HTTP 502)` | The server is busy or failing for a moment. ezcode tries 3 more times on its own; `Ctrl-C` stops it. |
| `bad response (HTTP …)` | `base_url` is not an OpenAI-compatible API. It must be the part before `/chat/completions`. |
| `(the AI used all 50 tool rounds without an answer: …)` | The model kept calling tools. Ask a narrower question, raise `ai_max_steps`, or use a stronger model. |
| `HTTP 400: … prompt_cache_key …`, `HTTP 400: … max_completion_tokens …` or `HTTP 400: … reasoning_effort …` | Your server does not support one of the optional request fields. Set `ai_prompt_cache = false`, set `ai_max_output_tokens = 0`, or set `ai_reasoning_effort = off`. |
| An answer takes too long | Press `Enter` on an empty input while the AI works: it answers with what it has after the current step. |
| `the model sent nothing for 600s, so ezcode stopped waiting…` | The model was still thinking, or the server stalled. Ask again with a smaller request, or raise `ai_timeout`. The line `thinking… 2m 14s` shows how long the current wait has lasted. |
| `AI proposed no edits — see the AI panel (a)` | The model answered without edits. Read its reason in the AI panel (`a` opens it), or use a stronger model. |
| `AI proposed 1 edit(s) ezcode can't apply: file missing, already exists or outside the repo` | The edit names a file that is not there, a new file whose path is taken, or a path outside the repository or in `.git`. Ask the AI to check the path. |

### Other ways to set it

ezcode reads settings in this order. The first one that is set wins:

1. Environment variables.
2. `.ezcode` or `.ezcode.conf` in the repository's top folder, for one repository (`model` and `ai_max_steps` only).
3. The global config file from step 1.

| Setting | Environment variable | Default |
|---|---|---|
| `base_url` | `EZCODE_BASE_URL` or `OPENAI_BASE_URL` | `https://api.openai.com/v1` |
| `api_key` | `EZCODE_API_KEY` or `OPENAI_API_KEY` | none: no `Authorization` header is sent |
| `model` | `EZCODE_MODEL` | none: the AI stays off |
| `ai_read_secrets` | `EZCODE_AI_READ_SECRETS` | `false`: `true` lets the AI read ignored and secret files, and gives its commands secret-looking variables |
| `ai_max_steps` | `EZCODE_AI_MAX_STEPS` | `50`: the most rounds of tool calls before the AI must answer (1 to 200). Chat and note fixes get all of it; a review gets 15, explain and summary 8, a commit draft 4 |
| `ai_prompt_cache` | `EZCODE_AI_PROMPT_CACHE` | `true`: sends a stable `prompt_cache_key`; set it to `false` if your server rejects that field |
| `ai_max_output_tokens` | `EZCODE_AI_MAX_OUTPUT_TOKENS` | `4096`: sends `max_completion_tokens`; set it to `0` if your server rejects that field. At 4096, chat messages and note fixes start at 16384 (less when `ai_context` is small), and a cut-off reply is asked for again with up to 32768. Any other value is used as set and never raised |
| `ai_reasoning_effort` | `EZCODE_AI_REASONING_EFFORT` | `low`: low effort for tool rounds; medium for the final answer, for the rounds after the AI is told to wrap up, and for the round after a command or check fails. Set `medium`, `high` or `xhigh` for more thought, or `off` to send none. Models that cannot reason are asked again without it. You can also switch it live with `E`, `Ctrl+E`, clicking `effort` on the AI header, or `/effort` |
| `ai_commands` | `EZCODE_AI_COMMANDS` | none: commands the AI may run without asking, separated by commas. See [Let the AI run commands](#let-the-ai-run-commands) |
| `ai_run_commands` | `EZCODE_AI_RUN_COMMANDS` | `true`: `false` stops the AI from asking to run commands at all |
| `ai_timeout` | `EZCODE_AI_TIMEOUT` | `600`: seconds the model may stay silent before ezcode stops waiting (30 to 3600). Reasoning models can think for minutes before they write |
| `ai_context` | `EZCODE_AI_CONTEXT` | `200k`: your model's context window, such as `32k`, `128k` or `1m` (16k to 2m). Set it lower for a smaller model, or it will hit the limit and recover more often. You can also change it for this session with `/context`. Unset on an ezllm gateway, it is the one ezllm has for the model |
| `ai_compact_at` | `EZCODE_AI_COMPACT_AT` | `0.9`: how full the context window may get before ezcode compacts earlier turns and shortens the AI's older tool output, such as `0.8` or `75%` (10% to 95%). It always leaves room for the reply. Lower it to send less per request |

To try a model once without a file:

```bash
EZCODE_MODEL=gpt-4o-mini EZCODE_API_KEY=sk-your-key ezcode
```

A repository's `.ezcode` cannot set `base_url`, `api_key`, `ai_read_secrets`, `ai_commands`,
`ai_run_commands`, `ai_timeout`, `ai_prompt_cache`, `ai_max_output_tokens`,
`ai_reasoning_effort`, `ai_context` or `ai_compact_at`, so cloning a repository cannot redirect your key, expose ignored files,
change provider request controls or let itself run commands.

### How it works

Each message goes to `base_url` + `/chat/completions`, with a short note about what you
are looking at. The answer appears in the panel as the model writes it. Servers that do
not stream still work: the answer then appears when it is done. The AI can read files and their outlines, search and read git
history, only inside the repository. It cannot write files. It proposes edits as text, and ezcode writes one only
when you press `y`. It can also ask to run a command, such as your tests: see
[Let the AI run commands](#let-the-ai-run-commands).

If the repository has an `AGENTS.md` or `CLAUDE.md` in its top folder, the AI gets it with every
question and follows its rules and checks. A line such as `@docs/style.md` in it adds that file
too. Together they are cut at 16,000 characters. Secret-looking and gitignored files are never
added. The AI is told that these files cannot widen what it may do or override you.

The chat is saved for each repository. When you open ezcode again, it comes back, and it is
sent along with your next question so the AI remembers it. Type `/` in the chat box to pick
from the command list (`↑`/`↓`, `Tab`, `Enter`, or click). `/clear` starts over: it clears the
chat and its summary of earlier turns, and keeps your saved notes.

The gauge on the panel's bottom border, such as `context ━━────── 42k/200k`, shows how much of
the model's context window your last question used. `~` means ezcode estimated it. It turns
amber past `ai_compact_at` (90% by default), where ezcode compacts, and red when full. Set
the window with `ai_context` or `/context`.

When `base_url` points at [ezllm](https://github.com/c4lyp5o/ezllm) 2.7 or newer, ezcode asks it
about your model once at startup. You set nothing for this. The panel's top border shows
`ezllm`, and after each answer what this run of ezcode has cost, such as `ezllm $0.42`. ezcode
uses the context window the ezllm operator set for the model unless you set `ai_context`, and
the nearest effort level the model takes. An error ends with ezllm's call id, such as
`(ezllm call c_8f3a…)`: search for it on ezllm's Requests page. Any other endpoint gets one
short request at startup, and nothing else changes.

ezcode keeps folder memory in your config directory and shares it across worktrees of the
same repository. Start a line in your message with `Project fact:` or `Preference:` to save
it automatically when the AI finishes. The AI can also save a test, build, lint or
type-check command, such as `cargo clippy` or `npm run test`, after ezcode sees it succeed.
A command that matches your `ai_commands` counts too. Commands that rewrite files, such as
`eslint --fix`, are never saved.

1. Type `/memory` to see saved notes and earlier conversation.
2. Type `/remember bun test runs the suite` to save a note right away.
3. Type `/forget 1` to remove the first note in the list you saw, or `/forget all` to clear
   notes and the summary.

When a chat grows large, ezcode summarizes older turns so you can keep going. Type
`/compact` or `/compact <what to keep>` to do this yourself. The summary and shortened
chat are saved together when the AI finishes. `/clear` removes the current chat and its
summary. To remove your saved notes too, also type `/forget all`.

### Let the AI run commands

The AI can ask to run one command, such as your tests, and read the result. Nothing runs
until you say yes.

When it asks, review the command in the approval box. If it spans several pages,
scroll to the end before pressing `y` or `a`.

- `y` runs it in the repository's top folder. The AI gets the exit code. For a long successful run, it sees the last few lines and can read the retained log during the same answer without running the command again. Failed runs include diagnostics immediately.
- `a` runs it too, and stops asking about commands that start the same way until you close
  ezcode. It is offered for tests, builds, lints and type checks, such as `cargo test` or
  `npm run lint`, and for `grep` and `rg`. The box says what it allows, for example
  "a also runs every `cargo test` command without asking until ezcode closes."
- `n` or `Esc` skips it. The AI is told, and carries on without it.
- `Ctrl+C` skips it and stops the AI.

You should see a line in the chat such as `bun test → exit code 0 after 2.4s`.

A command runs as you, with your files and network. Tests and builds run the repository's
own code, so read the command before you press `y`.

The box warns you in red, under the command, in two cases. Press `n` unless you can read and
trust all of it:

- `It runs inline code`: code passed to a shell or interpreter, such as `sh -c '…'`,
  `bun -e '…'` or `python -c '…'`. That code can do anything it says.
- `It contains encoded or generated code`: text that only becomes code when it runs, such
  as long hex or base64, `eval`, or `String.fromCodePoint`. You cannot check it in the box.

It runs one program with plain arguments. Pipes, `&&`, `;`, redirects and `$VARIABLES` are
refused, so a command cannot hide a second one. It stops after 10 minutes.

When a command ends, times out or is cancelled, anything it started in the background stops
too, so a dev server cannot keep running unseen.

A command never sees `EZCODE_API_KEY` or `OPENAI_API_KEY`, nor variables whose names look
secret, such as `GITHUB_TOKEN`, `AWS_SECRET_ACCESS_KEY` or `PGPASSWORD`. If one of their values
shows up in the output anyway, the AI sees `[hidden]`. `ai_read_secrets = true` passes the
secret-looking variables through, but never the two key variables.

Some commands are refused before you are asked, and adding them to `ai_commands` does not
change that. The AI is told why, and the chat shows a line such as
`refused: rm -rf src (rm: deleting files is not allowed …)`.

| Refused | Why |
|---|---|
| Paths outside the repository, such as `~/…`, `/etc/…` or `../..`, and anything in `.git` | The AI stays in your project. The system temp folder is allowed. |
| Deleting files (`rm`, `del`) | Changes go through edits you review instead. |
| `git` commands that change the repository or reach a remote (`commit`, `push`, `reset`, `checkout`, …) | Reading the history (`log`, `diff`, `show`, `status`) still works. |
| Containers the AI did not start in this session: stopping, removing, `exec`, `logs` or `inspect` | Your other services stay untouched, and their settings can hold secrets. It may use and stop the containers it started by their full container IDs. |
| `docker` commands that change images, volumes, networks or the engine, and `docker run` with `--privileged`, a host network or another network | They reach beyond this project. A detached container must have a `--name`. |
| `docker run` or `docker create` with an option ezcode does not know, behind a wrapper such as `env`, or by a path such as `./docker` | ezcode must be sure which containers the AI started, so it can stop them. |
| `sudo`, `ssh`, killing processes, starting or stopping system services | They act on this machine or others. |
| System or global installs (`apt`, `brew`, `npm -g`, `pip install`, `cargo install`) | Ask for those yourself. Installs inside the project, such as `npm install`, still work. |
| Database clients such as `psql` | The AI connects only inside a container it started (`docker exec <container-id> psql …`). |
| Network requests to anything but `localhost`, and options such as `--proxy` or `--resolve` that send them elsewhere | Nothing leaves your machine through a command. |
| Files that look like they hold secrets, such as `.env`, `id_rsa` or `server.key` | The AI's other tools hide them too. `ai_read_secrets = true` allows them. |
| Shells given an inline command (`sh -c`, `bash -lc`, `cmd /c`, `powershell -Command`) and `env` on its own | They would get around these rules, or print secrets. |
| Options, variables and wrappers that make a program run another one, such as `rg --pre`, `fd -x`, `env GIT_PAGER=…`, `env LD_PRELOAD=…`, `xargs` or `nohup` | They would get around these rules. `env`, `timeout`, `npx` and `uv run` still work: the rules check the command they start. |

These rules cover what the AI runs directly. They are not a sandbox: a test suite or script
you approve can still do whatever its code does.

The AI can also check its edits before it proposes them. It asks to run a command, such as
your tests, in a temporary copy of the repository with its edits applied. The approval box
then starts with `Run in a temporary copy of the repository with 2 proposed edit(s) applied`.

- The copy holds the files git tracks plus new files it does not ignore. Secret-looking files
  stay out unless `ai_read_secrets = true`.
- `node_modules`, `.venv` and `venv` are linked in, so installed packages work. On Windows this
  needs Developer Mode; without it the AI is told the folder is missing.
- In a Rust project the build goes into your own `target` folder, so it does not start from
  scratch. Your next build may recompile the crate it changed.
- Edits are tried as written, without your formatter.
- The same rules and the same `y` apply, and `ai_commands` counts the same way. Your files
  stay unchanged, and the copy is deleted when the command ends.

You should see a line in the chat such as `checked edits: cargo test → exit code 0 after 9.1s`.
The edits still reach you as proposals: nothing is written until you press `y`.

Some commands still ask after `a`, because they reach further: one that rewrites files, such
as `--fix`, a recursive `grep -r`, which reads gitignored files such as `.env`, and an `rg`
that reads ignored or hidden files (`--no-ignore`, `--hidden`, `-u`).

To stop being asked for good, list the commands you trust in your global config file. A
command matches when it starts with the words of one entry, so `bun test` also allows
`bun test tests/qr.test.js`. An entry must name the program: `npx` on its own allows nothing,
while `npx vitest` allows `npx vitest run`:

```ini
ai_commands = bun test, cargo test
```

A repository's own `.ezcode` cannot set this. To turn the feature off:

```ini
ai_run_commands = false
```

### Let the AI read other folders

The AI can read files outside the repository when you say yes, such as a method in another
project (`~/workspace/acme-api`) or a folder of notes or instructions it should follow.
Ask for it in the chat, naming the folder.

When it asks, the box says `Read this file?` and names the folder.

- `y` lets it read that file.
- `a` lets it read anything in that folder until you close ezcode. The folder is the git
  repository the file is in, or else the file's own folder.
- `n` or `Esc` skips it. The AI is told, and carries on without it.

What it reads goes to your AI provider, as your repository's files do. It can only read
there: its edits and commands stay in your repository.

Some folders are never read, even if you say yes:

- your home folder itself, and anything outside your home folder and the temp folder
- folders that hold keys or logins, such as `~/.ssh`, `~/.aws`, `~/.gnupg`, `~/.kube`,
  `~/.docker`, browser profiles and ezcode's own config folder, and any folder that holds
  one, such as `~/.config`

In the folders it may read, secret-looking files stay hidden even with
`ai_read_secrets = true`, and so do files whose names suggest a token or login, such as
`auth.json`, `cookies`, `bridge.token` or a database. The chat shows a refusal as a line
such as `refused: read ~/.ssh/config (…)`.

## Edit and format a file

`Enter` opens the file at the line on screen. `i` opens it and starts editing there.
`Esc` stops editing, and `Ctrl+S` saves. ezcode keeps each file's line endings, CRLF or LF.

`Ctrl+F` formats the file. ezcode picks the formatter like this, and the first
match wins:

1. A rule in your config, such as `format.ts = biome` or your own command.
2. The repository's own setup: `biome.json` or `biome.jsonc`, then `.prettierrc*` or
   `prettier.config.*`.
3. Biome or Prettier in the repository's `node_modules/.bin`.
4. A formatter for the language on your `PATH`: `rustfmt`, `gofmt`, `ruff`, `black`,
   `clang-format` or `shfmt`. `rustfmt` gets the edition from the crate's `Cargo.toml`.

Your own command gets the file's text on its input and must print the formatted text.
`{file}`, `{rel}` and `{root}` in it become the file's full path, its path inside the
repository, and the repository's folder.

A formatter can come from the repository itself: a command in its `.ezcode`, or a program
in its `node_modules/.bin`. That would run the repository's code as you, so ezcode shows
what it would run and asks first:

- `y` trusts the repository. ezcode remembers it, and asks again if the repository's
  `.ezcode` changes.
- `n` skips formatting until you quit. A save still goes ahead, without formatting.

Formatters on your `PATH`, and commands in your global config, never ask.

## Settings

ezcode reads a global file, then the repository's own file. Settings in the repository's
file win.

| System | Global file |
|---|---|
| Linux | `~/.config/ezcode/config`, or `$XDG_CONFIG_HOME/ezcode/config` if that is set |
| macOS | `~/.config/ezcode/config`, or `~/Library/Application Support/ezcode/config` |
| Windows | `%APPDATA%\ezcode\config`, or `%USERPROFILE%\.config\ezcode\config` |
| One repository | `.ezcode` or `.ezcode.conf` in the repository's top folder |

Each line is `name = value`. Lines that start with `#` are ignored.
[`config.example`](config.example) has them all:

```ini
theme = dark

format_on_save = true
tab_width = 4

base_url = https://api.openai.com/v1
api_key = sk-your-key
model = gpt-4o-mini
ai_max_steps = 50
ai_prompt_cache = true
ai_max_output_tokens = 4096
ai_context = 200k
ai_compact_at = 0.9

format.ts,tsx,js,jsx,json = biome
format.css,html,md,yaml = prettier
format.rs = rustfmt
format.go = gofmt
format.py = ruff
format.sql = sql-formatter --language postgresql
```

| Setting | Environment variable | What it does |
|---|---|---|
| `theme` | `EZCODE_THEME` | `dark` (default) or `light` |
| `format_on_save` | `EZCODE_FORMAT_ON_SAVE` | `true` formats each file when you save it |
| `tab_width` | `EZCODE_TAB_WIDTH` | Spaces that `Tab` inserts in the editor |
| `format.<ext>` | none | The formatter for those extensions: a name above, or your own command |
| `base_url`, `api_key`, `model` | see [Connect an AI model](#connect-an-ai-model) | The AI model |

An environment variable wins over both files.

## Files ezcode keeps

ezcode keeps its own state in the repository's git folder, so git never shows it as a
change. Delete a file to reset it.

| File | What it holds |
|---|---|
| `.git/ezcode-viewed` | Which files you marked reviewed |
| `.git/ezcode-notes.json` | Your notes, and the AI's |
| `.git/ezcode-chat.json` | Your AI chat history for this repository (`/clear` resets it) |
| `.git/ezcode-review.md` | The notes you last copied with `M` |

The list of repositories you trusted to run a formatter is `trusted-repos`, next to your
global config file. Delete a line to stop trusting that repository.

## Keys

Press `?` inside ezcode for this list.

| Key | What it does |
|---|---|
| `j` / `k`, `↑` / `↓` | Scroll, or move in the file list |
| `n` / `p` | Next / previous hunk, or changed block in a file |
| `]` / `[` | Next / previous file |
| `}` / `{` | Next / previous unreviewed file |
| `S` | Search the changes or this file; then `N` / `P` go to the next / previous match, `Esc` clears |
| `Tab` | Switch between the file list and the content |
| `b` / `B` | Next / previous view (what to compare against) |
| `c` | Compare against a branch, tag or `A..B` range |
| `H` | Pick a commit or range from the log |
| `s` | Switch between one column and side by side |
| `v` | Mark the file reviewed, or unmark it |
| `y` / `u` | Stage / unstage the hunk at the top |
| `x` | Throw away the hunk at the top (press twice; cannot be undone) |
| `Y` / `X` | Stage or unstage the whole file / throw away the whole file's changes (press twice; cannot be undone) |
| `V` | Line mode: `Space` picks lines, then `y` / `u` / `x` act on just those; `Esc` leaves |
| `m` / `M` | Note on the line at the top / copy all notes (press `M` again to clear them; cannot be undone) |
| `L` | Notes list: `Space` pick, `a` ask the AI to fix, `Enter` go to, `d` delete (press twice) |
| `C` | Commit what you staged (`Tab` AI draft, `Ctrl+S` commit, `Esc` cancel) |
| `U` | Undo the last AI edit you applied, if the file has not changed since |
| `f` | Switch between the changes and all files |
| `Enter` | Open the file at the line on screen |
| `i` | Edit at the line on screen (`Esc` stops) |
| `Ctrl+S` | Save |
| `Ctrl+F` | Format the file |
| `Ctrl+Z` / `Ctrl+Y` | Undo / redo while editing |
| `x` | In Files, throw away unsaved edits (press twice; cannot be undone) |
| `a` / `Esc` | Ask the AI / hide the AI panel |
| `e` | AI explains this change; in Files, the lines you dragged over or the lines on screen |
| `R` | AI reviews all changes; its findings become notes |
| `E` / `Ctrl+E` | Change the AI's reasoning effort |
| `1`–`9` | Go to a `path:line` the AI mentioned |
| `Ctrl+T` | Switch dark and light |
| `Ctrl+R` | Refresh |
| `/` | Filter the file list |
| `q` / `Q` | Quit (`Q` quits without saving) |
| `Ctrl+C` | Stop the AI's answer, or quit (press twice if edits are unsaved) |

### Mouse

- **Wheel**: scrolls what is under it: the file list, the content, the AI panel, the notes list or the `?` help.
- **Click**: a file to open it, the space left of a file in the changes list to mark it reviewed (`✓`) or unmark it, a line to place the cursor in a file, the AI input to type, or a `path:line` under an answer to go there.
- **Double-click**: a file to move to its contents, a diff line to open that line in Files, or a line in Files to start editing there.
- **In the notes list**: click a note to select it, or its `[ ]` to pick it.
- **On an AI edit**: click `y apply` or `n skip`.
- **Drag**: selects text in the content or the AI panel. Letting go copies it, and the footer says `copied 3 lines to the clipboard`. Code is copied without line numbers or `+` / `-` marks. In Files, `e` then explains the lines you dragged over.
- **Scrollbar**: drag the bar on the right edge of the content to scroll.

Clicks never commit or run a formatter.

Copying uses your terminal's clipboard support (OSC 52), which also works over SSH. On a Linux desktop it also uses `wl-copy`, `xclip` or `xsel` if you have one, and `pbcopy` on macOS. For your terminal's own selection instead, hold `Shift` while you drag (`Option` in macOS Terminal).

## Documentation

| Document | Contents |
|---|---|
| [DEVELOPER.md](DEVELOPER.md) | Building, testing, code layout and releases |
| [CHANGELOG.md](CHANGELOG.md) | Detailed change history |
| [VERSION.md](VERSION.md) | Current version and release history |
| [AGENTS.md](AGENTS.md) | Rules for AI agents and maintainers |

## License

[MIT](LICENSE)
