# RiskMap

A fast, single-binary Rust CLI and GitHub Action that turns large pull requests into a **guided reading order**, a **change-propagation Mermaid map**, and an **explainable risk & AI-smell triage**—posted as one clean, self-updating PR comment.

- **Comprehension first**: Sort changed files by dependency flow (`Start Here` → `Core Logic` → `Ripple Effects`), not alphabetical order.
- **Zero-LLM, 100% deterministic**: Runs in ~0.4–1s locally or in CI, costs nothing, never leaves your repo, and gives auditable reasons for every point scored.
- **Single binary**: Works locally before you open a PR and in CI via a composite GitHub Action.

---

## Real Output (`honojs/hono` `HEAD~20..HEAD`)

Captured directly with `./target/release/riskmap analyze --base HEAD~20 --head HEAD --format markdown` on a shallow clone of `honojs/hono` (**32 files changed, +1,243 / -774, 0.43s CPU / 1.04s wall**):

<!-- riskmap-triage-comment -->
## RiskMap PR Triage

**0 Read Closely** · **20 Skim** · **12 Probably Safe** · **22 AI Smells Flagged**

<sub>`HEAD~20..HEAD` · 32 files changed (+1243 / -774) · 100% deterministic, zero-LLM</sub>

### Change-Propagation Map

<sub>Folded 32 changed files into 11 modules (arrows show propagation from origin → dependent).</sub>

```mermaid
flowchart LR
  n0["★ adapters/aws-lambda/src ⚠"]
  n1["★ src/helper/accepts ⚠"]
  n2["★ src/helper/handler ⚠"]
  n3["★ src/helper/proxy ⚠"]
  n4["★ src/helper/route ⚠"]
  n5["★ src/helper/ssg (2) ⚠"]
  n6["★ src/jsx (2)"]
  n7["src/jsx/dom"]
  n8["★ src/middleware/etag ⚠"]
  n9["★ src/middleware/trailing-slash ⚠"]
  n10["★ src/utils ⚠"]
  n6 --> n7
  n7 --> n6
  classDef readClosely fill:#ffe4e6,stroke:#e11d48,stroke-width:2px,color:#881337
  classDef skim fill:#fef3c7,stroke:#d97706,stroke-width:1.5px,color:#78350f
  classDef safe fill:#ecfdf5,stroke:#10b981,stroke-width:1px,color:#065f46
  classDef overflow fill:#f3f4f6,stroke:#9ca3af,stroke-dasharray:5 5,color:#4b5563
  class n0,n1,n2,n3,n4,n5,n8,n9,n10 skim
  class n6,n7 safe
```

### Guided Reading Order

#### 1. Start Here (Origins & Contracts)
- 🟡 **Skim** (`adapters/aws-lambda/src/handler.ts` · score **35** · +2 / -2) · 🤖 **AI Smell**
  - • **+15** — Moderate blast radius: imported by 7 files
  - ⚠ [AI Smell] **+20** — Disconnected from main PR dependency component (possible scope creep)
- 🟡 **Skim** (`src/helper/accepts/accepts.ts` · score **20** · +7 / -0) · 🤖 **AI Smell**
  - ⚠ [AI Smell] **+20** — Disconnected from main PR dependency component (possible scope creep)
- 🟡 **Skim** (`src/helper/handler/define-handler.ts` · score **45** · +29 / -10) · 🤖 **AI Smell**
  - • **+25** — Public API change: changed interface `DefineHandler` signature
  - ⚠ [AI Smell] **+20** — Disconnected from main PR dependency component (possible scope creep)

#### 2. Core Logic (Behavior)
- 🟡 **Skim** (`src/client/fetch-result-please.ts` · score **45** · +6 / -1) · 🤖 **AI Smell**
  - ⚠ [AI Smell] **+25** — Silent error/type bypass: added empty catch block (L34)
  - ⚠ [AI Smell] **+20** — Disconnected from main PR dependency component (possible scope creep)
- 🟡 **Skim** (`src/helper/ssg/ssg.ts` · score **20** · +27 / -5) · 🤖 **AI Smell**
  - ⚠ [AI Smell] **+20** — Disconnected from main PR dependency component (possible scope creep)

<details>
<summary>Additional Start Here & Core Logic (7 files)</summary>

- 🟡 **Skim** (`src/helper/proxy/index.ts` · score **20** · +7 / -0) · 🤖 **AI Smell**
  - ⚠ [AI Smell] **+20** — Disconnected from main PR dependency component (possible scope creep)
- 🟡 **Skim** (`src/helper/route/index.ts` · score **20** · +2 / -2) · 🤖 **AI Smell**
  - ⚠ [AI Smell] **+20** — Disconnected from main PR dependency component (possible scope creep)
- 🟡 **Skim** (`src/helper/ssg/utils.ts` · score **45** · +6 / -0) · 🤖 **AI Smell**
  - • **+25** — Public API change: added const `removeParamRegExp`
  - ⚠ [AI Smell] **+20** — Disconnected from main PR dependency component (possible scope creep)
- 🟢 **Probably Safe** (`src/jsx/utils.ts` · score **0** · +16 / -20)
- 🟡 **Skim** (`src/middleware/etag/index.ts` · score **20** · +1 / -1) · 🤖 **AI Smell**
  - ⚠ [AI Smell] **+20** — Disconnected from main PR dependency component (possible scope creep)
- 🟡 **Skim** (`src/middleware/trailing-slash/index.ts` · score **20** · +13 / -8) · 🤖 **AI Smell**
  - ⚠ [AI Smell] **+20** — Disconnected from main PR dependency component (possible scope creep)
- 🟡 **Skim** (`src/utils/stream.ts` · score **45** · +14 / -8) · 🤖 **AI Smell**
  - ⚠ [AI Smell] **+25** — Silent error/type bypass: added empty catch block (L9)
  - ⚠ [AI Smell] **+20** — Disconnected from main PR dependency component (possible scope creep)

</details>

<details>
<summary>3. Ripple Effects & Skim (9 files)</summary>

- 🟡 **Skim** (`adapters/aws-lambda/src/handler.test.ts` · score **20** · +26 / -0) · 🤖 **AI Smell**
- 🟡 **Skim** (`src/client/utils.test.ts` · score **20** · +27 / -0) · 🤖 **AI Smell**
- 🟡 **Skim** (`src/helper/accepts/accepts.test.ts` · score **20** · +25 / -0) · 🤖 **AI Smell**
- 🟡 **Skim** (`src/helper/handler/define-handler.test.ts` · score **20** · +17 / -2) · 🤖 **AI Smell**
- 🟡 **Skim** (`src/helper/proxy/index.test.ts` · score **20** · +49 / -0) · 🤖 **AI Smell**
- 🟡 **Skim** (`src/helper/ssg/ssg.test.tsx` · score **20** · +117 / -0) · 🤖 **AI Smell**
- 🟡 **Skim** (`src/middleware/etag/index.test.ts` · score **20** · +21 / -0) · 🤖 **AI Smell**
- 🟡 **Skim** (`src/middleware/trailing-slash/index.test.ts` · score **20** · +35 / -0) · 🤖 **AI Smell**
- 🟡 **Skim** (`src/utils/stream.test.ts` · score **20** · +56 / -0) · 🤖 **AI Smell**

</details>

<details>
<summary>Probably Safe (11 files)</summary>

- `src/jsx/dom/render.ts` (+2 / -2) — Moderate blast radius: imported by 9 files
- `adapters/aws-lambda/package.json` (+1 / -1) — low risk
- `adapters/bun/package.json` (+1 / -1) — low risk
- `adapters/deno/package.json` (+1 / -1) — low risk
- `package.json` (+4 / -4) — low risk
- `src/jsx/components.ts` (+1 / -1) — low risk
- `src/jsx/components.test.tsx` (+46 / -0) — low risk
- `src/jsx/dom/index.test.tsx` (+60 / -0) — low risk
- `src/jsx/streaming.test.tsx` (+23 / -0) — low risk
- `docs/MIGRATION.md` (+4 / -3) — Auto-demoted: markdown documentation (**/*.md)
- `pnpm-lock.yaml` (+597 / -702) — Auto-demoted: lockfile (**/pnpm-lock.yaml)

</details>

*(Note: `HEAD~20..HEAD` spans 20 independent commits, so RiskMap flags the disjoint modules as disconnected from the `src/jsx` component, auto-demotes `pnpm-lock.yaml` and `docs/MIGRATION.md`, catches the `DefineHandler` signature change, and spots real empty `catch` blocks on `src/utils/stream.ts:9` and `src/client/fetch-result-please.ts:34`.)*

---

## GitHub Action (5 lines)

```yaml
- uses: actions/checkout@v4
  with: { fetch-depth: 0 }
- uses: riskmap/riskmap@v0.1.0
  with:
    github-token: ${{ secrets.GITHUB_TOKEN }}
```

The composite action downloads the prebuilt release binary for Linux/macOS (`x86_64` / `aarch64`) and upserts a single PR comment marked with `<!-- riskmap-triage-comment -->` (PATCH on update, POST on first run).

---

## Local CLI Usage

```bash
# Build from source
cargo build --release

# Analyze a branch range locally
riskmap analyze main..HEAD

# Explicit refs + output format (terminal | markdown | json)
riskmap analyze --base origin/main --head HEAD --format markdown
riskmap analyze --base HEAD~1 --head HEAD --format json

# Preview a PR comment without calling GitHub
riskmap comment --repo owner/repo --pr 42 --base origin/main --head HEAD --dry-run

# Upsert the PR comment (reads GITHUB_TOKEN)
GITHUB_TOKEN=ghp_... riskmap comment --repo owner/repo --pr 42 --base origin/main --head HEAD
```

---

## Supported Languages (v0.1)

Parsed with `tree-sitter`:
- **TypeScript / TSX / JavaScript** (imports, re-exports, `require()`, exported signatures, empty `catch`, `@ts-ignore` / `@ts-expect-error` / `@ts-nocheck`)
- **Rust** (`use` trees & `mod foo;`, bare `pub` signatures, `.unwrap()`/`.expect()` outside `#[cfg(test)]`, `#[allow(...)]`, empty `Err(...) => {}`)
- **Python** (`import` / `from ... import`, public top-level `def`/`class`, `except: pass`/`...`, `# type: ignore`)
- **Go** (`import` specs, exported uppercase funcs/methods/types, empty `if err != nil {}`, `//nolint`)

Dependency manifests checked for newly added external packages: `Cargo.toml`, `package.json`, `go.mod`, `pyproject.toml`.

---

## Scoring & Signals

| Signal | Points | Notes |
| --- | :---: | --- |
| Auto-demote | `0` | Lockfiles, snapshots (`*.snap`), generated files, `*.md`, test fixtures |
| Sensitive path | `+40` | `**/auth/**`, `**/migrations/**`, `.github/workflows/**`, `**/payments/**` + `.riskmap.toml` |
| Blast radius (fan-in) | `+15` / `+30` | `5+` / `15+` incoming importers via `petgraph` |
| Public API change | `+25` | Base vs. head `tree-sitter` exported signature diff |
| Silent error / type bypass *(AI smell)* | `+25` | Empty catch/except/`if err != nil`, `.unwrap()`/`.expect()`, `@ts-ignore`, `# type: ignore`, `#[allow(...)]`, `//nolint` |
| New external dependency *(AI smell)* | `+25` | Added to `Cargo.toml`, `package.json`, `go.mod`, `pyproject.toml` |
| Scope creep *(AI smell)* | `+20` | Disconnected from main connected component of PR import graph |
| Logic buried in refactor *(AI smell)* | `+20` | Git rename (`-M`) with `< 95%` similarity |
| Deleted tests *(AI smell)* | `+20` | Net-negative test diff without matching source deletion |

Default tiers: **Read Closely** (`≥ 50`), **Skim** (`20–49`), **Probably Safe** (`< 20`).

---

## Configuration (`.riskmap.toml`)

```toml
use_default_sensitive_paths = true
sensitive_paths = ["**/crypto/**", "**/billing/**"]
ignored_paths = ["**/vendor/**"]
auto_demote_paths = ["**/*.pb.ts"]

[thresholds]
read_closely = 50
skim = 20

[graph]
fold_threshold = 12
max_nodes = 12
```

---

## Post-MVP Roadmap (v0.2+)

- Optional BYO-key LLM summary (`--summarize`) scoped strictly to `Read Closely` files
- `riskmap init` to scaffold `.riskmap.toml` and `.github/workflows/riskmap.yml`
- Additional grammars (Java, C++, Ruby) and GitHub Check Run annotations
