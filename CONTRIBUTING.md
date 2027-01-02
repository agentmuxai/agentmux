# Contributing to AgentMux

We welcome contributions to AgentMux! There are several ways to get involved:

- Report bugs or request features via [GitHub Issues](https://github.com/agentmuxai/agentmux/issues)
- Fix outstanding [issues](https://github.com/agentmuxai/agentmux/issues) in the existing code
- Improve [documentation](./docs)
- Star the repository to show your appreciation

Please be mindful and respect our [code of conduct](./CODE_OF_CONDUCT.md).

## Before You Start

We accept patches as GitHub pull requests. If you're new to GitHub PRs, see the [GitHub pull request guide](https://docs.github.com/en/pull-requests/collaborating-with-pull-requests/proposing-changes-to-your-work-with-pull-requests/about-pull-requests).

### Licensing of contributions

AgentMux is licensed under the [Apache License 2.0](./LICENSE). Unless you say otherwise, anything you submit for inclusion in the project is licensed under those same terms (Apache License 2.0, § 5). You, or your employer, keep the copyright to your contribution. There is no separate contributor agreement to sign.

### Style Guide

- The project uses American English.
- We use [Prettier](https://prettier.io) and [EditorConfig](https://editorconfig.org) for formatting — please use the recommended VS Code extensions.

#### Comments

A comment says why the code is the way it is. The code says what it does. Comments are read in full every time someone (or an agent) opens the file, so length costs. The reasoning and measurements are in [`SPEC_CODE_COMMENT_DENSITY_AND_CONDENSING_2026_09_30`](docs/specs/SPEC_CODE_COMMENT_DENSITY_AND_CONDENSING_2026_09_30.md).

1. **No review history.** Don't name a reviewer or bot, a severity tag (`P1`), a round or re-review count, or an "earlier version did X" story. That belongs in the PR thread. CI fails a PR that adds such a line (`node scripts/check-comment-hygiene.mjs`); a comment that only moves, because the same PR removes it elsewhere, doesn't count as added.
2. **Cite once.** Put the PR or issue next to the constraint it justifies, as `(#NNNN)`. Cite a spec as `SPEC_NAME.md §N`.
3. **Constraint and consequence, in about 3 lines.** State the rule and what breaks if it's violated.
4. **Say a rule once**, where it is enforced. Other sites get one line pointing there. In an area with a page in [`docs/rules/`](docs/rules), the code has the rule's number and sentence, word for word (`// TRUST-11: …`), and other sites only the number (`// See TRUST-11.`). The reason and the evidence are on the page. A rule changes on its page, in the code and in its test in one PR; `node scripts/check-rules.mjs` fails otherwise. If your PR changes the test of a rule, break the rule once, watch the test fail, and say so in the PR.
5. **No long paragraphs.** A long explanation is usually a sign the code needs work: a clearer name, a smaller function, a type that rules the case out. Try that first. Really needed? Put it in a doc under [`docs/`](docs) and leave one line here that links to it. CI fails a new comment block over 7 lines or 700 characters (14 lines or 1,400 characters at the top of a file), doc comments included; blank lines and licence lines don't count. A block your PR makes longer counts as new; one that only moves doesn't. `comment-hygiene: allow <reason>` in the block is only for text that must stand in the file, not for a long reason. **When you change a function, shorten the long comments in it in the same PR:** what isn't needed goes, a rule or a long reason moves to a doc, a short reason stays. `node scripts/check-comment-hygiene.mjs --long` lists them.
6. **Don't restate the code or the types.** `// Create the channel` and `@param node The node` add nothing.
7. **Keep paths and symbols current.** A comment that names a file or function must still resolve; update it in the PR that moves the code. CI fails a new comment naming a doc or repo path that doesn't exist, and fails any comment still naming a file your PR deletes or renames away (a bare name like `foo.rs` only warns). `node scripts/check-comment-hygiene.mjs --dead-refs` lists every dead reference in the tree.
8. **Never remove** `// SAFETY:` comments, `TODO`/`FIXME`, lint or compiler directives (`eslint-disable`, `@ts-expect-error`, `/// <reference`), or doctest fences when trimming comments.

To condense the comments of a whole file, make it a comment-only PR (don't mix it with a move or a code change) and run `node scripts/check-comment-hygiene.mjs --code-equal origin/main`. It fails on any change to `.ts`, `.tsx` or `.rs` code, and if a protected item in rule 8 goes missing. Other changed files (config, docs, scripts) are listed as a warning, not compared. It also lists every `#NNNN` or `SPEC_…` citation your edit dropped, so you can confirm each was narration or a duplicate. `node scripts/check-comment-hygiene.mjs --report` prints the repo's comment density.

## How to Contribute

- For minor changes, open a pull request directly.
- For major changes, [create an issue](https://github.com/agentmuxai/agentmux/issues/new) first to discuss the approach.
- Branch naming: `agenta/feature-name` (e.g., `agenta/fix-terminal-scroll`)
- Automated reviews read `.claude/REVIEW_CONTEXT.md` from the PR's base branch. It is reviewer-only context, not an agent startup file: update it there when a rule a reviewer should check changes.

### Development Environment

To build and run AgentMux locally, see [BUILD.md](./BUILD.md).

### Calling srv from the frontend

Every RPC stub (`RpcApi.SomeCommand(...)`) is generated, and nothing calls srv's commands any other way.

To call a new command:
1. Register its handler with `register_typed`, with request and response types that derive `ts_rs::TS`.
2. Add a line for it to `frontend/app/store/rpc-api/generated-manifest.json`.
3. Run `node scripts/gen-rpc-stubs.mjs`.

CI fails if a stub is hand-written, `RpcApi` is anything but `GeneratedApi`, or code calls `client.rpcCall("<command>", …)` directly (`gen-rpc-stubs.mjs --check`).

### Create a Pull Request

Guidelines:

- Check existing PRs and issues before starting — avoid duplicating work.
- Develop features on a branch — do not work directly on `main`.
- For anything but minor fixes, include tests and documentation updates.
- Reference the relevant issue in the PR body.

### Check before you push

Run `node scripts/preflight.mjs` from the repository root before the push. It runs every check CI runs on a PR that needs no build (the size and ratchet checks, the docs and spec checks, the changeset, and `tsc` plus the generated-types checks when the branch changes what they read) and prints one line per check, then the output of the first failure. The light checks run in parallel; `tsc` and the generated-types checks wait for the build slot once. It checks the branch as it is in your working tree against `origin/main`, so the answer is the same before and after `git commit`; `git add` a new spec or changeset so it counts (the summary names files git does not track). `--list` shows the checks, `--only <id,id>` runs some, `--all` runs `tsc` whatever changed, and `--rust` adds `cargo check --tests` on the crates CI compiles. Run the tests of the code you changed yourself (`npx vitest run <files>`, `cargo nextest run -p <crate>`): preflight does not run them.

### When code scanning flags your PR

A pull request that introduces a high or critical alert, or an error, from CodeQL cannot merge. Open the alert from the PR's checks, and fix the code it points at; most alerts go away with a small change, which belongs in the same PR. If you are sure the alert is a false positive, say why in the PR and ask a maintainer for a dismissal with that reason. Never dismiss an alert on your own PR. A path that holds only tests or developer-only tooling is left out of scanning in `.github/codeql/codeql-config.yml`; change that list only when a path truly holds nothing that ships, and say why in the PR.

Rust is the exception: its scan takes too long to hold up a pull request, so it runs on `main` after the merge, and a pull request shows no new Rust alert. While a Rust alert is open, "Analyze (rust)" stays red on `main`, and a release is refused for a Rust alert the previous release did not have until it is fixed or dismissed.

## Project Structure

AgentMux is a **four-process Rust desktop application** running a bundled Chromium (CEF) host.

```
agentmux/
├── crates/
│   ├── cef/              # CEF host app (Rust + cef-rs + bundled Chromium)
│   ├── launcher/         # Portable launcher (325 KB)
│   ├── srv/              # Rust async backend server (Tokio + Axum)
│   ├── common/           # Shared utilities across the Rust crates
│   ├── mcp/              # MCP server each agent talks to (MuxAPI)
│   └── bashwrap/         # Streaming bash wrapper for agent shell calls
├── frontend/             # SolidJS + TypeScript UI (Vite)
├── docs/                 # Architecture docs, specs, guides
├── scripts/              # Build and version management scripts
└── Taskfile.yml          # Build task definitions
```

Each crate lives in `crates/<name>/` and its package (and binary) is named `agentmux-<name>`,
so [`crates/srv/`](crates/srv) builds with `cargo build -p agentmux-srv`. A new crate follows the same rule.
Dated docs (specs, retros, reports) written before 2026-09-30 still say `agentmux-<name>/`;
read that as `crates/<name>/`.

### Frontend (`frontend/`)

Written in **SolidJS + TypeScript**, bundled by Vite. Entry point is [`frontend/app/app.tsx`](./frontend/app/app.tsx).

When running `task dev`, the frontend loads via Vite with Hot Module Reloading — most styling and component changes reload automatically. For state-level changes (reducer stack, layout), force-reload with `Ctrl+Shift+R`.

Key subdirectories:
- [`frontend/app/view/`](frontend/app/view) — pane view types (agent, terminal, webview, etc.)
- [`frontend/app/store/`](frontend/app/store) — signals + 4-layer reducer stack state management
- [`frontend/app/element/`](frontend/app/element) — reusable UI components

### CEF Host (`crates/cef/`)

The native desktop layer — handles window management, system tray, browser pane lifecycle, and IPC between the frontend and backend. Bundles its own Chromium via CEF; no system WebView is used.

Changes here require rebuilding: `task build:host` followed by restarting `task dev`.

### Rust Backend (`crates/srv/`)

The async backend server — auto-spawned by the launcher, never launched manually. Handles:

- Block/pane lifecycle and controller execution
- WebSocket server for real-time frontend communication (JSON-RPC 2.0)
- SQLite persistence (blocks, tabs, windows, metadata)
- Shell execution with real PTY via `portable-pty`
- AI provider integration (Claude API, multi-provider CLI)
- Event pub-sub system
- File operations and remote connections

Changes here require `task build:backend` followed by restarting `task dev`.

### Launcher (`crates/launcher/`)

The portable entry-point process (~325 KB). It owns process and single-instance
lifecycle so the host and backend can stay focused on the app:

- **Single-instance enforcement** keyed on `hash(data_dir + version)`
  ([`crates/launcher/src/hash.rs`](crates/launcher/src/hash.rs), invariant I1) — a second launch of the same
  instance forwards an "open new window" request to the running host instead of
  starting a duplicate.
- **Job Object (Windows)** — the launcher creates the job that owns the whole
  process tree (`KILL_ON_JOB_CLOSE`), so closing the app cleanly reaps the host
  and backend with no orphans.
- **Named-pipe / socket IPC** and the **saga coordinator** for crash-safe startup
  and shutdown.
- **Splash** while the host warms up, then **spawns the host** from `runtime/`.
- Owns the **`agentmux-srv` lifecycle** (spawns and supervises the backend).

On Windows, `task dev` exercises the launcher exactly as a packaged build does
(production-parallel layout). See the isolation invariants (I1–I7) in
[`SPEC_MULTI_INSTANCE_ISOLATION_HARDENING_2026_06_03.md`](./docs/specs/SPEC_MULTI_INSTANCE_ISOLATION_HARDENING_2026_06_03.md)
for the contract that keeps parallel instances safe.

### Communication Flow

```
Frontend (SolidJS)
    ↕  CEF IPC (window/platform commands)
agentmux-cef (CEF host)
    ↕  WebSocket / JSON-RPC 2.0
agentmux-srv (Rust backend)
```
