# why

> Your repo's memory. It builds itself from your git history, gets sharper when
> you correct it, and answers like the original author.

**`why`** is a terminal-native tool that turns a repository's history into a
searchable memory of engineering intent — what changed, when, and *why*.
It ingests the history you already have, quietly enriches it as you commit,
and answers questions with real citations. Everything stays local. Nothing
leaves your machine unless you explicitly opt into a cloud LLM.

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
| `why init` | Set up in the current repo: store, hook, **history backfill + index** |
| `why ask "question"` | Semantic search over recorded intent, with citations |
| `why here <file>` | The story of a file: changes, reasons, churn, co-changed files |
| `why blame <file>:<line>` | git blame, but returns the *intent* behind the line |
| `why log` | Recent recorded reasons |
| `why status` | Store statistics, pending index, config |
| `why config [key] [value]` | Get/set configuration |

## How it works

1. **`why init`** creates `.why/store.db` (SQLite), installs a `post-commit`
   hook, then backfills up to `backfill_limit` (default 1000) historical
   commits and embeds them locally (all-MiniLM-L6-v2 via ONNX — a one-time
   ~30MB download to `~/.cache/why/models`, shared across repos).

2. **On each commit** the hook stores commit metadata instantly — it never
   loads the embedding model, so commits stay fast. If the commit looks
   *meaningful* (big diff, new source file, dependency change, or touching a
   hotspot file), it prompts once, pre-filled with an auto-drafted reason
   built from your branch name and the shape of the change. Enter accepts,
   typing replaces, `n` skips, and it auto-skips after 30s. CI is never
   prompted.

3. **`why ask`** first indexes anything new (lazily, off the commit path),
   then embeds your question, cosine-ranks it against every stored reason and
   commit message, and prints ranked matches with hashes, dates, files, and a
   confidence score. Nothing is ever fabricated: answers are citations.

## LLM synthesis (optional)

By default answers are ranked raw matches. Configure an LLM for synthesized
prose answers — the prompt hard-forbids outside knowledge, requires commit
citations, and must reply "Not enough recorded context" rather than guess:

```bash
why config llm_provider ollama      # local — also enables smarter reason drafts
why config llm_provider anthropic   # + export ANTHROPIC_API_KEY=...
why config llm_provider openai      # + export OPENAI_API_KEY=...
```

Reason *drafting* at commit time only uses a cloud LLM if you explicitly set
`why config draft_use_cloud_llm true` — by default only local ollama drafts,
because drafting sends commit metadata on every commit.

## Configuration

| Key | Default | Description |
|-----|---------|-------------|
| `min_lines_changed` | `30` | Lines threshold to trigger the prompt |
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

- **Everything local by default.** No network calls unless you configure a cloud LLM.
- Secrets and key-like strings are **redacted on ingest** (reasons *and* commit messages).
- `.why/` is auto-added to `.gitignore`; nothing else is written inside your repo.
- The embedding model lives in `~/.cache/why/models`, shared across repos.

## Project structure

```
src/
  cli/          # clap commands — thin, delegates to core
  core/         # capture, backfill, indexing, drafts, retrieval
  store/        # SQLite + additive migrations
  embed/        # embedding provider trait + local ONNX impl
  llm/          # LLM provider trait + OpenAI/Anthropic/Ollama
  git/          # git2 wrappers, hook install, diff analysis, blame
  config/       # configuration loading
```

## License

MIT
