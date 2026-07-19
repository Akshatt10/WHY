# why

> Your team's memory. It builds itself from your git history, gets sharper when
> you correct it, travels with `git fetch`, and answers like the original author.

**`why`** is a terminal-native tool that turns a repository's history into a
searchable memory of engineering intent — what changed, when, and *why*.
It ingests the history you already have, quietly enriches it as you commit,
and answers questions with real citations.

Reasons live in **git notes** (`refs/notes/why`), so they sync through the
remote your team already uses — same push, same auth, no server, no account.
A teammate clones the repo, runs `why init`, and your recorded reasoning is
already on their machine. Everything stays inside your infrastructure; nothing
leaves it unless you explicitly opt into a cloud LLM.

## 60-second demo

```bash
# 1. Install
curl -LsSf https://github.com/Akshatt10/WHY/releases/latest/download/why-installer.sh | sh

# 2. Initialize — this ingests and indexes your existing history
cd your-project
why init
#   ✓ Ingested 214 commits from history
#   ✓ Indexed 214 items for semantic search

# 3. Ask immediately — no setup, no typed reasons needed yet
why ask "why did we switch away from JWT?"
#   #1  a1b2c3d  2024-01-15  (72%)  ±127
#     commit: switch auth from JWT to session cookies
#     files: src/auth.rs, src/middleware.rs, src/session.rs

# 4. See the story of a file before opening it
why here src/payments.rs
#   14 changes · first 2023-11-02 · last 2024-06-19 · ±812 lines total  ⚠ hotspot
#   History
#   2024-06-19 5c92aa5 switch payment retries to idempotency keys
#             why: Stripe was sending duplicate webhook events
#   ...
#   Often changes with
#   → src/webhooks.rs (9×)

# 5. Find out why a line exists
why blame src/payments.rs:42

# 6. Commit as usual — meaningful commits get a one-keystroke memory prompt
git commit -m "add refund path"
#   why: commit d43d42a looks significant
#   → Large change: 147 lines modified (threshold: 30)
#   draft: "feat: partial refunds"        ← auto-drafted from your branch name
#   [Enter] save draft · type your own · [n] skip · auto-skip 30s:

# 7. Share the memory with your team — reasons ride your existing remote
why sync
#   ↓ 3 new reasons pulled in · 1 exported to notes
#   ↑ notes pushed to origin
```

## The idea

Most of engineering is understanding existing code, and the hardest part —
*why it's like this* — is the one thing that never gets written down. AI
assistants can explain what code does, but they can only guess at intent,
because intent isn't in the repo.

`why` collects intent from every place developers already leak it (commit
messages, merge/PR messages, branch names, issue refs) and adds a
near-zero-friction way to capture the rest at commit time. The result is a
memory that no tool can reconstruct after the fact.

## Install

**macOS / Linux** — no Rust required:

```bash
curl -LsSf https://github.com/Akshatt10/WHY/releases/latest/download/why-installer.sh | sh
```

**From source** (any platform with Rust 1.75+):

```bash
git clone https://github.com/Akshatt10/WHY.git
cd WHY
cargo install --path .
```

> First `why init` downloads a ~30MB embedding model (one-time, cached in
> `~/.cache/why/models` for all repos). Windows prebuilt binaries are coming;
> use `cargo install` or WSL meanwhile.

## Commands

| Command | Description |
|---------|-------------|
| `why init` | Set up in the current repo: store, hook, notes sync, **history backfill + index** |
| `why ask "question"` | Semantic search over recorded intent, with citations |
| `why here <file>` | The story of a file: changes, reasons, churn, co-changed files |
| `why blame <file>:<line>` | git blame, but returns the *intent* behind the line |
| `why sync` | Share reasons with the team: fetch, merge, and push git notes |
| `why doctor` | Health check for capture, sync, and the index — with fix hints |
| `why log` | Recent recorded reasons |
| `why status` | Store statistics, pending index, config |
| `why config [key] [value]` | Get/set configuration |

`ask`, `blame`, `here`, `log`, and `status` all take `--json` for scripting
and editor integrations.

## How it works

1. **`why init`** creates `.why/store.db` (SQLite — a rebuildable local
   index, not the source of truth), installs a `post-commit` hook, configures
   git to fetch shared reasons (`+refs/notes/why:refs/notes/origin/why` plus
   `notes.rewriteRef` so rebases keep notes attached), imports any reasons
   the clone already brought down, then backfills up to `backfill_limit`
   (default 1000) historical commits and embeds them locally
   (all-MiniLM-L6-v2 via ONNX — a one-time ~30MB download to
   `~/.cache/why/models`, shared across repos).

2. **On each commit** the hook stores commit metadata instantly — it never
   loads the embedding model, so commits stay fast. If the commit looks
   *meaningful* (big non-lockfile diff, new source file, dependency change,
   or touching a hotspot file), it prompts once, pre-filled with an
   auto-drafted reason built from your branch name and the shape of the
   change. Enter accepts, typing replaces, `n` skips, and it auto-skips
   after 30s. CI is never prompted. The reason is written to the commit's
   git note — that's the record that travels.

3. **`why ask`** first picks up any reasons a `git fetch` brought down, then
   indexes anything new (lazily, off the commit path), embeds your question,
   cosine-ranks it against every stored reason and commit message, and prints
   ranked matches with hashes, dates, files, and a confidence score. Nothing
   is ever fabricated: answers are citations.

## Team memory — how sharing works

Reasons are stored as **git notes** under `refs/notes/why`, one JSON line per
reason. That single decision buys a lot:

- **No new infrastructure.** Notes push and fetch through the remote you
  already have: `why sync` is just fetch → merge → push under the hood.
- **Concurrent edits can't conflict.** Two teammates recording reasons on the
  same commit merge as a set union, using git's own `cat_sort_uniq` notes
  strategy — the line-per-reason format exists precisely for this.
- **No lock-in.** Every reason is readable with stock git:
  `git notes --ref=why show <commit>`. If `why` disappears tomorrow, your
  team's reasoning doesn't.
- **Fetches can't clobber.** Remote notes land in a tracking ref
  (`refs/notes/origin/why`); merging into your local notes is always explicit.

`why init` wires up the refspecs (the step everyone forgets with raw git
notes), migrates any pre-existing local store out to notes, and `why doctor`
tells you exactly what's healthy and what to run when it isn't. Commits that
leave branch history (e.g. squash merges) keep their reasons — they stay
searchable and are reported by `doctor` as historical.

Prefer the old fully-local behavior? `why config sync_mode local`.

## Using an LLM with `why` (optional)

Out of the box, `why ask` returns **ranked raw matches** — real commits with
relevance scores. Fully useful, fully offline. Adding an LLM upgrades that
list into a **written answer with citations**:

```
# without an LLM                          # with an LLM
  Matches                                   Answer
  #1 7c73fad (57%) trigger time             The n8n trigger time was moved to
     changed to 10:30 PM                    10:30 PM on 2026-04-06 [7c73fad].
  #2 ...                                    A validation node was added later
                                            to confirm real sends [40c58e0].
```

The LLM is sandboxed: it only sees your retrieved commits, must cite hashes,
and is instructed to reply *"Not enough recorded context"* rather than guess.
It cannot invent history.

### Setup — two halves

**Half 1 — pick a provider (stored per repo):**

| Provider | Command | Cost | Notes |
|----------|---------|------|-------|
| Ollama | `why config llm_provider ollama` | Free | 100% local & private. `brew install ollama && ollama pull llama3.1` first. Also unlocks smarter commit-time drafts. |
| OpenAI | `why config llm_provider openai` | ~fractions of a cent per question | Needs an API key |
| Anthropic | `why config llm_provider anthropic` | ~1–2¢ per question | Needs an API key |

**Half 2 — the API key goes in your shell, NOT in the project:**

```bash
# zsh (macOS default) — one time, works for every repo on your machine
echo 'export OPENAI_API_KEY=sk-...' >> ~/.zshrc      # or ANTHROPIC_API_KEY
source ~/.zshrc
```

Things that deliberately **don't** work:
- ❌ `why config openai_api_key ...` — keys are never written to disk by `why`
- ❌ putting the key in the project's `.env` — `why` doesn't read `.env` files
- ⚠️ if a key ever leaves your machine (pasted in a chat, committed, screenshotted),
  revoke it and make a new one

**Verify** with `why status`:

```
→ LLM provider: openai                    ✅ both halves wired, synthesis on
→ LLM provider: none (raw matches only)   ❌ key missing from environment
```

### The confidence gate

`why` refuses to run the LLM on weak evidence: if retrieval confidence is
below `confidence_threshold` (default `0.3`), you get raw matches with the
note *"LLM synthesis available but confidence too low."* On a fresh store
with no recorded reasons, scores run low — lower the gate while your memory
grows:

```bash
why config confidence_threshold 0.2
```

Scores rise naturally as you record reasons: a stored *"moved trigger to
10:30 PM because recruiters read email at night"* matches intent-questions
far better than any commit message.

### Asking good questions

`why` answers questions about **change and intent** — not "explain this
project" (that's an AI IDE's job):

- ✅ `why ask "why did the trigger time change?"`
- ✅ `why ask "when was retry logic added and why?"`
- ❌ `why ask "what is this repo?"` — nothing in history matches a question
  like this; expect low scores

### Privacy note on drafting

Commit-time reason *drafting* only uses a cloud LLM if you explicitly opt in
(`why config draft_use_cloud_llm true`) — otherwise only local Ollama drafts,
because drafting would send commit metadata on every commit. `why ask`
synthesis sends retrieved commit context only when you invoke it.

## Configuration

| Key | Default | Description |
|-----|---------|-------------|
| `sync_mode` | `notes` | `notes` = share via git notes; `local` = SQLite only |
| `min_lines_changed` | `30` | Lines threshold to trigger the prompt (lockfiles/generated files don't count) |
| `hotspot_threshold` | `20` | Prior changes before a file counts as a hotspot |
| `prompt_timeout_secs` | `30` | Auto-skip the prompt after this (0 = wait) |
| `backfill_limit` | `1000` | Historical commits ingested by `why init` |
| `draft_enabled` | `true` | Auto-draft reasons at the prompt |
| `draft_use_cloud_llm` | `false` | Allow openai/anthropic to draft (ollama always may) |
| `embedding_provider` | `local` | Offline embeddings (only backend today) |
| `llm_provider` | `none` | `none`, `openai`, `anthropic`, `ollama` |
| `llm_model` | provider default | Model for synthesis (`claude-opus-4-8` for anthropic) |
| `top_k` | `10` | Results to retrieve |
| `confidence_threshold` | `0.3` | Below this, raw matches instead of LLM answer |

## Privacy

- **Everything stays in your infrastructure.** Reasons live in git notes in
  *your* repo and sync to *your* remote — never to a third-party service.
  No network calls beyond your own git remote unless you configure a cloud LLM.
- Secrets and key-like strings are **redacted on ingest** (reasons *and* commit
  messages), and again on import from teammates' notes.
- `.why/` (the local index) is auto-added to `.gitignore`; it can be deleted
  and rebuilt from git at any time.
- The embedding model lives in `~/.cache/why/models`, shared across repos.

## Project structure

```
src/
  cli/          # clap commands — thin, delegates to core (incl. sync, doctor)
  core/         # capture, backfill, indexing, drafts, retrieval, notes sync
  store/        # SQLite + additive migrations (rebuildable index)
  embed/        # embedding provider trait + local ONNX impl
  llm/          # LLM provider trait + OpenAI/Anthropic/Ollama
  git/          # git2 wrappers, hook install, diff analysis, blame, git notes
  config/       # configuration loading
```

## License

MIT
