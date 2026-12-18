# DRY and dead-code audit, round 2 (pre-beta)

**Status:** analysis
**Date:** 2026-12-18
**Author:** Deephar
**Baseline:** `main` @ `66aac9d2c84bb94f1ccdbe09b1e110061b2f484d` (v0.60.84, 2026-12-18).
**Compared with:** [the 2026-09-06 DRY and modularity audit](REPORT_DRY_AND_MODULARITY_AUDIT_2026_09_06.md) (main `734214c7f`, v0.55.37), [the 2026-10-20 dead-code analysis](../analysis/ANALYSIS_DEAD_CODE_AND_TREE_SHAKING_2026_10_20.md) (v0.59.35), and a 2026-11-01 architecture/modularity/DRY audit (not present in this tree; measured at main `c8d1721eb`). Static analysis only: no code, tests or docs were changed; no builds, labs, benchmarks or `cargo check` were run.

## 0. The short version

The codebase has grown from ~300K Rust lines to **1.34M** (plus **430K** frontend production lines), and the 09-06 findings have mostly been acted on:

- Duplication with the same `jscpd` settings is **0.27% frontend** (09-06: 2.8%) and **1.16% Rust** (09-06: 3.2%; 0.65% excluding inline test code). The Rust absolute duplicated-line count grew with the code; the *percentage* fell ~2.8×, and frontend fell ~10×.
- Self-annotation comments ("kept in sync", "mirror of", …) fell from **334 in 210 files** to **171 in 143 files**.
- All three 11-01 layer gates now pass at **zero** (frontend import cycles 0, inverted imports 0, `backend/` → `server/` references 0), functions over 100 lines are **342** (about halved from ~700), all but one `check-*` script has tests (32/33 vs 22/34 untested), and CI workflow duplication is **3.63%** (was 11.7%).
- **Dead code is now the larger, easier win.** Roughly **5k public lines** of dead code and obsolete tools are still in the tree and mostly unchanged since 10-20: ~2.9k lines of retired scripts/tools (`verify-package.sh`, `measure-performance.*`, `dev-tools/`, `.reg`, `tools/sandbox/`), ~2.0k lines of dead frontend files (`bundle-summary`, `fork-set`/`useForkSet`, `landingSite`, `newly-shown-guard`, the never-emitted `userinput` chain), and **28 allow-hidden zero-reference Rust items (~139 lines)**. `knip` still reports **522 unused value exports, 966 unused types, 46 unused class members and 3 duplicate exports**; 51 production-unreachable files, almost all test helpers/stubs.
- **The remaining real duplication is structural and concentrated** in four places: the Cursor-era `CrossWindowDragMonitor` darwin/linux fork (~79% same after identifier normalization), the remaining `mcp`↔`skill` RPC/storage/model twins, the `hex`/`large` viewer search code, and a handful of self-clones in `ui_handlers`, `store`, `launcher_ipc` and SQL schema. Migration-with-live-code copies are deliberate (documented in `crates/srv-core/src/migrations/mod.rs`) and should stay.

## 1. Method

Same measurements as 09-06 §1, plus the dead-code pass of 10-20 and the gate outputs from 11-01:

- **Sizes:** `git ls-files`, line counts per crate and file; Rust test files (`tests.rs`, `*_tests.rs`, `tests_*.rs`, `*/tests/*`, `test_support.rs`) separated from production files, inline `#[cfg(test)]` modules still counted inside their source file (as in 09-06); frontend `*.test.*`/`*.spec.*`/`tests/` separated.
- **Duplication:** `npx jscpd@4.3.0` with `--min-tokens 60 --min-lines 8`, run separately over `frontend/` (`--format typescript,tsx`) and `crates/` (`--format rust`), tests excluded (`--ignore "**/*.test.ts,**/*.test.tsx,**/*.spec.*,**/tests/**,**/test/**,**/__snapshots__/**,**/*.snap"` for frontend; `**/*_tests.rs,**/tests.rs,**/tests/**,**/test_support.rs,**/tests_*.rs` for Rust), `--max-lines 20000 --max-size 5mb` so large files are not silently skipped. Every headline clone was re-checked with `git diff --no-index --numstat` and an identifier-normalized diff (identifiers replaced by `ID`, numbers by `NUM`, strings kept); inline-test clone lines were separated by locating each clone after the file's `#[cfg(test)]` line.
- **Self-annotation:** grep for `kept in sync | must match | mirror of | by convention, not shared | copied from` in non-test source files (excluding `docs/` and generated `frontend/types/rpc/`).
- **Symbol collisions:** `fn` and `const` names defined in ≥2 non-test Rust files; top-level TypeScript `function`/`const` names in ≥2 non-test files; `pub struct`/`pub enum` names defined in >1 crate. Regex-based, so trait-impl methods and generic names (`new`, `run`, `Entry`, `Plan`, …) dominate the top; numbers are indicators, not a refactor list.
- **Dependency graph:** path dependencies from each `crates/*/Cargo.toml` (normal dependencies; the `common` self dev-dependency is ignored).
- **Dead code:** `knip` 5.88.1 (`--reporter json`, all issue types; and `--production`), the CI `knip --dependencies --files` command, `cargo machete`, static allow-hidden/pub-item scans over `crates/**/*.rs`, Cargo feature-reachability search, and the `check-settings-keys.mjs` baseline. No compiler verification was run (`cargo check` was not run during the audit); Rust dead-code findings are static and labelled **CONFIRMED (static)** or **LIKELY**, and need one compile when their PR runs.
- **Gates used:** `node scripts/check-import-ratchets.mjs`, `check-function-sizes.mjs --all`, `check-file-sizes.mjs --all`, `check-settings-keys.mjs`, `gen-rpc-stubs.mjs --check`, `gen-mux-events.mjs --check`.

Artifacts (jscpd JSON, knip JSON, scripts and outputs) are local audit scratch, not committed.

## 2. Size and shape

**Rust:** 3,975 `.rs` files, **1,344,266 lines** total (production **1,053,693**; test files **290,573** in 946 files); **11 crates** (baseline 6). The two large crates are `srv-core` (709,906 lines) and `srv` (379,785).

| Crate | Files | Total lines | Production lines |
|---|---:|---:|---:|
| bashwrap | 35 | 13,192 | 12,181 |
| cef | 328 | 120,630 | 116,502 |
| common | 125 | 36,066 | 32,419 |
| lan-firewall | 2 | 537 | 537 |
| launcher | 92 | 42,883 | 37,214 |
| mcp | 105 | 32,599 | 25,635 |
| procstats | 5 | 2,006 | 2,006 |
| remote | 13 | 5,095 | 4,525 |
| srv-core | 2,019 | 709,906 | 548,234 |
| srv | 1,247 | 379,785 | 273,148 |
| tmux-testkit | 4 | 1,567 | 1,292 |

**Frontend:** 6,387 `.ts`/`.tsx` files, **860,224 lines** total (production **430,293** in 4,142 files; tests 429,931 in 2,245 files).

**Top 30 production Rust files** (inline tests included, as in the 09-06 table):

| # | Lines | File |
|---:|---:|---|
| 1 | 3,207 | `crates/srv-core/src/backend/agent_config.rs` |
| 2 | 3,199 | `crates/bashwrap/src/bash_wrap.rs` |
| 3 | 3,161 | `crates/srv-core/src/backend/lan/discovery.rs` |
| 4 | 2,644 | `crates/srv-core/src/backend/blockcontroller/app_server_protocol.rs` |
| 5 | 2,437 | `crates/srv-core/src/identity/resolver/inject.rs` |
| 6 | 2,291 | `crates/srv-core/src/backend/history/index.rs` |
| 7 | 2,213 | `crates/cef/src/commands/window_pool.rs` |
| 8 | 2,144 | `crates/srv-core/src/muxbus/cloud_subscriber.rs` |
| 9 | 2,085 | `crates/srv-core/src/persist_subscriber.rs` |
| 10 | 2,020 | `crates/cef/src/ui_tasks/window.rs` |
| 11 | 1,933 | `crates/cef/src/client/lifecycle.rs` |
| 12 | 1,882 | `crates/srv-core/src/backend/blockcontroller/shell/lifecycle.rs` |
| 13 | 1,867 | `crates/launcher/src/saga/mod.rs` |
| 14 | 1,820 | `crates/srv-core/src/backend/history/mod.rs` |
| 15 | 1,800 | `crates/srv/src/server/muxspect_handlers.rs` |
| 16 | 1,774 | `crates/srv-core/src/backend/fs_ops/host_jobs.rs` |
| 17 | 1,615 | `crates/cef/src/state/mod.rs` |
| 18 | 1,598 | `crates/srv-core/src/backend/blockcontroller/persistent/mod.rs` |
| 19 | 1,531 | `crates/srv-core/src/backend/blockcontroller/app_server.rs` |
| 20 | 1,509 | `crates/srv-core/src/registry/migrate.rs` |
| 21 | 1,500 | `crates/srv-core/src/backend/storage/work_queue.rs` |
| 22 | 1,500 | `crates/srv-core/src/backend/sysinfo.rs` |
| 23 | 1,498 | `crates/srv-core/src/backend/storage/muxbus.rs` |
| 24 | 1,495 | `crates/srv-core/src/backend/container.rs` |
| 25 | 1,494 | `crates/cef/src/browser_api/snapshot.rs` |
| 26 | 1,493 | `crates/srv/src/server/reactive.rs` |
| 27 | 1,492 | `crates/cef/src/app/mod.rs` |
| 28 | 1,492 | `crates/cef/src/browser_api/act.rs` |
| 29 | 1,492 | `crates/srv-core/src/identity/secret_store.rs` |
| 30 | 1,491 | `crates/srv-core/src/backend/reactive/handler.rs` |

The largest frontend production files are `frontend/app/store/rpc-api/generated.ts` (4,093, generated), `frontend/types/srv-types.d.ts` (1,852, hand-maintained), `frontend/app/view/swarm/swarm-model.ts` (1,846), `frontend/app/themes/omarchy/omarchy-themes.ts` (1,579), and `frontend/types/custom.d.ts` (1,537). The gate baseline has **21 files over 1,500 lines**; **333** production files (292 Rust + 41 frontend) are over 800 lines.

**Crate graph** (normal path dependencies; acyclic):

```
common  (leaf)
 ├── procstats ── bashwrap, cef, remote, srv-core, srv
 ├── remote ───── srv-core, srv
 ├── tmux-testkit ── srv-core
 ├── lan-firewall ── launcher, srv
 ├── srv-core ──── srv
 └── mcp, launcher, lan-firewall, bashwrap
```

Compared with the 09-06 star, the workspace has five shared intermediate crates now (`procstats`, `remote`, `lan-firewall`, `tmux-testkit`); cycles remain 0.

## 3. Duplication (jscpd)

| Scope | Sources | Clones | Duplicated lines | % | Baseline 09-06 |
|---|---:|---:|---:|---:|---:|
| Frontend (ts/tsx, tests excluded) | 4,487 | 90 | 1,341 | **0.27%** | 2.8% |
| Rust crates (tests excluded) | 3,034 | 1,011 | 12,203 | **1.16%** | 3.2% |

- **Rust split:** 5,524 of the 12,203 duplicated lines are inside inline `#[cfg(test)]` modules, 799 mixed, **6,891 production lines (~0.65% of 1.05M)**. This corrects the impression of the raw 1.16%: most Rust clone volume is repeated test setup, not copy-pasted production logic.
- **Frontend split:** no inline tests; 90 clones, 74 of them 8–19 lines. 243 lines are platform-fork (`CrossWindowDragMonitor`), 82 mcp/skill model, 163 generated RPC types (`frontend/types/rpc/*`), 153 in vault/sign-in files; the remainder is small self-repeats.
- **Baseline comparability:** the 09-06 report published percentages only (no clone list/JSON), and the 11-01 audit independently measured 0.22% frontend and 1.05% exact in `srv` (with a different 8-line-normalised method), consistent with today's numbers. The drop is real and large; the exact method details of 09-06 (file-size caps, ignore globs) were not saved, so treat the 2.8%/3.2% → 0.27%/1.16% delta as directionally exact, not a byte-for-byte replay.
- **Generated files** (`frontend/types/rpc/*`, `rpc-api/generated.ts`) contain a few identical shapes (`AgentTurnEvent`/`TurnLedger`, `Bundle`/`CommandUpsertBundleData`); those are generator output and are not manual cleanup targets.

### 3.1 Headline clones re-checked with diff and identifier-normalized diff

| Pair | Lines | Exact diff | Normalized diff | Verdict |
|---|---:|---|---|---|
| `CrossWindowDragMonitor.darwin.tsx` ↔ `.linux.tsx` | 226 / 242 | +58/−42 | +51/−35 (**78.9%** unchanged) | Still a shared body behind two whole files; 243 jscpd duplicated lines across this family |
| `CrossWindowDragMonitor.darwin.tsx` ↔ `.win32.tsx` | 226 / 420 | +278/−84 | +273/−79 (35.0%) | Win32 is genuinely different; leave it (as 09-06 said) |
| `TileLayout.darwin.tsx` ↔ `.linux.tsx` (and `.win32`) | 107 / 138 / 106 | — | 39.1% / 65.4% unchanged | Shared `TileLayout.core.tsx` landed; wrappers are thin (vs 597/535/520 at 09-06); only 13 jscpd dup lines remain |
| `mcp-model.ts` ↔ `skill-model.ts` | 316 / 251 | +85/−150 | +51/−116 (**83.9%**) | Frontend twin model still near-identical |
| `app_api/mcp.rs` ↔ `skill.rs` | 689 / 962 | +664/−391 | +501/−228 (**47.9%**) | RPC layer still shares half its shape |
| `storage/mcp_servers.rs` ↔ `skills.rs` | 852 / 1,445 | +1,191/−598 | +1,088/−495 (24.7%) | Storage half was abstracted (`managed.rs`, 1,079 lines) but the store modules still share a quarter |
| `hex-find-bar.tsx` ↔ `large-find-bar.tsx` | 83 / 84 | +34/−33 | +27/−26 (**67.9%**) | Clone window 40L/386T; share a find bar |
| `hex-find-state.ts` ↔ `large-find-state.ts` | 139 / 211 | +133/−61 | +121/−49 (42.7%) | Two clone windows (10L, 14L) |
| `ActivityAnimation.tsx` ↔ `AsciiSpinner.tsx` | 75 / 57 | +21/−39 | +19/−37 (74.7%) | Small shared spinner animation |
| `files-icons.ts` ↔ `files-thumbs.ts` | 166 / 163 | +72/−75 | +65/−68 (60.8%) | Shared icon/thumb helpers |
| `pane-magnify-hidden.ts` ↔ `pane-minimized.ts` | 44 / 39 | +14/−19 | +9/−14 (79.5%) | Small shared pane state check |
| `useWindowDrag.darwin.ts` ↔ `.linux.ts` | 143 / 137 | +83/−89 | +83/−89 (42.0%) | Genuinely platform-specific; leave |
| `browser-section.tsx` ↔ `sign-in-test-mode.tsx` | 434 / 109 | +63/−388 | +50/−375 (88.5%) | Sign-in area — **routed separately** |
| `owner_only.rs` ↔ `process_hardening.rs` | 783 / 810 | +673/−646 | +656/−629 (19.0%) | Security hardening — **routed separately** |

### 3.2 Production Rust clone groups (by value)

1. **Inline test scaffolding:** `agent_handlers/mod.rs` self-clone 105L; `notify_handlers.rs` self-clones 42+35+27L; `session_restore.rs` 45L; `delete_block.rs`↔`tear_off_block.rs` 45L; `persist_subscriber.rs` 31+27L; `ui_handlers` test repeats. ~5.5k lines total; test-only, low risk.
2. **SQL/DDL and storage setup:** `storage/migrations/store_schema.rs` (377 dup lines) and `object_schema.rs` (147), `store.rs` (298), `history_layer.rs`, `agent_native_memory_versions.rs`; touches Vault/account tables and store setup — **routed separately**.
3. **Migrations:** `m0025` ↔ `m0028` 73L, `m0044` ↔ `m0053` 24L, `m0020`/`m0045` ↔ `mcp_servers.rs` 31/26L. These are deliberate frozen copies of live logic; the policy is stated in `crates/srv-core/src/migrations/mod.rs:52-59`. **Leave them.**
4. **Launcher IPC handshake:** `cef/src/launcher_ipc/mod.rs` self-clones 51+35+28L (309 dup lines in the file) — Windows/Unix connect and Register handshake repeated; medium risk, host/launcher area.
5. **UI automation handlers:** `srv/src/server/ui_handlers.rs` 348 dup lines across five handlers sharing target/guard/proxy/error boilerplate; touches pane-authorization guard — **routed separately**.
6. **Job store:** `job_cloud.rs` `insert` vs `job_runs.rs` `job_run_insert` 41L identical SQL/params block; low risk extract.
7. **Launcher supervisors:** `supervisor/unix.rs` ↔ `windows.rs` 30L + 24L clones (whole files 1,071/1,398 lines, 27.5% normalized unchanged); intentionally deferred until a 3-platform plan — **not a mechanical PR**.
8. **MCP tool boilerplate:** `agents_tool.rs` 231 prod dup lines, `pty_shell.rs`↔`shell.rs` / `panes.rs` / `overlap.rs` / `browser.rs` ~200–450 lines; mostly repeated argument parsing/result formatting. `agents_tool` touches pins/Jekt trust and `browser` touches grants/Vault, so only the shell/pane families are public-safe.
9. **Small pairwise:** `bash_wrap.rs` self 25L (EOF/Disconnected CR flush), `container_turn.rs`↔`acp_start.rs` 24L, `launcher/build.rs`↔`cef/build.rs` 24L, `editor_file_watcher`↔`media_file_watcher` 28L (test-only clone window), `cli_prune`↔`cli_uninstall` 25L (test-only), `def_schema`↔`input.rs` 34L (test-only), `owner_only`↔`process_hardening` 26L (security).

## 4. Self-annotation and symbol collisions

**Self-annotation:** **171 occurrences in 143 non-test files**, down from **334 in 210 files** (09-06). By pattern: `must match` 65, `mirror of` 44, `copied from` 41, `kept in sync` 18, `by convention, not shared` 1 (some lines match more than one). Top files: `srv-core/src/migrations/carry_forward.rs` (11), `storage/agent_uid_keys.rs` (4), `cef/src/browser_pane/profile_carry.rs` (3), `tmux_control/mirror.rs` (3). The survivors cluster at migration carry-forward, provider catalogs, platform hooks and generated-boundary comments, not at the old RPC-stub concentration.

**Symbol collisions (non-test files):**

| Kind | Distinct names | Names in ≥2 files | Top collisions |
|---|---:|---:|---|
| Rust `fn` | 37,386 | 2,827 | `new` 248, `run` 180, `register` 127, `drop` 120, `parse` 118, `read` 100, `start` 93 |
| Rust `const` | 6,654 | 787 | `SCHEMA` 51, `NOW` 31, `DAY_MS` 21, `POLL` 20, `FILE_NAME` 19, `ACTIONS` 18 |
| TS `function` | 10,870 | 362 | mostly generic names; no single outlier |
| TS `const` | 4,854 | 294 | `errorText` 13, `keyOf` 11, `listeners` 10, `PERF_LOG_PREFIX` 10, `POLL_MS` 10 |
| `pub struct` (across crates) | 3,919 | 163 | `Entry`, `Found`, `Limits`, `Plan`, `Rect`, `Report` (generic names; distinct local types) |
| `pub enum` (across crates) | 829 | 54 | `Verdict`, `Kind`, `Answer`, `Effect`, `Event`, `Outcome`, `Phase` |

Most collisions are trait methods/impls and generic local names, not shadows. The genuine duplicate-concept candidates are the ones called out in §5 and §6 (provider catalog, twin primitives, `UI...` types) rather than raw name counts.

## 5. The 09-06 five root causes: status now

| # | Root cause | Status | Numbers now vs 09-06 |
|---|---|---|---|
| 1 | No codegen across the Rust↔TS boundary | **Fixed for typed RPC; partly fixed overall** | `gen-rpc-stubs.mjs --check` says **545 generated stubs current**; `gen-mux-events.mjs --check` says **154 typed events** all subscribed; generated RPC types **1,399 files / 16,010 lines**; `frontend/app/store/rpc-api/generated.ts` **4,094 lines generated** (vs 322 hand-maintained stubs, no generator). Still hand-maintained: `frontend/types/srv-types.d.ts` **1,853 lines**, `frontend/app/store/services.ts` **485 lines / 61 methods** (header says hand-maintained), provider catalog still 3 copies (`providers.rs` 1,082 + per-provider modules, `cef/providers.rs` 331, `catalog.ts` 695 = ~2,108 lines vs 2,601; `Keep in sync` comment at `catalog.ts:120`). |
| 2 | `agentmux-common` not used as a common | **Mostly fixed; common grew** | `common`: **125 files / 36,066 lines** (09-06: 12 / 8,202). `CREATE_NO_WINDOW`: 55 occurrences in 32 files, **one** local private copy left (`srv/src/agentmux_cli/process.rs:153`) + the `common::win32` constant (was 21 private copies). `now_ms`: **one** `common::time::now_ms` (plus 3 unrelated/test helpers; was 20+6). `event_log`: one 477-line implementation in `common`, launcher/srv-core are thin wrappers (were two 415-line copies differing in 56 lines). `WindowKind`: **one** definition (`common/src/ipc/types.rs`; was shadowed in cef). `common::process` has `kill_tree`/`force_kill_tree`; direct `taskkill` remains in `srv/src/agentmux_cli/upgrade_apply.rs` and one test (was 4 production `taskkill` + 3 `libc::kill`). ObjC externs: **15 cef files** still declare `objc_msgSend` (deferred on macOS compile). Broadcast chunk constants still mirrored in `crates/mcp/src/tools/fleet.rs:243` (1 sync comment). |
| 3 | Whole-file platform forks | **Mostly fixed; one real fork remains** | Platform files: **12** across 4 families (was 15 across 5); `zoom.*.ts` family gone (single `zoom.ts`). `TileLayout` shared core landed; wrappers 107/138/106 lines vs 597/535/520; jscpd frontend platform dup now **243 lines** (was ~3,100 TileLayout alone). `CrossWindowDragMonitor` darwin/linux still **78.9%** identical after normalization (226/242 lines; 243 jscpd lines); win32 is different. `useWindowDrag` and `window-controls` remain per-platform by decision (42.0% / 14.2% normalized unchanged). |
| 4 | Twin primitives built by copy-rename (`mcp`↔`skill`) | **Partially fixed; still twins in RPC/model** | Storage shared abstraction exists (`storage/managed.rs`, 1,079 lines); `storage/mcp_servers.rs` 852 ↔ `skills.rs` 1,445 still 24.7% unchanged normalized (was 939/1,353, ~243 jscpd dup lines). RPC `app_api/mcp.rs` 689 ↔ `skill.rs` 962 still **47.9%** normalized unchanged (was ~58% "structurally identical"). Frontend `mcp-model.ts` 316 ↔ `skill-model.ts` 251 still **83.9%** unchanged; the two `Agent*Modal` files are gone from the tree, and the manager UI diverged (`mcp-manager-view.tsx` 125 vs `skill-manager.tsx` 510, 8.4% unchanged). |
| 5 | Parallel saga/reducer frameworks in launcher and srv | **Stayed the same, by decision** | Decision doc exists (`docs/architecture/DECISION_SAGA_REDUCER_TWO_FRAMEWORKS_2026_09_07.md`, 47 lines) and module headers carry cross-references. No code shared. Sizes grew: launcher `saga/` 6 files / **4,011 lines** (3,531 prod; was 3,285), srv `sagas/` 38 files / **15,659 lines** (13,230 prod; was 5,873); launcher `reducer/` 6 files / 5,584 (was 5,555), `srv-core/src/reducer/` 14 files / 6,766 (was 5,839). This is a naming/documentation success, not a dedup one. |

## 6. The 11-01 audit findings: status now

| # | 11-01 finding | Status | Numbers now |
|---|---|---|---|
| 1 | Layer gates and cycles (frontend cycles 85, inverted 58, backend→server 69) | **Fixed** | All three ratchet baselines have **0 entries**; `check-import-ratchets` reports **0** cycle files, **0** inverted imports, **0** backend→server references (2,727 frontend files, 1,724 backend files read). |
| 2 | No function-length gate; ~700 functions >100 lines | **Fixed gate; outliers halved** | Gate active; **342** functions over 100 lines in baseline (**218 Rust + 124 TS**); 21 files over 1,500; 333 production files over 800 (292 Rust + 41 frontend). Largest production files listed in §2 (top 3,207 lines, vs 7,151 `persistent.rs` and 4,633 `mcp/main.rs` at 09-06). |
| 3 | Agent/document reducers monolithic | **Done** | `frontend/app/store/agent-pane-state/reducer.ts` **120 lines** (was 1,975-line file / 1,696-line `update()`); `agent-document/reducer.ts` 1,218 lines with per-command split; progress table marks both done. |
| 4 | Agent vocabulary in `view/agent`, store imports view | **Done** | `frontend/app/agent-model/` exists with **56 files**; inverted-import ratchet baseline **0** (was 58, incl. 23 store→view pairs). |
| 5 | Host IPC catalog drift + inline handler closures | **Partly fixed** | `scripts/gen-ipc-catalog.mjs` + test exist; catalog gate in place. `route_command` **932 lines** (was 1,178, −21%); `register_typed` call sites total **566** across srv (was 424 named handlers; count grew with the product); handler-domain splits continuing. |
| 6 | No docs reference checker | **Fixed** | `scripts/check-doc-references.mjs` runs in CI (`ci-pr.yml:1180`) against a **25-entry** baseline (`scripts/doc-references.baseline`). |
| 7 | Flat `backend/` (260 entries) | **Partly improved** | 64 concept directories now (`memory`, `lan`, `update`, `widget`, `tower`, `container`, `move_in`, …) but **350 flat `.rs` files** remain alongside; top-level entries 414 (grew with code). Grouping is underway, not finished. |
| 8 | Concepts written twice (formatBytes, container test, provider catalog, mcp/skill) | **Partly fixed** | `formatBytes`: **1** definition (`frontend/util/format-bytes.ts`) vs 7. Container test: `RuntimeKind` in `srv-core` + `frontend/util/runtime-kind.ts` (+ tests). Provider consistency tests now exist (`pin-consistency.test.ts`, `runtime-defaults-consistency.test.ts`, `catalog-parity.test.ts`); catalog still 3 copies (~2,108 lines). MCP/skill twins still open (see §5 #4). |
| 9 | CI duplication and untested gates | **Mostly fixed** | Check scripts with tests: **32/33** (only `check-audio-creators.mjs` untested; was 22 of 34 untested). Workflows: jscpd yaml (6-line min) **3.63%** duplicated lines vs 11.7%; 3 composite actions (`actions-broker`, `install-remote-helper-toolchain`, `resolve-cef-runtime-tag`); 54 workflow files. |
| 10 | `common` single-consumer modules and launcher supervisors | **Partly fixed / deferred by decision** | `common` grew to 36,066 lines / 125 files; `event_log`/`time`/`win32`/`process` lifted; `launcher` supervisors untouched (unix 1,071 lines vs windows 1,398; 30L+24L clone windows; 27.5% normalized unchanged), waiting on a three-platform plan. |

## 7. Dead code

### 7.1 Frontend (knip)

- **Full knip:** **0 unused files, 0 dependency issues** (CI `--dependencies --files` passes; one harmless config hint for `sdk/**/*.css` in `ignoreFiles`). Unused: **522 value exports** (`exports` 521 + `nsExports` 1), **966 types**, **46 class members**, **3 duplicates**. These are mostly `export` keywords or historical re-exports that no file imports (e.g. perf constants `SLOW_JSON_CONTINUATION_MS`, `HOST_BUSY_CPU`, helpers `reportInstant`, `setObjectValue`); removing the keywords is a hygiene pass, not line removal.
- **Production knip:** **51 files unreachable from production entries** and 2,346 exports / 1,695 types flagged in production mode. Most of the 51 are test helpers/harnesses (`test/vitest-setup.ts`, `test/jsdom-ts-tests.ts` (used by `vitest.config.ts`), layout test utilities, fake clients, fixtures) or platform entry files. Confirmed dead or test-only candidates:
  - `frontend/app/view/bundle-summary.tsx` (138) + `.scss` (68) + test (103): only its own test imports it; known from 10-20, unchanged.
  - `frontend/app/view/agent/fork/fork-set.ts` (164) + `useForkSet.ts` (37) + tests (140 + 78): no production import anywhere; only its own test imports `useForkSet`; likely an unfinished/unused fork-planning feature.
  - `frontend/layout/lib/landingSite.ts` (104) + test (112): only its own test.
  - `frontend/app/util/newly-shown-guard.ts` (43) + test (49): only its own test.
  - `frontend/app/links/entities/label-check.ts` (49) + test (31) and `segment-cache.ts` (44) + test (36): test-only helpers with no production import.
  - Never-emitted userinput chain: `frontend/app/modals/userinputmodal.tsx` (194) + `.scss` (58) + test (480), imported only by `frontend/app/store/ui-event-subs.ts` (its `WpsEvent.UserInput` subscription, 8 lines), `UserInputService` in `services.ts` (~8 lines), `UserInput*` types in `srv-types.d.ts`, and the Rust side (`EVENT_USER_INPUT` const is zero-reference; `userinput.SendUserInputResponse` is an "Accepted and dropped: user input routing is not wired yet" stub at `srv/src/server/service/misc.rs:58`; the Rust module was removed in round 1). No emitter exists.
  - `frontend/app/keybindings/doc.ts` (103), `frontend/app/backdrop/PaneScope.tsx` (21), `frontend/app/view/agent/agent-view-sources.ts` (41), `layout-browser*.ts` (714 across four files) are test/documentation helpers imported by tests or `vitest.config.ts`; they are not production code, but keep-or-move is a test-infra decision, not a deletion I would do blind.
- **Unused CSS:** not re-audited beyond 10-20 (low value; heuristic false positives).

### 7.2 Rust

Static analysis only (no `cargo check`); verify with the compiler in the deleting PR.

- **`allow(dead_code)` census:** **340** non-crate-wide + **32** crate-wide attributes across **159 files** (10-20: 365 total allows, 229 `dead_code`, 13 crate-wide). Of the 32 crate-wide ones, **15 are unconditional** and 17 are `cfg_attr` per-platform/platform-test guards (legitimate cross-platform allows). 132 attributes are `cfg_attr`-conditional.
- **Zero-reference allow-hidden items:** **28 items, ~139 lines** (10-20: ~97 items, ~570 lines — about 75% removed). Examples: `messaging/slack/rest.rs::post_response_url` (18L), `launcher/host_pipe/connection.rs::ConnectionTelemetry` (17L), `eventbus.rs::wait_for_connection` (16L), `storage/store.rs::delete_by_otype` (13L), `messaging/mod.rs::InboundMsg` (11L), `storage/store.rs::exists_raw` (10L), `blockcontroller/mod.rs::stop_all_controllers` (6L), five `META_KEY_CMD_*` consts, four event/file-op consts in `mps.rs`, `server/mod.rs::mod people_editor`.
- **Test-only allow-hidden items:** roughly **43 items** (used only by tests; 10-20 counted ~81 items / ~1,390 lines). These include the 12 `app_server_protocol` methods marked "Unwired until Slice 4/6" (~305 lines), `reactive/sanitize.rs::validate_muxbus_url`, `rpc/engine.rs` test accessors, etc. Leave the unwired Codex protocol methods until the owner decides to finish Slice 4/6; the rest is low-value test-only cleanup.
- **Public items with no use outside their crate:** of **20,296** non-generic `pub` items in the 7 library crates (`cef`, `common`, `lan-firewall`, `procstats`, `remote`, `srv-core`, `tmux-testkit`), **8,673 (42.7%)** are not mentioned in any other crate's non-test file (~91,866 lines gross including bodies — an upper bound, not all dead: trait impls, macros, `#[cfg]`-only uses and item-name collisions inflate it). A tighter grep finds **187 items (~741 lines)** with only the declaration occurrence in the defining file; examples: `agent_state.rs::register_turn` (19L), `storage/store.rs::delete_by_otype` (13L), `storage/work_prs.rs::work_pr_get` (10L), `storage/store.rs::exists_raw` (10L), `tmux-testkit/control.rs::stop_recording` (7L), `common/api_types.rs::UiBrowserOpenResponse` (3L). Treat these as **LIKELY** candidates for one compile-verified cleanup, not as a blind bulk delete.
- **Duplicated helper bodies from 10-20 (R-6):** not fully re-measured; the headline pairs still exist in the `common`/`launcher` overlap (`owner_only`/`process_hardening` etc.), mostly security-adjacent.
- **Cargo features:** 11 entries; all 10 real features have a `cfg(feature = ...)` use or a downstream enable; only the conventional `cef` `default` alias has no reader (normal). **No unused feature.**
- **Settings:** `check-settings-keys` passes with the known 8-line baseline = 4 unread schema keys: `conn:askbeforewshinstall`, `conn:wshenabled`, `window:confirmclose`, `window:dimensions` (`schema-not-read`; each also has no description). This is the owner-decides-remove-or-wire list; no new unread keys.
- **Dependencies:** `cargo machete` reports **0 unused dependencies**; knip reports **0 unused/missing npm deps**. Config leftovers from 10-20 remain: `package.json` still has `"package:portable": "task package:portable"` with no such Taskfile task, `"workspaces": ["docs"]` with no `docs/package.json`, and `semver` in devDependencies with no import; `Taskfile.yml` still has `storybook`/`storybook:build`, `artifacts:*` and `copyfiles:*:*` entries whose tooling is gone. (CI's knip `--dependencies --files` does not flag these because they are not import-based dependencies.)

### 7.3 Half-finished paths behind disabled/unwired code

1. **`app_server_protocol.rs` unwired methods/types:** **15** "Unwired until … Slice 4/6" markers (12 async methods: `fork_thread`, `read_thread`, `list_threads`, `archive_thread`, `read_account`, `logout_account`, `login_account`, `cancel_login`, `steer_turn`, … plus enums/structs `ThreadListCwdFilter`, `AccountLoginOptions`, …). ~305 lines, deliberately deferred and test-only allowed. **Routed separately** (account/login/sign-in protocol); owner decision to finish or drop.
2. **`userinput` chain:** Rust module already deleted; `EVENT_USER_INPUT` const, `SendUserInputResponse` accepted-and-dropped stub, frontend subscription/modal/service/type remain (see §7.1). Delete as one coordinated public PR series; no producer exists.
3. **`srv/src/server/service/window_mutate.rs::handle_set_window_opacity`:** 29-line handler, comment at lines 80-85 says "Phase 2, not yet wired: nothing calls this arm today"; no srv reference registers/calls it (the cef host has its own separate `HostCommand::SetWindowOpacity` handler). Owner decision (wire or delete); public UI/window area.
4. **Launcher saga `IssueCmd` "target not yet wired; log-only"**: one log-only branch at `crates/launcher/src/saga/mod.rs:535`; informational, small.
5. **`app_server_protocol` type slices and `userinput` are the only substantial disabled paths found**; no disabled workflow jobs (`if: false`) were found.

### 7.4 Round-1 (10-20) items: what landed and what did not

- **Landed:** ijson stack deleted; Rust `userinput.rs` deleted; three unreferenced box-art PNGs gone; allow-hidden dead volume down ~75%; zero unused Cargo/npm dependencies; `check-file-sizes` / function-size / import ratchets hold.
- **Still present:** all of win #1 (Taskfile/package cruft), the frontend userinput chain (win #3 half done), win #4 scripts (`verify-package.sh` 142 lines, `measure-performance.{sh,ps1}` 350, `scripts/dev-tools/` 346, `tools/enable-crash-dumps.reg` 21, `tools/sandbox/` 2,001), `bundle-summary` (win F-2), and the `srv-types.d.ts` hand-maintained mirror (1,853 lines). The repo is still carrying roughly **2.9k lines** of dead scripts/tools, **2.0k lines** of dead frontend files and **~139 lines** of allow-hidden Rust dead code.

## 8. Ranked slimming items

Value = lines removed ÷ risk; owning area is the natural reviewer. Line estimates count non-blank lines (`grep -c .`), so actual diff deletions are higher. "Routed separately" marks the security/Vault/sign-in/Jekt-trust touchpoints for separate routing.

| # | Item | Evidence | Est. lines removed | Risk | Owning area | Route |
|---:|---|---|---:|---|---|---|
| 1 | Delete retired-stack scripts and old tools | 10-20 evidence confirmed unchanged on 12-18: `verify-package.sh` 142, `measure-performance.{sh,ps1}` 350, `scripts/dev-tools/` 346, `enable-crash-dumps.reg` 21, `tools/sandbox/` 2,001 (owner OK first) | **~2,860** | none–low (sandbox low-medium, owner OK) | packaging / dev tooling | public |
| 2 | Delete dead frontend files | knip production + grep: `bundle-summary` 309; `fork-set`/`useForkSet` + tests 419; `landingSite` + test 216; `newly-shown-guard` + test 92; `label-check`/`segment-cache` + tests 160; `userinputmodal` chain 194+58+480+~25 wiring | **~1,950** | low (userinput low-medium: regenerate generated events) | UI / layout / modals / agent pane | public |
| 3 | Delete allow-hidden zero-reference Rust items | 28 items ~139 lines; 10-20 list confirmed; zero-reference scan incl. tests | **~139** | low (needs one compile) | srv-core / cef / messaging / launcher | public except 3 flagged items |
| 4 | Share `CrossWindowDragMonitor.core.tsx` for darwin+linux | 78.9% normalized unchanged; 243 jscpd dup lines; leave win32 | **~180–220** | medium (drag behavior; needs macOS + Linux look check) | drag / window UI | public |
| 5 | Extract shared find bar/state for `hex` and `large` viewers | clone windows 40L/386T + 12L/189T + 13L; whole files 67.9% / 42.7% unchanged | **~80–100** | medium | editor viewers | public |
| 6 | Fold small frontend clones (ActivityAnimation/AsciiSpinner, files-icons/files-thumbs, pane-magnify-hidden/pane-minimized) | 74.7%, 60.8%, 79.5% normalized unchanged | **~105** | low–medium | UI/files/block | public |
| 7 | MCP tool boilerplate helpers (`pty_shell`/`shell`/`panes`/`overlap` only) | jscpd prod dup: pty_shell/shell 99, panes/pty_shell 96, overlap self 96, plus helpers | **~200–300** | medium | mcp | public (exclude `agents_tool` pins/Jekt and `browser` grants/Vault) |
| 8 | Rust small helper lifts: `job_cloud`/`job_runs` `insert` SQL/params (41L) and `bash_wrap` EOF/Disconnected flush (25L) | verified copies; low-risk internal helpers | **~65** | low–medium | srv-core storage / bashwrap | public |
| 9 | Shared test support for repeated inline test setup | 5,524 of 12,203 Rust dup lines are inline tests; top clones agent_handlers 105L, notify_handlers ~111L, session_restore 45L, delete/tear_off 45L, persist_subscriber ~58L | **~250–400** | low (tests only) | srv / srv-core tests | public |
| 10 | Share `mcp`↔`skill` frontend model (and remaining RPC/storage shape) | mcp-model/skill-model 83.9% unchanged; RPC 47.9%; storage 24.7% (managed.rs landed) | **~100–150** frontend; ~300–500 across RPC/storage | medium for model; high for RPC/storage | agent pane UI; srv-core / srv server | frontend model public; RPC/storage **routed separately** (MCP configs carry env/secrets; owner decision) |
| 11 | Extract `ui_handlers` shared handler body | 348 prod dup lines in one file across click/key/query/drag paths | **~150–250** | medium–high (authorization/driven-pane guard) | srv UI automation | **routed separately** |
| 12 | Deduplicate `store.rs` constructors and live storage DDL (`store_schema`/`object_schema`) | `store.rs` 298 prod dup lines; `store_schema` 377 + `object_schema` 147; migrations frozen copies excluded | **~150–300** | medium–high (store schema, Vault/account tables) | srv-core storage | **routed separately** |
| 13 | Fold `sagas`' twin-sensitive handler clone and other security-adjacent clones | `owner_only`↔`process_hardening` 26L; `hidden_secrets`↔`icon_hints` 20L; `drone_agent`↔`sensitive_handlers` 20L; vault frontend self-clones ~95–153 dup lines; sign-in settings section 20L | **~150–200** | medium | common / cef / srv / vault UI | **routed separately** |
| 14 | Launcher supervisors share one start sequence | 30L+24L clones; whole files 1,071/1,398, 27.5% normalized unchanged | ~50–100 | high (needs 3-platform verification; deferred by decision) | launcher | public only with a 3-platform plan; currently parked |
| 15 | Mechanical unused-export / hand-maintained mirror cleanup | 522 value exports, 966 types, 46 class members, 3 duplicates; `srv-types.d.ts` 1,853 lines with ~56 unreferenced declarations (10-20) | 0–2 per export (mostly `export` keyword); srv-types ~150–300 if types removed | low–medium; touches RPC types, some auth/Jekt types | frontend / API types | partly **routed separately**; do not bulk-delete auth/identity types |
| 16 | Owner-decision settings | 4 unread schema keys (`conn:*` 2, `window:*` 2) | ~8–16 schema/template lines | low; owner decides existence | settings | `conn:*` **routed separately**; `window:*` public |

Things **not** to "fix": migration frozen copies (`migrations/mod.rs` policy), generated RPC type/output duplicates, `useWindowDrag`/`window-controls` platform differences, saga/reducer frameworks (decided split), and text duplication in general (0.27% / 0.65% production).

## 9. Deletion PRs (≤500 lines each, public-repo agent)

These are mechanical, can land independently, and stay under the 500-line guidance. Sizes are non-blank lines deleted, as measured on the baseline (`grep -c .`), so actual `git diff` deletions are higher (D1's 492 non-blank lines are 606 diff lines, for example); doc/README follow-ups are noted.

| PR | What to delete/change | Lines (est.) | Risk | Owning area |
|---|---|---:|---|---|
| **D1** | `scripts/verify-package.sh` (142) + `scripts/benchmarks/measure-performance.ps1` (174) + `.sh` (176) | **492** | none | packaging / benchmarks |
| **D2** | `scripts/dev-tools/` (346) + `tools/enable-crash-dumps.reg` (21) + the deleted-benchmark section of `scripts/benchmarks/README.md` (~20) | **~387** | low | dev tooling / docs |
| **D3** | `tools/sandbox/README.md` (224) + `tests/Sandbox.Tests.ps1` (165) + `package.json` (29) + `config/*.json` (17) | **435** | low | tooling (owner OK first) |
| **D4** | `tools/sandbox/scripts/clone-wavemux.ps1` | **395** | low | tooling |
| **D5** | `tools/sandbox/scripts/install-parsec.ps1` (375) + `bin/sandbox-health.ps1` (85) | **460** | low | tooling |
| **D6** | `tools/sandbox/scripts/install-dev-tools.ps1` (374) + `bin/setup-sandbox-host.ps1` (105) | **479** | low | tooling |
| **D7** | `tools/sandbox/scripts/setup-sandbox-impl.ps1` (343) | **343** | low | tooling |
| **D8** | `tools/sandbox/scripts/sandbox-health-impl.ps1` (327) | **327** | low | tooling |
| **D9** | `frontend/app/view/bundle-summary.tsx` (138) + `.scss` (68) + `.test.tsx` (103) | **309** | low | UI |
| **D10** | `frontend/app/view/agent/fork/fork-set.ts` (164) + `useForkSet.ts` (37) + tests (140 + 78) | **419** | low–medium (confirm no in-flight feature) | agent pane UI |
| **D11** | `frontend/layout/lib/landingSite.ts` (104) + test (112) + `frontend/app/util/newly-shown-guard.ts` (43) + test (49) + `links/entities/{label-check,segment-cache}.ts` + tests (160) | **468** | low | layout / links |
| **D12** | Delete `frontend/app/modals/userinputmodal.paths.test.tsx` (480) | **480** | low | modals |
| **D13** | Remove the userinput modal chain: `userinputmodal.tsx` (194) + `.scss` (58) + `ui-event-subs.ts` subscription (~8) + `UserInputService` in `services.ts` (~8) + `UserInput*` in `srv-types.d.ts` + Rust `EVENT_USER_INPUT` const/stub (~10) + regenerate typed events/types | **~300** | low–medium (regenerate generated files) | UI / srv-core |
| **D14** | Delete 24 public zero-reference allow-hidden Rust items (~131 lines; exclude `META_KEY_CMD_JWT`, `process_tracker/windows.rs::assign_inherent`, `wconfig::{CONNECTIONS,PROFILES}_FILE` for routing) | **~130** | low (one compile) | srv-core / cef / messaging / launcher |
| **D15** | `CrossWindowDragMonitor.darwin.tsx` + `.linux.tsx` → shared core + thin platform wrappers | **~180–220** | medium; macOS + Linux look check | drag / window UI |
| **D16** | `hex` / `large` viewers shared find bar and find state | **~80–100** | medium | editor viewers |
| **D17** | Small frontend clone folds: `ActivityAnimation`/`AsciiSpinner`, `files-icons`/`files-thumbs`, `pane-magnify-hidden`/`pane-minimized` | **~105** | low–medium | UI / files / block |
| **D18** | `job_cloud.rs`/`job_runs.rs` shared `insert` helper (41) + `bash_wrap.rs` EOF/Disconnected flush helper (25) | **~65** | low–medium | srv-core storage / bashwrap |
| **D19** | MCP `pty_shell`/`shell`/`panes`/`overlap` shared arg/response helpers (not `agents_tool`, not `browser`) | **~200–300** | medium | mcp |
| **D20** | Inline Rust test setup shared `test_support` (srv / srv-core; test-only) | **~250–400** | low | tests |

**Routed separately** (not in the public list): D21 `ui_handlers.rs` shared body (~150–250, srv UI auth guard); D22 `store.rs` constructors + live storage DDL dedupe (~150–300, Vault/account schema; leave frozen migrations); D23 `owner_only`/`process_hardening`, `hidden_secrets`/`icon_hints`, `drone_agent`/`sensitive_handlers`, vault frontend self-clones, sign-in settings section (~150–200); D24 `app_api/mcp.rs`/`skill.rs` + storage `mcp_servers`/`skills` twins (~300–500; MCP config carries secrets; owner decision); D25 `app_server_protocol.rs` unwired methods (~305, sign-in/account protocol; finish Slice 4/6 or drop); D26 the 3 flagged allow-hidden items + `wconfig` constants and the 4 unread settings split as noted; D27 `srv-types.d.ts` unreferenced auth/Jekt-adjacent type declarations (owner review).

## 10. Limits and confidence

- **Static only.** No build or compiler round; Rust allow-hidden/pub findings are grep/token based and must be confirmed by `cargo check` in their PR (the `app_server_protocol` and test-only items are intentionally excluded from public deletion PRs). No lab, benchmark or bundle-size measurement was run.
- **jscpd settings differ slightly from 09-06's unreported file-size caps.** Tests and generated/snapshot files excluded; inline Rust `#[cfg(test)]` modules remain inside production files (as in 09-06), and are called out separately here. Headlines were re-checked with file diffs and identifier-normalized diffs; the long tail is jscpd-only.
- **Symbol and pub-item counts are lexical.** They count names, not resolved definitions; trait impls, macros, re-exports and test-only uses inflate them. The 8,673 "no other-crate mention" pub items are an upper bound (91,866 lines), not a delete list.
- **Confidence labels:** sizes, gate results, jscpd exact numbers, knip counts, dependency tools and verified clone pairs are **CONFIRMED** on commit `66aac9d2c8`. Rust dead items are **CONFIRMED static** (zero-reference grep) but compile-unverified; pub-item candidates are **LIKELY**; dead-script/frontend file candidates are **CONFIRMED/LIKELY** as noted.
- Everything is reproducible from a clean checkout with the commands in §1; the generated JSON reports and analysis scripts are local scratch and are not committed.
