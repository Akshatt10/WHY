# Understanding `why`

> The complete guide to what `why` is, what it can do, and how it thinks.

---

## 1. What is `why`?

Every repository has two kinds of knowledge:

| Kind | Where it lives | Can an AI recover it? |
|------|----------------|----------------------|
| **What** the code does | The code itself | Yes — any AI assistant can read code |
| **Why** the code is like this | Nowhere. It lived in someone's head. | **No** — if it wasn't written down, it's gone |

`why` is a local-first CLI that captures the second kind: **engineering intent**.
It builds a searchable memory of your repository from the intent developers
already leak everywhere — commit messages, merge messages, branch names — and
adds a near-zero-friction way to capture the rest at the moment it exists:
commit time.

The one-line pitch:

> **Git stores your files. `why` stores your understanding.**

Everything runs on your machine. The database is a SQLite file inside your
repo (`.why/store.db`), embeddings are computed by a local ONNX model, and no
network call is ever made unless you explicitly configure a cloud LLM.

---

## 2. Where the memory comes from

`why` builds its memory from four sources, in increasing order of value:

```
┌─────────────────────────────────────────────────────────────┐
│  1. Historical commit messages        (free — backfilled)   │
│  2. Merge/PR messages, issue refs     (free — backfilled)   │
│  3. Branch names at commit time       (free — captured)     │
│  4. One-line reasons from developers  (one keystroke)       │
└─────────────────────────────────────────────────────────────┘
```

Sources 1–3 require **zero effort** — a user who never types a single reason
still gets a useful, growing memory. Source 4 is the differentiator: it's the
knowledge that exists in no file, no diff, and no other tool. `why` makes
capturing it as cheap as pressing Enter.

---

## 3. Capabilities, command by command

### 3.1 `why init` — repository understood in 60 seconds

Run once inside any git repo:

```
$ why init
⚡ Initializing why...
  ✓ Created .why
  ✓ Initialized store at .why/store.db
  ✓ Installed post-commit hook at .git/hooks/post-commit
  ✓ Added .why/ to .gitignore
  ✓ Ingested 214 commits from history
  ✓ Indexed 214 items for semantic search

Ready! Ask about your history right away, or commit and get prompted for reasons.
```

What actually happened:

1. **Store created** — a SQLite database at `.why/store.db` (auto-gitignored).
2. **Hook installed** — a `post-commit` hook that captures each new commit.
   It self-disables in CI and non-interactive shells.
3. **History backfilled** — up to `backfill_limit` (default 1000) existing
   commits ingested: message, author, date, files touched, lines changed.
   Merge commits come along for free, which means PR titles and branch names
   embedded in messages like `Merge pull request #123 from org/fix-rate-limit`
   become searchable too.
4. **Semantic index built** — every commit message is embedded with a local
   model (all-MiniLM-L6-v2). First-ever run downloads ~30MB to
   `~/.cache/why/models`, shared across all your repos. Offline afterwards.

`why init` is idempotent — re-run it any time to top up history or repair the
hook.

### 3.2 `why ask` — ask your repo a question

```
$ why ask "why did payment retries change?"

  Matches

  #1 5c92aa5 2024-06-19 (72%) ±147
    commit: switch payment retries to idempotency keys, Stripe was sending duplicate webhook events
    reason: retried webhooks were double-charging customers, idempotency keys make retries safe
    files: src/payments.rs, src/webhooks.rs

  #2 92d130f 2024-03-02 (31%) ±12
    commit: add retry backoff to payment client
    files: src/payments.rs

  ℹ confidence: medium (52%)
```

How it works:

1. Your question is embedded locally.
2. It's cosine-ranked against **every stored reason and commit message**
   (brute force — instant at normal repo scale).
3. Results are deduplicated per commit and printed with the short hash, date,
   relevance score, churn, the developer's recorded reason (highlighted), and
   the files touched.
4. A confidence footer (high / medium / low) tells you how much to trust it.

Before searching, `ask` quietly indexes anything captured since the last run
(`→ indexing 3 new items…`) — this is why commits are instant (see §5).

Flags: `-n 5` to control result count, `--raw` to skip LLM synthesis.

**With an LLM configured** (optional — see §7), `ask` synthesizes a prose
answer *from the matches only*, under hard anti-hallucination rules:

```
  Answer

  Payment retries were switched to idempotency keys in June 2024 because
  Stripe was sending duplicate webhook events that caused double-charging
  [5c92aa5]. An earlier change added retry backoff [92d130f].

  ℹ confidence: 72% · 2 sources · via anthropic
```

The synthesis prompt forbids outside knowledge, requires commit-hash
citations, and must answer *"Not enough recorded context to answer this
question confidently"* rather than guess. If retrieval confidence is below
`confidence_threshold`, the LLM is not even called — you get raw matches.
**`why` never fabricates history.**

### 3.3 `why here <file>` — the story of a file

Before opening a 1,200-line file, get its biography:

```
$ why here src/payments.rs

  src/payments.rs

  14 changes · first 2023-11-02 · last 2024-06-19 · ±812 lines total  ⚠ hotspot

  History
  2024-06-19 5c92aa5 switch payment retries to idempotency keys
            why: retried webhooks were double-charging customers
  2024-05-30 8811fe2 separate refunds into their own module
  2024-04-11 1c0d9aa remove payment cache
            why: cache returned stale amounts after currency conversion changes
  …
  … and 8 more

  Often changes with
  → src/webhooks.rs (9×)
  → src/invoice.rs (6×)
  → tests/payments_test.rs (5×)
```

What you learn in five seconds:

- **Churn** — how often and how heavily this file changes. Files past the
  hotspot threshold get a ⚠ badge: high-churn files are where bugs live and
  where intent matters most.
- **The decision history** — every change, newest first, with recorded
  reasons highlighted in green.
- **The blast radius** — files that historically change *together with* this
  one. If you're editing `payments.rs`, you probably need to look at
  `webhooks.rs` too. No one had to document that; the history proves it.

Paths can be repo-relative or relative to wherever you're standing.

### 3.4 `why blame <file>:<line>` — why does this line exist?

`git blame` tells you *who* and *when*. `why blame` tells you *why*:

```
$ why blame src/payments.rs:42

  src/payments.rs:42 ← 5c92aa5

  2024-06-19 switch payment retries to idempotency keys by Priya <priya@corp.dev>
  why: retried webhooks were double-charging customers, idempotency keys make retries safe
```

It resolves the line to its last-touching commit via git blame, then looks the
commit up in the memory — message, date, author, and any recorded reason. If
the commit predates your backfill window, it falls back to raw git and tells
you how to widen the window.

Accepted forms: `why blame src/main.rs:42` or `why blame src/main.rs 42`.

### 3.5 The commit prompt — memory capture at one keystroke

After each commit, the hook decides whether the change is worth interrupting
you for (see §4). Trivial commits are stored silently — you never see
anything. Meaningful ones get **one line, pre-answered**:

```
$ git commit -m "add refund path"

  why: commit d43d42a looks significant
  → Large change: 147 lines modified (threshold: 30)
  → Touches hotspot: src/payments.rs (23 prior changes)
  draft: "feat: partial refunds"
  [Enter] save draft · type your own · [n] skip · auto-skip 30s:
```

- **Enter** — saves the auto-drafted reason. One keystroke.
- **Type anything** — replaces the draft with your own words (the highest-value
  data in the whole system).
- **`n`** — skips.
- **Walk away** — auto-skips after `prompt_timeout_secs` (default 30s). A
  forgotten terminal can never wedge a commit.
- **CI / scripts / non-TTY** — never prompted, ever.

The draft is built from signals you already produced: your branch name
(`fix/stripe-double-charge` → *"fix: stripe double charge"*), dependency
manifest changes, and new modules. If you run [Ollama](https://ollama.com)
locally, `why` will use it to write smarter drafts from the commit context.
Cloud LLMs never see your commits unless you explicitly opt in
(`why config draft_use_cloud_llm true`).

Accepted drafts and typed reasons are labeled differently in the store
(`draft` vs `typed`), so data quality is always auditable.

### 3.6 `why log` — recent reasons

```
$ why log -n 5
```

A reverse-chronological feed of recorded reasons with their commits — the
"decision journal" view of the repo.

### 3.7 `why status` — health check

```
$ why status

  why status

  Store: /path/to/repo/.why/store.db
  📝 214 commits tracked
  💡 37 reasons recorded
  🔍 249 embeddings indexed
  ⏳ 2 items awaiting indexing (runs on next `why ask`)

  Configuration
    → min lines to prompt: 30
    → embedding provider: local
    → LLM provider: none (raw matches only)
    → hook installed: yes
```

### 3.8 `why config` — tune it

```
$ why config                          # list everything
$ why config min_lines_changed        # read one key
$ why config min_lines_changed 50     # set it
```

Full key reference in §8.

---

## 4. What counts as a "meaningful" commit?

The prompt only fires when the commit passes at least one of these checks
(deliberately dumb, deliberately tunable):

| Trigger | Default | Rationale |
|---------|---------|-----------|
| Lines changed above threshold | > 30 | Big diffs carry decisions |
| New file in a source dir (`src/`, `lib/`, `app/`, `pkg/`, `internal/`, `cmd/`) | on | New modules mean new architecture |
| Dependency manifest changed (`Cargo.toml`, `package.json`, `go.mod`, `requirements.txt`, …) | on | Dependency choices are always decisions |
| Touches a **hotspot** — a file with many prior changes | ≥ 20 prior changes | Frequently-rewritten code is where intent matters most |

Everything else is captured silently (metadata only) and never interrupts you.
The friction/value trade-off *is* the product: interrupt rarely, make
answering effortless.

---

## 5. Performance model

`why` is built around one hard rule: **never slow down a commit.**

| Path | What happens | Cost |
|------|--------------|------|
| `git commit` (hook) | Writes one SQLite row. Never loads the embedding model. | ~instant |
| `why ask` | Lazily embeds anything new, then brute-force cosine over all vectors | ms at normal scale; first run after many commits shows `indexing N new items…` |
| `why init` | Backfill + full index with progress bars | seconds to a couple of minutes, once |
| First ever run | Downloads the ~30MB embedding model to `~/.cache/why/models` | once per machine, shared across repos |

Brute-force search is intentional at this stage — at typical repo scale
(thousands of vectors) it's faster than the overhead of any vector database.
An ANN index only becomes worth it past ~50k stored vectors.

---

## 6. Data model & privacy

Everything lives in `.why/store.db` (SQLite):

| Table | Contents |
|-------|----------|
| `commits` | hash, author, timestamp, message, files touched, lines changed, branch |
| `reasons` | the recorded reason text, its commit, and its source (`typed` / `draft`) |
| `embeddings` | 384-dim vectors for every commit message and reason |
| `config` | your settings |

Privacy guarantees:

- **Local by default.** No network calls unless you configure a cloud LLM —
  and then only `why ask` synthesis uses it (drafting needs a second,
  separate opt-in).
- **Secrets are redacted on ingest** — API-key patterns, AWS keys,
  `password=…` assignments are replaced with `[REDACTED]` in both commit
  messages and reasons before storage.
- **Nothing is written inside your repo except `.why/`,** which is
  auto-gitignored. The embedding model cache lives outside the repo in
  `~/.cache/why/models`.
- **No file contents are ever stored** — only paths, stats, messages, and the
  reasons you approve.

Delete `.why/` and the memory is gone. Remove `.git/hooks/post-commit` and
capture stops. There is no daemon, no telemetry, no account.

---

## 7. Optional LLM synthesis

Without an LLM, `why ask` returns ranked raw matches — fully functional,
fully offline. With one, you get synthesized prose answers with citations:

```bash
# Local (also unlocks smarter commit-time drafts)
why config llm_provider ollama

# Cloud (opt-in, used for ask synthesis only)
why config llm_provider anthropic   # + export ANTHROPIC_API_KEY=…
why config llm_provider openai      # + export OPENAI_API_KEY=…
```

The synthesis contract, enforced by the system prompt and tested:

1. Use **only** the retrieved context — no outside knowledge.
2. **Cite commit hashes** for every claim.
3. If the context can't support an answer, say
   *"Not enough recorded context"* — never guess.
4. Low retrieval confidence skips the LLM entirely and shows raw matches.

---

## 8. Configuration reference

Set with `why config <key> <value>`. Environment variables override stored
config where noted.

| Key | Default | Meaning |
|-----|---------|---------|
| `min_lines_changed` | `30` | Diff-size trigger for the prompt |
| `hotspot_threshold` | `20` | Prior changes before a file is a hotspot |
| `prompt_timeout_secs` | `30` | Auto-skip the prompt after this many seconds (0 = wait forever) |
| `backfill_limit` | `1000` | Historical commits ingested by `why init` (0 = skip) |
| `draft_enabled` | `true` | Auto-draft reasons at the prompt |
| `draft_use_cloud_llm` | `false` | Allow openai/anthropic to write drafts (ollama always may) |
| `embedding_provider` | `local` | Only backend today; trait-abstracted for future ones |
| `llm_provider` | `none` | `none`, `openai`, `anthropic`, `ollama` |
| `llm_model` | provider default | e.g. `claude-opus-4-8`, `gpt-4o-mini`, `llama3.1` |
| `top_k` | `10` | Matches retrieved per question |
| `confidence_threshold` | `0.3` | Below this, raw matches instead of LLM synthesis |
| env `WHY_LLM_PROVIDER`, `WHY_LLM_MODEL` | — | Override stored config |
| env `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `OLLAMA_URL` | — | Provider credentials/endpoints |

---

## 9. How `why` differs from…

**…`git log --grep`?** Grep needs the right keywords. `why ask` is semantic —
*"why did we stop double-charging people"* finds the idempotency-key commit
even though no word overlaps. And reasons captured at commit time contain
knowledge that isn't in any message.

**…AI IDE assistants (Cursor, Copilot, Claude Code)?** They're excellent at
explaining *what code does* — and they're stateless: every answer is
re-derived from what's physically in the repo, every time. `why` is the
opposite: it **persists** intent the moment it exists, with provenance (real
hashes, real authors, real dates). The two compose: an AI assistant reading
`.why/store.db` answers "why" questions it could otherwise only guess at.

**…documentation?** Docs are written after the fact, by someone who has to
remember, in a file nobody updates. `why`'s memory is written *at the moment
of the decision*, by the person making it, in one line, and it can never
drift out of date because it's anchored to immutable commits.

---

## 10. Current limitations

Honest edges of today's build:

- **PR descriptions** are only captured insofar as they appear in merge
  commit messages. Direct GitHub/GitLab PR-body ingestion (via `gh`) is a
  planned ingester.
- **Single-repo memory.** No cross-repo or team-shared store yet — the
  `.why/` store is per-clone. (Committing `.why/` to share it works, but
  isn't the designed path.)
- **English-tuned embeddings.** The default model is strongest on English
  text.
- **Brute-force search** is by design at this scale; very large monorepos
  (>50k indexed items) will eventually want the planned ANN index.
- The store only knows history within `backfill_limit`; raise it and re-run
  `why init` for deeper memory.

---

## 11. The 10-second mental model

```
                    free, automatic                    one keystroke
   git history ──────────────────────┐    ┌─────────────────────── you
   (messages, merges, branches)      │    │  (Enter on a draft,
                                     ▼    ▼   or one typed line)
                              ┌──────────────┐
                              │  .why/store  │   local SQLite + vectors
                              └──────┬───────┘
                                     │ semantic search + citations
                     ┌───────────────┼──────────────────┐
                     ▼               ▼                  ▼
                 why ask         why here           why blame
              "why did we…"   story of a file    intent behind a line
```

Git stores files. **`why` stores understanding.**
