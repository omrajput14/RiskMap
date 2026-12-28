# RiskMap

RiskMap is a single-binary Rust CLI and GitHub Action for reviewing large pull requests. It sorts changed files into a reading order from the import graph instead of alphabetical order, renders a Mermaid map of how changes propagate between modules, scores each file with explainable risk and AI-smell signals, estimates review time, and maps high-risk files to `CODEOWNERS`.

In default mode it makes zero LLM calls, sends no code off the machine, and extracts imports across the repository in parallel with `rayon`. In CI it upserts one PR comment in place and can also publish a GitHub Check Run with inline annotations and policy gates.

![RiskMap CLI demo](assets/demo.gif)

## Real output (`honojs/hono` `HEAD~20..HEAD`)

Output captured from `./target/release/riskmap analyze --base HEAD~20 --head HEAD --format markdown` on a shallow clone of `honojs/hono` (32 files changed, +1,243 / -774, 0.43s CPU / 1.04s wall):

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

That sample was recorded on an earlier build where test files were included in scope-creep checks; current builds exclude test files from connected-component drift. Because `HEAD~20..HEAD` spans 20 separate commits, RiskMap flags the unrelated source modules as disconnected from the `src/jsx` component, auto-demotes `pnpm-lock.yaml` and `docs/MIGRATION.md`, catches the `DefineHandler` signature change, and finds empty `catch` blocks at `src/utils/stream.ts:9` and `src/client/fetch-result-please.ts:34`.

## GitHub Action

```yaml
- uses: actions/checkout@v4
  with: { fetch-depth: 0 }
- uses: omrajput14/readfirst@v1.0.1
  with:
    github-token: ${{ secrets.GITHUB_TOKEN }}
    check-run: "true"
    fail-on-secrets: "true"
```

The composite action downloads the prebuilt binary for Linux or macOS (`x86_64` / `aarch64`), upserts one PR comment marked with `<!-- riskmap-triage-comment -->` (POST on the first run, PATCH on updates), and optionally creates a GitHub Check Run with up to 50 inline line annotations.

Optional action inputs: `version`, `base`, `head`, `config`, `check-run`, `summarize`, `llm-provider`, `llm-model`, `fail-on-secrets`, `fail-on-smells`, and `max-risk`.

## CLI usage

```bash
# Build from source
cargo build --release

# Scaffold .riskmap.toml and .github/workflows/riskmap.yml
riskmap init

# Analyze a branch range locally (terminal | markdown | json | html | sarif)
riskmap analyze main..HEAD
riskmap analyze --base origin/main --head HEAD --format html > report.html
riskmap analyze --base origin/main --head HEAD --format sarif > riskmap.sarif
riskmap analyze main..HEAD --color always --fail-on-secrets

# Opt-in LLM summary scoped strictly to Read Closely files
OPENAI_API_KEY=sk-... riskmap analyze main..HEAD --summarize
ANTHROPIC_API_KEY=sk-ant-... riskmap analyze main..HEAD --summarize --llm-provider anthropic
GEMINI_API_KEY=... riskmap analyze main..HEAD --summarize --llm-provider gemini

# Preview a PR comment without calling GitHub
riskmap comment --repo owner/repo --pr 42 --base origin/main --head HEAD --dry-run

# Upsert comment + post Check Run annotations
GITHUB_TOKEN=ghp_... riskmap comment --repo owner/repo --pr 42 --base origin/main --head HEAD --check-run
```

## Supported languages and manifests

RiskMap parses these languages with `tree-sitter`:

- TypeScript, TSX, and JavaScript: imports, re-exports, `require()`, exported signatures, empty `catch` blocks, and `@ts-ignore` / `@ts-expect-error` / `@ts-nocheck`.
- Rust: `use` trees and `mod foo;` declarations, bare `pub` signatures, `.unwrap()` and `.expect()` outside `#[cfg(test)]`, `#[allow(...)]`, and empty `Err(...) => {}` arms.
- Python: `import` and `from ... import`, public top-level `def` and `class`, `except: pass` / `...`, and `# type: ignore`.
- Go: `import` specs, exported uppercase funcs, methods, and types, empty `if err != nil {}` blocks, and `//nolint`.
- Java: `import` declarations, `public` classes, interfaces, enums, records, and methods, empty `catch` blocks, and `@SuppressWarnings`.
- C and C++: local `#include "..."` directives, top-level classes, structs, enums, functions, and prototypes, empty `catch` blocks, `// NOLINT`, and warning-suppression pragmas.
- Ruby: `require` and `require_relative`, modules, classes, and public methods, empty `rescue` blocks, and `# rubocop:disable`.

It checks these manifests for newly added external dependencies: `Cargo.toml`, `package.json`, `go.mod`, `pyproject.toml`, `Gemfile`, `pom.xml`, `build.gradle` / `build.gradle.kts`, and `requirements.txt`.

## Scoring and signals

| Signal | Points | Notes |
| --- | :---: | --- |
| Auto-demote | `0` | Lockfiles (including `Gemfile.lock`), snapshots (`*.snap`), generated files, `*.md`, test fixtures |
| Hardcoded secret (AI smell) | `+45` | AWS keys, GitHub tokens, PEM headers, Stripe live keys, OpenAI/Anthropic keys, Slack tokens; matched values are never printed or stored |
| Sensitive path | `+40` | `**/auth/**`, `**/migrations/**`, `.github/workflows/**`, `**/payments/**` plus `.riskmap.toml` rules |
| Blast radius (fan-in) | `+15` / `+30` | `5+` / `15+` incoming importers via `petgraph` |
| Public API change | `+25` | Base vs. head `tree-sitter` exported signature diff |
| Silent error / type bypass (AI smell) | `+25` | Empty catch/except/rescue/`if err != nil`, `.unwrap()`/`.expect()`, `@ts-ignore`, `# type: ignore`, `#[allow(...)]`, `//nolint`, `@SuppressWarnings`, `NOLINT`, `# rubocop:disable` |
| New external dependency (AI smell) | `+25` | Added to any supported manifest |
| Scope creep (AI smell) | `+20` | Non-test source file disconnected from the PR's main dependency component |
| Logic buried in refactor (AI smell) | `+20` | Git rename (`-M`) with `< 95%` similarity |
| Deleted tests (AI smell) | `+20` | Net-negative test diff without matching source deletion |
| Control-flow spike | `+15` | `15+` branching AST nodes added in a non-test file |

Default tiers are Read Closely (`≥ 50`), Skim (`20–49`), and Probably Safe (`< 20`). Policy flags (`--fail-on-secrets`, `--fail-on-smells`, `--max-risk <N>`) exit with code `2` after still printing or posting the report.

## Output formats

- `terminal`: ANSI-colored reading order (`--color auto|always|never`), review time estimate, and `CODEOWNERS` reviewers.
- `markdown`: PR comment with invisible upsert marker, Mermaid change-propagation map, spotlight files, and collapsed `<details>` sections.
- `json`: full structured `AnalysisReport`.
- `html`: single-file interactive report with tier/AI-smell filters and embedded Mermaid rendering.
- `sarif`: SARIF 2.1.0 for GitHub Code Scanning and compatible tools.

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

[policy]
fail_on_secrets = true
fail_on_smells = false
# max_risk_score = 120

[llm]
# Opt-in only via --summarize
# provider = "openai"
# model = "gpt-4o-mini"
max_diff_bytes = 16384
```
