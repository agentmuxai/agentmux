# Dependency upgrades before beta: CEF, security libraries, toolchains, agent CLIs, and the majors

**Date:** 2026-12-07
**Status:** active — approved; the waves of section 5 are being built as separate PRs. Shipped: rustls 0.23.48 (PR #9400). In review: rusqlite 0.43 (this PR's change), the Rust 1.100.1 pin (PR #9438, waiting for the toolchain action to publish a 1.100.1 release: it publishes by tag and the tag does not exist yet). Remaining: the other PRs of waves 0 to 3, the Solid 2 spike, and after beta the Solid 2 migration, aws-lc-rs and the TypeScript alias removal.
**Written against:** `origin/main` 860071718 (v0.60.62).
**Source:** the 2026-12-07 version drift report, read by the platform lead. Its list is the list below, item for item.
**Builds on:** `SPEC_DEPENDENCY_UPGRADE_PROCESS_2026_08_27.md` (the general process), `SPEC_VERSION_DRIFT_UPGRADES_AND_PROVIDER_HARNESS_TESTS_2026_10_01.md` (the last round, whose pin-location tables this spec reuses), `SPEC_CEF_156_UPGRADE_2026_11_10.md`, `docs/cef-build/CEF_FORK_MAINTENANCE.md`.

## 1. Requirement and answer

Review every item in today's drift report and decide, with a bias to doing it before the beta. For each item: what changes upstream, what it touches in our code (counts), the risk, the effort, the tests and the rollback. Then a plan with an order and owners.

**The answer in one table.** "Before beta" is yes for everything except two items, and for those two the reason is concrete (section 4).

| # | Item | Ours, upstream | Before beta | Risk | Effort (agent-days, hands-on) | Owner (proposed) |
|---|---|---|---|---|---|---|
| 1 | CEF runtime patch, all three platforms | 156.0.8078.88 to 156.0.8078.129 | yes, first | low-medium | 1.5, plus 3 to 4 days elapsed of builds | CEF runtime owner (Korp) |
| 2 | CEF milestone 158 and the binding | 156 to 158.0.8127.108; `cef-dll-sys` 156.4.0 to 158.1.0 | yes, on a gate (4.2) | medium-high | 6 to 8, plus about 2 weeks elapsed | CEF runtime owner (Korp) |
| 3 | rustls | 0.23.46 to 0.23.48 | merged (PR 9400); the ring deprecation remains | low | 0.25 + 0.5 | Tansy / srv owners |
| 4 | dompurify | 3.5.0 to 3.5.1 | yes | very low | 0.1 | Tansy |
| 5 | Rust toolchain | 1.99.1 to 1.100.1 | yes | low-medium | 0.5 | srv owners |
| 6 | Node | 24.22.3 to 24.23.0 | yes | very low | 0.1 | Camper |
| 7 | ripgrep (bundled) | 15.2.0 to 16.0.0 | yes | very low | 0.15 | Camper |
| 8 | rusqlite | 0.41.1 to 0.43.0 | yes | low-medium | 0.5 | srv owners |
| 9 | katex | 0.18.10 to 0.19.1 | no value; leave (3.8) | low-medium | 0.5 if forced | none |
| 10 | marked | 16.4.2 to 18.4.0 | no value; leave (3.8) | medium | 0.5 to 1 if forced | none |
| 11 | Agent CLI pins | claude, codex, gemini, copilot behind (3.9) | yes, one PR each | low; codex medium | 1.5 | Camper |
| 12 | TypeScript | 6.0.2 to 7.0.2 | already done as the compiler; alias stays (3.10) | low | 0 now; 3 to 5 later | frontend owners |
| 13 | Solid | 1.9.18 to 2.0.5 | **no** (4.1) | high | 25 to 40 | frontend owners |

Also in scope as one-line riders: solid-js 1.9.18 to 1.9.20 (the 1.x line's latest patch; item 13), mermaid 12.3.0 to 12.4.1 (in range; item 4).

## 2. How this was checked, and what was not

Read from the repository at the commit above. Upstream changelogs and release notes read from their own pages. Where a page could not be read in full, or a fact rests on one source, the item says so. Three checks were built, not guessed:

- **CEF patch carry.** A local clone of upstream CEF, and our 21 non-merge fork commits cherry-picked in a scratch worktree onto the upstream 8078 tip and onto the 8127 tip. Our three Chromium patches were also applied with `git apply --check` to the three Chromium files at each tag.
- **npm versions.** `npm view` for every package named here, on 2026-12-07.
- **ripgrep 16 checksum.** The Linux archive was downloaded and its sha256 matched the published one. The Windows hash came from the release's text file and is re-verified when the archive is fetched.

Not done: nothing was compiled (this clone has no Rust toolchain and no CEF build tree), so every "compiles" statement below is a prediction until its PR's CI runs. No lab was run.

## 3. Per item

### 3.1 CEF 156.0.8078.88 to 156.0.8078.129 (the runtime patch)

**What changes upstream.** Upstream CEF's 8078 branch moved from our base to its tip with 7 commits: 14 files, +114/-41, and **no change under `include/`**, so no API or binding change. The Chromium checkout moves to the 156.0.8078.129 tag. Source changes: the Windows helper-process clock fix in `libcef/browser/main_runner.cc`, a new Linux OSR patch (`viz_capture_native_handle_4313`, in Chromium upstream from 158), and context-line refreshes in ten existing patches. The Chrome Releases feed announces 156.0.8078.129 for the Extended Stable channel (Windows and Mac) on 2026-12-01 with 151 security fixes, 15 Critical among the CVE ids visible in the truncated feed text. A Linux build and a regular Stable post for .129 could not be confirmed. Chrome 158 is the current stable line; 156 is on extended stable only, so this is the last stop on 156 that is likely to carry security fixes for long.

**What it touches in our code.** The pin lines in `scripts/cef-build/cef-runtime-pins.sh` (Windows tag, Linux tag and sha256, macOS tag) and `scripts/cef-build/windows-runtime-pin.sh` (tag, asset, `libcef.dll` hash; the release fails if the two Windows pins disagree). In the fork (agentmuxai/cef, branch 8078): replay of our 24 commits (3 Chromium patches, 28 Layer B files). The scratch cherry-pick: **16 of 21 apply clean; 5 conflict, all in `patch/patch.cfg`** (we and upstream both append entries at the same tail). Resolution: keep both. None of upstream's patch edits touch our three Chromium target files; our three patches apply with identical offsets to .88 and .129. In this repo: nothing in `crates/cef` (no header changed).

**Risk.** Low-medium. Small diff, no API change, mechanical conflicts. The risk is the builds, not the code: a 3-platform rebuild from one fork commit, with the codecs arguments the Linux and macOS runtimes carry.

**Effort.** 1.5 agent-days hands-on (rebase, conflict resolution, run `scripts/cef-verify.sh`, pins PR). Machine time, from the recorded 154 to .98 move (the only recorded timings; none exist for the 156 builds): Windows about 6 h at `-j8`, Linux about 11 h, macOS about 13 h (estimate, on a shared Mac). The three run in parallel on three hosts, so 3 to 4 days elapsed with one failed-and-rerun build allowed for. Build hosts: the Windows build on a Windows testbed host, Linux on the Linux testbed host, macOS on the Mac; none on the operator's machine. Each host's custodian is told before the build starts.

**Tests.** Fork: the 33 probes in `scripts/cef-verify.sh`. This repo: the pins PR runs the platform builds in CI (CI downloads the published runtime; it does not build CEF), `libcef.dll` hash and major-version gate (Windows), sha256 and glibc-floor check (Linux). A smoke on each platform from the pinned runtime (open, a browser pane, a video pane for codecs, drag a window, the clip overlay). The visible surface is CEF's, so a look check on macOS and Linux (the testers) before merge.

**Rollback.** Revert the pin lines. A published runtime changes nothing until a PR moves the pins.

### 3.2 CEF milestone 158 and the binding

**What changes upstream.** CEF 8078 to 8127: 104 commits, 343 files, +28325/-4372; Chromium 158.0.8127.108; the API version is tagged 15800. The change that matters to an embedder is the **unified input API** (#4306): `CefKeyboardInputEvent`, mouse, gesture and wheel events, `CefInputHandler` with `CefClient::GetInputHandler`, `CefBrowserHost::SendKeyboardEvent/SendMouseEvent/SendGestureEvent/SendWheelEvent` (appended at the end of `CefBrowserHost`), `CefWindowDelegate::OnKeyboardEvent`, and touch events for windowed browsers. The old key-event types and callbacks are **deprecated, not removed**. The input enums move into a new `cef_types_input.h` (the name check is still to do). Smaller: the external message pump must call `CefDoMessageLoopWork` at about 33 ms whatever callbacks say (only if we use the external pump), renderer termination for memory eviction is reported, early shutdown before the UI thread exists is handled, and a Mac fix for enrolment. Headers our fork carries and upstream did not touch between 8078 and 8127: `cef_window.h`, `cef_request_context.h`, `cef_overlay_controller.h`. The two that need a real merge: `cef_browser.h` (our `Discard`, `IsDiscarded`, `LoadIfNecessary` sit where upstream appended its four `Send*` methods, so the slot order has to be decided) and `cef_types.h`.

**The binding.** The Rust binding (`cef-dll-sys` 158.1.0+158.0.7, released 2026-12-06; no 157 release exists) regenerates each platform's bindings file by about 35,000 lines. Our patch to the binding (agentmuxai/cef-rs, branch `agentmux/156`: 8 commits over the 156.4.0 tag, 4 files, +224/-14) is hand-edits to three of the generated bindings (`begin_window_drag` with an offset pin, `get_autocomplete_suggestions`, `discard`/`is_discarded`/`load_if_necessary`, `set_clip_rects`) plus the `links` rename in the sys `Cargo.toml`. The generated file is reordered, so these are **redone by hand on three regenerated files** (offsets and slot positions move with the four new host methods, the new `get_input_handler` in the client struct and `on_keyboard_event` in the window delegate). The scratch cherry-pick onto 8127: the same five `patch.cfg` conflicts, plus the `Discard` commit conflicting in `include/cef_browser.h` as predicted.

**What it touches in our code.** `crates/cef`: 306 Rust files, about 115,000 lines; 113 files use the `cef` API (395 `cef::` occurrences), 10 touch raw `cef_dll_sys` structs (`ui_tasks/drag.rs`, `app/window_settings.rs`, `browser_panes/{views_clip,discard,autocomplete}.rs`, `client/{navigation,handlers,error_catalog,downloads,display}.rs`). Those 10 are the ones where struct layout and slot order matter. Because the old input API is deprecated, not removed, nothing has to change in how the app sends keys and mouse events for the build to compile; moving to the new API is a follow-up, not part of this item. Compile errors in `crates/cef` are unknown until it is built: that is the main uncertainty.

**Risk.** Medium-high. Largest diff in this spec, three platform builds, a hand-port on generated files, and the Chromium upgrade itself (new rendering, media and sandbox behaviour) that no unit test sees. The mitigation is that the patches carry cleanly at file level and the old API stays.

**Effort.** 6 to 8 agent-days hands-on (fork port 2, binding port 2, `crates/cef` fixes and the 33 probes 2, Linux and macOS codec-build fixes 1 to 2), and about 2 weeks elapsed: two full build rounds on three platforms are likely (the first usually finds the build-flag or fontconfig-lint problem; the Linux build already needs `treat_warnings_as_errors=false`, to be revisited). Machine time per build as in 3.1; the Linux codecs build is the long pole (about 11 h) and the macOS one the scarcest (a shared Mac). Basis: the recorded 154 to 156 spec (12 commits, 33 files, about 1.5 days hands-on, 3 to 4 days elapsed) scaled for three times the upstream churn and the regenerated binding. Low confidence.

**Tests.** The 33 probes; crates/cef unit tests (nextest, on a testbed host); the platform builds; smoke on each platform; the existing look-check set for CEF changes (window drag, transparency, right-click, browser panes, video); a soak of one day on a task dev build on each platform before it ships (renderer crashes and memory, since the Chromium engine moved two milestones).

**Rollback.** The pin lines (back to the 156 runtime), and `Cargo.toml`'s binding revision (back to the `agentmux/156` branch). Both are in the pins PR, so one revert. The fork branch for 156 is kept.

### 3.3 rustls 0.23.46 to 0.23.48 and the ring default provider

**Upstream.** 0.23.47 (2 Dec): a TLS 1.3 server accepting early data did not check the client's `EndOfEarlyData` ended its record; a QUIC client accepted a zero-size early-data ticket. 0.23.48 (3 Dec): no security fix; **the default key-exchange order now prefers P-384 over X25519/P-256** for the ring and aws-lc-rs providers; **`rustls::crypto::ring::default_provider()` is deprecated** (`since = "0.23.48"`, note "no support for post-quantum algorithms").

**Ours.** One lock entry; direct uses in `crates/common` (optional `tls-provider` feature) and `crates/srv-core`; indirect through `tokio-rustls`, `hyper-rustls`, `reqwest` 0.13, `tokio-tungstenite`, `ureq`, `bollard`. We use no early data and no QUIC, so the 0.23.47 fixes have low practical value for us; the bump is hygiene and it is merged (PR 9400). **What remains:** 7 call sites use the deprecated function (`crates/common/src/tls_provider.rs:18`, `crates/srv-core/src/backend/viewer/{cert.rs:31, client.rs:47,57,62,79, pairing.rs:37}`). It is a warning only (no `-D warnings`, no deny lints in the repo).

**Plan.** Not urgent. The deprecation note names no replacement function; the real alternative is the aws-lc-rs provider, which adds post-quantum key exchange and a C build dependency (a C compiler and, on Windows, extra build tools) on every platform. Decision 4 in section 5: for beta, silence it explicitly with `#[allow(deprecated)]` and a comment at the one site that installs the provider (`tls_provider.rs`) and route the six viewer sites through it, so a later move is one place; take aws-lc-rs after beta as its own reviewed PR with a three-platform build check. **Effort:** 0.5 for the single-place change and its test, 2 to 3 for aws-lc-rs. **Tests:** `cargo check --tests` for the three crates, viewer pairing tests, one HTTPS call, `cargo deny`. **Rollback:** revert the PR; no data impact. The P-384 preference only changes which group both ends of our own pinned viewer link pick, and which group a server picks for reqwest; every mainstream server supports P-384.

### 3.4 dompurify 3.5.0 to 3.5.1 (and mermaid 12.4.1)

Not a direct dependency: only `mermaid` 12.3.0 requires it (`^3.4.17`), and we have no call to it. `npm update dompurify` moves the lock to 3.5.1 with no `package.json` change. 3.5.1 (2 Dec) fixes whole-document sanitising edge cases and adds `<selectedcontent>` hardening; no advisory is listed for it (3.5.0 was the security release). Mermaid 12.4.1 is the newest in range and also takes the latest 3.5.x. **Risk** very low; **effort** 0.1; **tests** the mermaid render test, one diagram in a markdown pane (look check on macOS and Linux for the mermaid rider only); **rollback** revert the lock.

### 3.5 Rust toolchain 1.99.1 to 1.100.1 and Node 24.22.3 to 24.23.0

**Rust.** 1.100.1 (27 Nov) fixes one regression in 1.100.0 (some types not inferred as `Iterator`), so the target is 1.100.1. 1.100.0 stabilises the never type and changes its fallback in all editions, removes `box` patterns, makes closure captures in `if let` more precise (may give new errors), checks dyn-compatibility in more places, widens `Box` allocator impls (may give new inference errors), adds the deny-by-default lint `aligned_fields_in_packed`, and changes Cargo's intermediate build-directory layout (any tool that reads `target/debug/deps` by path must move to JSON messages; a grep of our scripts for hard-coded paths is part of the PR). The pin is in `rust-toolchain.toml`, `docker/Dockerfile.agent-developer` and 24 `dtolnay/rust-toolchain@` lines in 23 workflow files; `node scripts/check-rust-pin.mjs` (run in CI) lists what is left. Mechanical. We have no `-D warnings` and no clippy step, so new warnings do not fail CI; only the compile-time errors above can. **Risk** low-medium, unknown until CI compiles it; **effort** 0.5; **tests** the PR's own CI on three platforms; **rollback** revert the pin PR.

**Node.** The exact pin is one line (`.nvmrc`); workflows use floating `24`. 24.23.0 (30 Nov, LTS): semver-minor additions, npm 11.21.3, Web Crypto and stream fixes, stricter TLS hostname checks; no breaking change listed. Whether it carries security fixes was not confirmed. **Risk** very low; **effort** 0.1 (plus refreshing a stale `24.21.0` hint in `scripts/check-toolchain.sh`); **tests** `npm ci`, typecheck and vitest in CI; **rollback** revert `.nvmrc`.

### 3.6 ripgrep 15.2.0 to 16.0.0 (bundled)

16.0.0 (22 Nov): no breaking changes labelled; ignore and glob fixes, new `--in`, `-G`, `--max-bytes`, `RIPGREP_THREADS`; the JSON output changes only for multiline matches. **We neither run nor parse ripgrep ourselves**; it is bundled so agents' shells find it on the PATH, and named in display classifiers. The pin lives in four places that must agree: `scripts/package-portable.sh` (Windows archive and sha256), `crates/srv-core/src/config/tool-catalog.json` (four platforms: url, sha256, `bin_in_archive`), `licenses/bundled/windows-ripgrep.txt`, plus the spec table in the older drift spec (history, not edited). The container image installs the distribution's ripgrep (unpinned) and is unaffected. The 16.0.0 checksums were collected from the release's assets (the Linux archive downloaded and matched); the tool store verifies them at install. **Risk** very low; **effort** 0.15; **tests** tool-store unit tests, a task dev install and `rg --version`, the portable build's hash check; **rollback** revert (old release assets stay on GitHub).

### 3.7 rusqlite 0.41.1 to 0.43.0

**Upstream.** 0.42.0: bundled SQLite 3.54.1 (0.41 had 3.54.0), SQLCipher 4.20.0, new key bindings, fixes. 0.43.0: **"reject empty or comment-only SQL"**: `prepare`, `prepare_cached`, `execute`, `query_row` and `query_one` now return the new `Error::Empty` for SQL that is empty, whitespace, semicolons or comments only (previously a statement that failed at step time); use-after-free fixes; MSRV 1.89 (we are on 1.99). SQLite 3.54.1 fixes a heap overflow on 32-bit builds only; **no file-format, WAL or pragma change**, so existing user databases are unaffected, and a downgrade can still open them. (SQLite 3.55.0 came out today; rusqlite does not bundle it; not chased.)

**Ours.** `version = "0.41"` in `crates/srv/Cargo.toml` and `crates/srv-core/Cargo.toml` (features `bundled`, `backup`, `blob`): both lines change, then the lock. 215 Rust files mention rusqlite (663 lines): 228 `Connection::open`, 322 `execute_batch`, 13 `prepare_cached`, 91 `user_version` (migrations). No custom SQL functions, collations, hooks, virtual tables, serialize or session API. The `backup` and `blob` features are enabled but no use of the Rust `backup` or `blob` modules was found (backups are `VACUUM INTO`); they may be droppable, not verified by a build.

**The one trap** is `Error::Empty`: any call that can end up with an empty or comment-only string (a migration step file that is all comments, an optional clause) newly errors at run time. The 322 `execute_batch` sites were not audited. **Plan:** review the migration runners (`migrations/runner.rs`, `registry/migrate.rs`) and every `execute`/`prepare` fed from a variable; add a test that every embedded migration step is non-empty SQL. **Risk** low-medium; **effort** 0.5; **tests** full `agentmux-srv-core` nextest, plus an upgrade-in-place test: open a database made by the current release, run migrations, `PRAGMA integrity_check`. **Rollback** revert the three-file PR.

### 3.8 katex 0.18.10 to 0.19.1 and marked 16.4.2 to 18.4.0

Neither is ours. `package.json` has neither; both are transitive, through `mermaid` 12.3.0 (katex `^0.18.0`, marked `^16.3.0`), and the newest mermaid in range (12.4.1) still asks for the same ranges, so neither can be reached by upgrading mermaid. Our markdown renderer is unified/remark/rehype, not marked or KaTeX. Mermaid calls `marked.lexer` only, for markdown labels in diagrams, and `katex.renderToString(..., output: "mathml")` for `$$` labels, so no KaTeX CSS or fonts are involved. katex 0.19 changes how missing glyph metrics are reported (`strict` code `symbolNotInFont`); marked 17 and 18 change list-token and trailing-blank-line handling and link parsing (the full 17.x to 18.0.x breaking list was not read; unconfirmed). Forcing either needs an `overrides` entry that runs mermaid outside its tested range for **no user-visible benefit**. **Recommendation:** leave both; tell the drift reporter that these two rows are transitive and not ours (so they stop showing as behind), and revisit when a mermaid release raises its ranges. If the operator wants them anyway: `overrides` for both, **0.5 to 1 agent-day**, mermaid test, macOS and Linux look checks of flowchart labels with bold, italic and a list, a `$$` label, a link with parentheses, light and dark, and a broken diagram. **Rollback:** remove the override and the lock change.

### 3.9 Agent CLI pins

Pinned in two places that a test keeps equal (`pinnedVersion` in `frontend/app/view/agent/providers/catalog.ts`, `pinned_version` in `crates/srv-core/src/backend/providers/<id>.rs`; `pin-consistency.test.ts` and `catalog-parity.test.ts` check them), plus a flag-compatibility check against `argv.rs` for each bump (the procedure of the 2026-10-01 spec, section 4.1: install old and new side by side and diff `--help` for every flag and subcommand we pass). Versus npm today:

| Provider | Package | Pinned | npm latest | Note |
|---|---|---|---|---|
| claude | `@anthropic-ai/claude-code` | 2.1.321 | 2.1.337 | 16 patch versions; flag check |
| codex | `@openai/codex` | 0.154.0 | 0.174.0 | 20 minors: needs the app-server schema regeneration, replay fixtures and the schema gate (`schema/providers/codex/app-server/README.md`); medium risk, its own PR |
| gemini | `@google/gemini-cli` | 0.71.1 | 0.72.1 | flag check; the deny-all policy note in `argv.rs` needs a live request capture, not only a help check |
| copilot | `@github/copilot` | 1.0.115 | 1.0.122 | flag check |
| opencode, pi, dsh | | at latest | | none |
| grok, muse | no npm package | | | not monitored by npm; the report's lookup rows decide |

That is four behind of the "six" the report names; the report's own rows, which could not be read for this spec, name the other two (candidates: packages the catalog no longer carries). **Plan:** one PR for claude, gemini and copilot (the flag check for each, recorded), one for codex. **Effort** 1.5 (0.2 per simple bump, 1 for codex). **Tests** the pin tests, the flag diff, the provider harness smoke from the 2026-10-01 spec (section 6) for each bumped provider on one platform. **Rollback** revert the pin PR (users on the old pin keep working: a pin is what a first install fetches). Overlap: `SPEC_COMPATIBILITY_GATE_IN_CI_2026_12_03.md` would turn this per-bump check into a CI gate; it does not block this work.

### 3.10 TypeScript 6.0.2 to 7.0.2

**What is true today.** TypeScript 7 is **already** our compiler. `package.json` carries `@typescript/native` (`npm:typescript@^7.0.2`, installed 7.0.2) for the `tsc` binary, and keeps `typescript` as an alias for `@typescript/typescript6` (6.0.2), introduced on purpose (PR 7833, locked by `scripts/typescript-toolchain.test.mjs`), because TypeScript 7.0 exports **no compiler API** and our tools read it: typescript-eslint (peer `typescript >=4.8.4 <6.1.0`, latest 8.75.0), knip, prettier-plugin-organize-imports, `tsconfck`, and five of our own files (`scripts/gen-mux-events.mjs`, `scripts/typescript-toolchain.test.mjs`, `frontend/app/i18n/literal-ratchet.test.ts`, `frontend/app/element/ui/{text-drag,pane-select}.layout.test.ts`). The CI typecheck (`npx tsc --noEmit -p tsconfig.citypecheck.json`) already runs TypeScript 7. This is exactly the setup Microsoft's 7.0 post recommends for tools that import `typescript`. The drift report reads the `typescript` alias, which is why it says 6.0.2.

**What remains** is dropping the alias, which needs a stable TypeScript 7 compiler API and tools that use it. 7.1 (beta 2026-10-20, rc `7.1.1-rc`, not yet `latest`) introduces the new API (`typescript/sync`, `typescript/async`, `typescript/ast`) and says nothing about typescript-eslint or knip; no typescript-eslint release supports it as of today. **Recommendation:** nothing to ship before beta except keeping on the latest 7.0.x; drop the alias after 7.1 is stable and typescript-eslint supports it. **Effort then:** 3 to 5 agent-days (move the five own files off the API or to the new one, bump the three tools, update the toolchain test). **Risk** low. **Rollback** restore the alias. Independent of Solid: Solid 2's package declares no TypeScript minimum and we typecheck Solid 1.9 with TypeScript 7 today, so neither has to go first.

### 3.11 Solid 1.9.18 to 2.0.5

**What changes upstream** (from the migration guide and cheatsheet shipped in the package): the DOM runtime moves out (`solid-js/web` to `@solidjs/web`, `jsxImportSource` changes, `solid-js/store` into `solid-js`); renames (`Suspense` to `Loading`, `ErrorBoundary` to `Errored`, `onMount` to `onSettled`, `mergeProps`/`splitProps` to `merge`/`omit`, `Context.Provider` to the context itself as the element); removals (`batch`, `createComputed`, `createResource`, `on()`, `onError`/`catchError`, `produce`, `Index`, `use:` directives, `classList`, `startTransition`); and semantics that change meaning in code that still compiles:

- `createEffect` takes two arguments (a tracked compute and an untracked apply); the one-argument form is an error.
- **Writes are queued.** After `setX(v)`, `x()` returns the old value until the microtask flush.
- No signal or store writes inside a memo, an effect's compute or a component body (an error in dev).
- A nested `createRoot` is now owned by its parent and disposed with it; `ref` callbacks have no owner.
- Stores: path setters are gone; setters take a draft.

**The ecosystem is not ready.** On npm today: `vite-plugin-solid` supports Solid 2 only on a prerelease line (3.0.0-next.27; the stable 2.11.17 is Solid 1 only); `babel-preset-solid` for Solid 2 is `2.0.0-rc.2`; `@solidjs/testing-library` for Solid 2 is `1.0.0-rc.2`; `solid-transition-group` (1 file of ours) has no Solid 2 release. The only migration tooling found is a community assistant (experimental; its version and target rc do not agree between sources) that covers store setters, some `on()` rewrites, import moves and `classList` in narrow cases; nothing covers the effect split, `batch` removal, read-after-write, `createResource`, or `onMount`.

**What it touches in our code** (`frontend/` and `test/`, TypeScript and TSX; `rg` counts, some over-match):

| Pattern | Sites | Change |
|---|---|---|
| files importing `solid-js` | 1,801 | import paths for moved names |
| `createEffect(` | 665 in 375 files | every one split into compute and apply; 65 are `createEffect(on(` and are the easy ones |
| `onMount(` | 245 in 196 files | `onSettled`, with limits on what it may create |
| `createRoot(` | 627 in 232 files | ownership: each detached root needs `runWithOwner(null, ...)` or a review |
| `batch(` | 118 in 46 files | removed; semantics differ |
| `createResource` | 57 in 29 files | async memo and `Loading` |
| `classList={` | 175 in 126 files | `class={{...}}` |
| `.Provider` | 56 in 27 files | context as element |
| `Index` | 51 in 31 files | `For keyed={false}` |
| `Suspense`/`ErrorBoundary`, `catchError`/`onError` | 24 in 16 files; 19 in 11 files | renames; removal |
| `createComputed` | 31 in 12 files | removed |
| `solid-js/web` | 29 files; `solid-js/store` 23 files | moved |
| `use:` directives | 0 | none |

Hot spots found by reading, not counted: `createSignalAtom` (`frontend/util/util.ts`, 90 references, the Jotai replacement under the layout system) reads back what it just wrote, which returns the old value under queued writes, and `atomWithThrottle` chains updates from it; `createFrameMemo` (`frontend/util/frame-memo.ts`, built on `createReaction`) relies on 1.x timing; the layout model (`layoutModel.ts`, `layoutNodeModels.ts`) deliberately creates detached roots and disposes children by hand, which Solid 2's ownership changes; 31 `getOwner`/`runWithOwner` sites; and **`scripts/solid-stale-read-guard.mjs`**, a build plugin that patches Solid's `Show`/`Match` stale-read throw in `dist/solid.js` by regex and **fails the build by design when the lines change**: Solid 2 changes them (the throw still exists), so the build fails until the patch is re-derived or dropped after a repro on Solid 2 shows whether the dropped-flush hazard still exists (1 to 2 days). The test surface: 2,205 test files, 693 import `@solidjs/testing-library`, 529 import `solid-js`; assertions need `flush()` and the `node` vitest project must resolve the browser build of Solid (not confirmed for the 3.0 plugin line).

**Risk.** High. **Effort.** 25 to 40 agent-days, low confidence. Basis: about 2,000 non-mechanical call sites (effects, roots, batch, resources, memos with an initial value) and the test migration, plus 5 to 8 days of runtime repro for ordering bugs that no type error shows; this is a frontend-wide change that interacts with every reactive module. **Tests:** the existing vitest suite, converted; layout and pane lifecycle tests; the render and typing lab census before and after (Solid 2's batching changes frame cost, in either direction); look checks on both platforms of every surface. **Rollback:** the migration lands in one long-lived branch and merges once; rolling back means reverting that merge, which is why the order of work in 4.1 matters. The 1.x line keeps getting patches (1.9.20 is `v1-latest`), so staying is safe.

## 4. Where "before beta" is not safe, and why

### 4.1 Solid 2: not before beta

Concrete reasons, not a preference: (1) three of the four tools it needs are prereleases today (the Vite plugin, the JSX compiler preset, the testing library) and one has no release (`solid-transition-group`); a beta that depends on release candidates of its own build chain is a risk to the build, not just to the app. (2) The change is not a version bump but a semantic rewrite of about 2,000 sites, and most of them (effects, roots, queued writes) fail silently or at run time, not at compile time; the test suite is the only net, and it has to be rewritten at the same time. (3) It touches every file the beta stabilisation work is also touching, so it multiplies the merge conflicts of a feature-freeze period. (4) The estimated 25 to 40 agent-days cannot be checked against a beta date that this spec does not know.

**Do before beta instead (all valid on 1.x):** take 1.9.20; make detached roots explicit (`runWithOwner(null, ...)`, a no-op on 1.x, to verify per site); add a test that fails on read-after-write through `createSignalAtom`; and run a spike on a branch, on a testbed host, to measure how many tests fail with the beta plugin line (3 days; no merge). **When it can go:** once the plugin and testing library are stable releases, as one planned migration after beta, in the order the guide gives (imports and JSX source, then effects and lifecycle, then async, stores, lists), with the stale-read guard first, owned by the frontend owners with a freeze on the touched modules. If the operator wants it earlier, the first date at which it can honestly be scheduled is when those releases are stable; the spike will say how close that is.

### 4.2 The CEF 158 gate

158 is on the list for before beta, with a gate so that it cannot hold the beta: start now on a separate branch while 3.1 ships. If, N days before the beta cut (N = 10 recommended: one more build round and a day of soak), the 33 probes, the three platform builds, the smoke and the look checks are not all green, the beta ships on 156.0.8078.129 and 158 follows in the first beta patch. The reason this is a gate and not a refusal: no part of the work is blocked on an outside release (the binding is released), only on build time, which the dry runs make predictable.

### 4.3 Items that should simply not be done

katex and marked (3.8): not ours, no benefit, outside mermaid's range. The drift report row should be annotated, not obeyed. The TypeScript alias (3.10): nothing to do until 7.1 and typescript-eslint.

## 5. Plan, order, owners

Waves are by dependency and risk, not by calendar; the beta date was not in the brief or in the repository. Each wave is a set of independent PRs; each PR is one change with its own revert. All follow the standing process (changeset, muxreview, platform look checks where something is visible).

| Wave | When | PRs | Owner (proposed) |
|---|---|---|---|
| 0 | now, in parallel | (a) dompurify and mermaid 12.4.1 lock bump; (b) Node `.nvmrc`; (c) ripgrep 16; (d) solid-js 1.9.20; (e) rustls ring deprecation in one place | Tansy, Camper |
| 1 | now; builds run in the background for 3 to 4 days | (f) CEF fork rebase to .129 and the three runtime builds, then the pins PR | CEF runtime owner (Korp) with each platform's host custodian |
| 2 | after wave 0 lands | (g) Rust 1.100.1; (h) rusqlite 0.43 with the empty-SQL audit and the upgrade-in-place test; (i) CLI pins: claude, gemini, copilot; (j) codex 0.174.0 with schema regeneration | srv owners; Camper |
| 3 | starts now, parallel to 1 and 2, gate in 4.2 | (k) CEF 158: fork port, binding port, `crates/cef` fixes, three builds, soak, then the pins PR | CEF runtime owner (Korp); Linux and macOS testers for the look checks |
| 4 | the Solid spike only, before beta | (l) the Solid 2 spike branch (no merge) and its findings | frontend owners |
| after beta | | Solid 2 migration; aws-lc-rs; TypeScript alias removal after 7.1 and typescript-eslint | frontend owners; srv owners |

**Hosts.** CEF builds are not for the operator's machine. Windows on a Windows testbed host, Linux on the Linux testbed host (check its free disk first), macOS on the Mac (shared; booked). Tell each custodian before a build starts, and one build per host at a time.

**Order inside wave 2.** Rust first (one CI run shows breakage across the crates), then rusqlite (so the audit sees one toolchain), CLI pins any time.

**What must land before the beta release:** waves 0, 1 and 2; wave 3 on its gate (4.2); the Solid spike's findings. **What does not:** the Solid migration, aws-lc-rs, the TypeScript alias, katex and marked.

**Decisions needed (recommendation first):**

1. Solid 2 after beta, with the pre-beta prep and spike (4.1). Alternative: before beta, only if the beta date is more than about 8 weeks away and the plugin and testing library reach stable.
2. CEF 158 on the gate in 4.2, with 156.0.8078.129 shipped first. Alternative: skip .129 and go straight to 158 (saves one build round, leaves the security gap open for two weeks and puts the whole risk on one release).
3. katex and marked left alone, and the drift report row annotated.
4. The ring deprecation silenced in one place for beta; aws-lc-rs after beta (3.3).
5. TypeScript: report 7.0.2 as already in use; alias stays until 7.1 stable and typescript-eslint support (3.10).
6. The beta date: needed to turn the waves into dates and to settle decisions 1 and 2.

### 5.1 Decisions taken

Decisions 1 to 5 above were approved as recommended: Solid 2 after beta with the prep and the spike; CEF .129 first and 158 on the gate of 4.2; katex and marked left alone with the drift row annotated; the ring deprecation silenced in one place for beta and aws-lc-rs after; the TypeScript alias left. There is no beta date yet (decision 6), so the plan runs by waves, and the gate of 4.2 waits for a date.

## 6. Unconfirmed

- The Linux build of Chromium 156.0.8078.129, and whether it has a Stable post: not found.
- Whether the Solid 2 stale-read hazard still drops flushes; whether the 3.0 Vite plugin resolves the browser build under the Node vitest project.
- rusqlite: that `execute_batch` and `query` reject empty SQL in 0.43 (the release note names five functions); the bundled SQLite version of `libsqlite3-sys` 0.40 (from the 0.42 release note only).
- marked 17.x to 18.0.x full breaking list; Node 24.23.0 security content.
- The two CLI rows of the drift report that are not in the four found above.
- Build durations: only the 154-to-.98 numbers exist.
- Every compile statement for Rust 1.100.1, rusqlite 0.43 and `crates/cef` on 158: nothing was built.
