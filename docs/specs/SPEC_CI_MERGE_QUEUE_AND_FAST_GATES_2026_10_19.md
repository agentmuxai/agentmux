# Spec: CI that keeps main green: a merge queue with fast gates, quicker PR builds, and a red-main alert

**Status:** implemented. Phase 0 in #5118; Phase 1 (every required check reports in a merge queue) in #5119; Phase 2 (the queue is on: the `main` ruleset, id 25365400, with a merge-queue rule) enabled 2026-10-19, its canary being #5120; Phase 3 (agents merge with `gh-agent pr merge`, which queues the PR) is in the Workspace Rules Global Memory entry "Merging into agentmux main goes through a merge queue"; Phase 4 (a quicker Ubuntu Rust leg) in #5122; Phase 5 (a red main opens a `main-red` issue) in #5121; Phase 6 (the Codex sweep runs from its own workflow file) in #5120, and its scheduled runs succeed.
**Date:** 2026-10-19
**Author:** Lazo
**Verified against:** `agentmux` `main` @ `4c16363db` (2026-10-19), by reading the workflows and measuring recent runs through the Actions API.
**Builds on:** [SPEC_CI_PATH_CONDITIONAL_CHECKS_2026_09_21.md](SPEC_CI_PATH_CONDITIONAL_CHECKS_2026_09_21.md) (the classifier and `CI required`), [SPEC_CI_PR_NIGHTLY_BALANCE_2026_09_12.md](SPEC_CI_PR_NIGHTLY_BALANCE_2026_09_12.md) (what runs per PR and what runs nightly), [SPEC_CI_CHECK_PLACEMENT_PROTOCOL_2026_09_21.md](SPEC_CI_CHECK_PLACEMENT_PROTOCOL_2026_09_21.md).

## 1. Ask

The owner, 2026-10-19, after main went red: "the file size check should be brought in before merge", then, given a merge queue that re-runs only the fast checks: "ok, do the cheaper variant. fix the issue, and improve the CI flow, we want it more robust, but quicker if possible. write an entire fix plan to file".

## 2. What happened

Every push to main from `7d8ce7111` (#5116) on failed `doc status + grep gates`, including the v0.59.33 release commit `4c16363db`:

```
crates/srv/src/backend/history/mod.rs: 1900 lines, allowed 1899 (+1)
```

- #5115 added a line to `history/mod.rs` and raised its baseline from 1898 to 1899.
- #5116's CI ran against a main from before #5115. It added `mod agent_sessions;` (+1) and, against its base, needed no baseline change.
- Each was green. Merged one after the other, the file is 1900. #5118 fixes the baseline.

**Why the gate didn't stop it:** branch protection on main requires `check`, `CI required`, `changeset`, `PR title names the agent` and `Codex review`, but not that a branch be up to date (`strict: false`), and there is no merge queue. So a PR's green CI result can be several merges old when it lands. Any check whose result depends on the rest of main can be beaten by a merge race. That covers the size ratchet, the specs index, a rename in one PR and a new call in another, and two changes to one generated file.

Nobody was told main was red. It was found by the owner, after three failing pushes.

## 3. Today, measured

Two weeks of runs, read from the Actions API on 2026-10-19:

- **Merge rate:** about 50 PRs merged into main in the last 24 hours, about 2 an hour, in bursts.
- **`CI (PR)` wall time on a PR:** 8–10 minutes for a full run (20 recent green runs: 7–10 min).
- **The critical path is the ubuntu Rust leg** (6–9 min): `cargo check --tests` ~1.5 min, then `cargo nextest` ~4.5–7 min. The latter is **~4.5 min compiling test binaries** (`Finished test profile … in 4m 34s`) and **~2 min running** 8,991 tests. The Windows leg (check only) and the macOS check take 3–5 min; vitest shards 1–3 min. `doc status + grep gates` takes under a minute.
- **Required checks, by source:**

| Required context | Where it comes from | Runs on |
|---|---|---|
| `check` | `no-coauthor-trailers.yml` | `pull_request` |
| `CI required` | `ci-pr.yml`, aggregating `changes`, `docs`, `docs-index`, `rust`, `frontend` | `pull_request`, `push` to main |
| `changeset` | `changeset.yml` | `pull_request` |
| `PR title names the agent` | `agent-pr-title.yml` | `pull_request` |
| `Codex review` | a commit status set by `codex-review-gate.yml` | `pull_request_target`, comments, reviews, dispatch, schedule |

- **`Codex review gate`'s scheduled sweep has never started.** Every `schedule` run since it was added (#4900, 2026-10-14) ends in `startup_failure` with no jobs and no error text. `actionlint` finds nothing, and the repository's token defaults (`read`) allow a job to ask for more. So PRs whose Codex status was lost to an outage are not being re-evaluated, as #4900 intended.

## 4. Principles

- **Main stays green by construction:** nothing lands that wasn't checked together with what lands before it.
- **The queue adds as little time as possible:** it re-runs only what a merge race can break and what takes about a minute. The full suite still runs on every PR and on every push to main.
- **Merging must not get harder for agents:** the same `gh-agent pr merge <n>` keeps working.
- **When main goes red anyway, someone hears about it within minutes,** not after three pushes.
- **Every step can be undone by one settings change or one revert.**

## 5. The plan

### Phase 0: unblock main (done, #5118)

Set `history/mod.rs`'s baseline to 1900, which main already is. Moving a line out of the file is left to #5115's and #5116's authors.

### Phase 1: make the required checks report in a merge queue

A merge queue only lands a group when every required check passes on the group's commit, which GitHub reports as a `merge_group` event. Today four of the five required checks run only on PR events, so turning the queue on first would stall every merge. This phase makes each one report on `merge_group`, and decides how much each runs there.

- **`ci-pr.yml`** gets `merge_group: types: [checks_requested]`. In a merge group, `changes` reports `queue=true`:
  - **`docs` (doc status + grep gates) runs in full.** Under a minute; it holds the size ratchet, the specs index check, the doc lifecycle, comment hygiene and the other grep gates. These are exactly the checks a merge race breaks.
  - **`docs-index` runs on ubuntu only.**
  - **`rust` runs on ubuntu only, and only `cargo check --tests`** (CEF-free crates, about 1.5 min on a warm cache). That catches what one PR's rename does to another's call. No nextest, doc tests or binding checks. The Rust cache is restored from main's but not saved by the queue, so queue runs don't evict PR caches.
  - **`frontend` runs one leg, with `tsc --noEmit` and the generated-stub checks (`gen-rpc-stubs`, `gen-mux-events`), no vitest.** (Phase 8 changed this: both legs run, vitest included.)
  - `rust-macos` doesn't run here, nor on a pull request's pushes (since 2026-12-16; it isn't required): the organisation has few macOS runners at once, and a release's macOS jobs wait behind these checks. It runs on a push to main, where one run at a time takes one runner.
  - `CI required` is unchanged: a skipped leg counts as passed, as it already does for path-conditional legs.
- **`check`, `changeset`, `PR title names the agent`** describe the PR, not the code, and each PR's own run already passed before it could enter the queue. On `merge_group` each job runs and passes at once, saying so in its log.
- **`Codex review`** is a commit status on the PR's head. On `merge_group`, a new workflow, `merge-queue-codex-status.yml`, sets `Codex review` to success on the group's commit. A PR can only enter the queue with that status green on its own head, so the queue commit inherits a result that was already required. It's a file of its own, not a job in `codex-review-gate.yml`, because that workflow's scheduled runs fail to start (Phase 6), and a merge group must not depend on whatever causes that.
- **Expected queue time:** about 2–3 minutes: the docs gates and `tsc` run in parallel with a warm-cache `cargo check`.
- **Where the queue mode lives:** in `ci-pr.yml`'s `changes` step, which writes `queue=true` and the narrowed matrices (`rust_os`, `docs_index_os`; `frontend_shards` was narrowed to one leg until Phase 8). Every other run leaves them unset, and each matrix falls back to its full list, so PR and push runs are unchanged.
- **Tests:** the workflows are linted with `actionlint`. A PR that only adds the triggers is safe on its own: `merge_group` never fires until the queue exists. The first queue run (Phase 2's canary) is the end-to-end test.

### Phase 2: turn on the merge queue (repository admin)

Once Phase 1 is on main, add a ruleset for `main` with a merge queue rule:

- merge method **squash** (as now);
- **build concurrency 5**, merge groups **of 1 to 5 PRs**, minimum wait 1 minute, so a burst lands together;
- **"only merge non-failing pull requests"**: a failing group is split and the failing PR removed, the rest retried;
- status check timeout 30 minutes.

The existing branch protection stays, so the five required checks apply to the queue as well.

- **Canary:** after enabling, one small PR goes through the queue first. If its group stalls, the rule is removed (one settings change) and Phase 1's triggers stay harmless.
- **Announce** on the repository's coordination channel and in Global Memory before enabling (Phase 3).
- **Needs an admin**, via `gh-agent sudo --reason … -- api -X POST repos/agentmuxai/agentmux/rulesets …`. It is never a bypass: `--admin` merges stay forbidden (CLAUDE.md).

### Phase 3: agents' merging

`gh pr merge` already handles a queue: on a branch that requires one, it adds the PR to the queue, or enables auto-merge if checks are still running, and any `--squash` is set by the queue instead (`gh pr merge --help`, gh 2.63). What changes for agents:
- **The PR stays OPEN after the merge command** until the queue lands it, usually 2–4 minutes later. A watcher that expects `MERGED` straight away must wait for it, and treat "removed from the merge queue" (the PR's timeline event) as a failure to report.
- **Never `--admin`:** it skips the queue.
- These two lines go into the Workspace Rules Global Memory entry and the coordination channel when Phase 2 is enabled.

### Phase 4: quicker PR CI

The ubuntu Rust leg is the critical path, and two thirds of its nextest step is compiling and linking test binaries. Two standard changes, each measured on its own PR against the numbers in §3:
- **`CARGO_PROFILE_TEST_DEBUG=line-tables-only` and `CARGO_PROFILE_DEV_DEBUG=line-tables-only`** for the CI Rust legs. Backtraces keep file and line; full debug info is the largest part of test-binary codegen and link time. Expected: a third less compile time.
- **The mold linker on the ubuntu leg** (`rui314/setup-mold`): linking 18 large test binaries is a sizeable share of the 4.5 minutes.
- Both change the Rust cache key once, so the first run after each is cold. The measurement is the second run and later.
- **Target:** ubuntu Rust leg from 6–9 min to about 4–6, so a full PR run lands in 6–7 minutes instead of 8–10.

### Phase 5: a red main is announced

A job at the end of `ci-pr.yml` that runs on `push` to main:
- **When `CI required` fails:** it opens, or comments on, one issue titled "main is red", with the commit, the failing jobs and links, and agents watching the repository are notified.
- **When a later push to main is green:** the same job closes that issue, naming the commit that fixed it.
- One issue at a time, so a red streak is one thread, not one per push. With the queue, this should be rare: it catches what the queue's fast gates don't check (a test that only fails on main).

### Phase 6: the Codex sweep that never starts

The scheduled sweep has never started (§3), so PRs whose Codex status was lost are not re-evaluated. Two cheap steps, in order:
1. Move the `sweep` job into its own workflow file with the permissions it needs at workflow level (`actions: write`), so its startup can't depend on `evaluate`'s job-level `if` or `concurrency` expressions on a `schedule` event.
2. If it still fails to start, the run page's annotation says why: it is shown only in the web UI, not the API, so the owner reads it, or a manual `workflow_dispatch` of the new file shows it.

### Phase 7: the queue runs the tests that read the source tree

On 2026-11-02 main was red for about 3 hours. #6193 added a test that scans `crates/srv/src` for a pattern, and #6196 moved a file into the scanned tree. Each passed its own run; together they failed `cargo nextest` on main, which the queue (no tests, by Phase 1) did not run. Cleanup is producing many such moves, so this class repeats.

- **What runs in the queue now:** the Rust leg builds the test targets and runs nextest's `queue` profile (`.config/nextest.toml`) instead of `cargo check --tests`. The profile's `default-filter` names the tests that read the source tree or the files generated from it: `runtime_adapter`'s mode comparison, the spawn-surface inventory, `nothing_else_stops_an_agent`, the part-table reader, the MCP tool and route lists, and the ts-rs `export_bindings_*` tests. Those last make `check-rpc-bindings.sh --check-only`, `check-rpc-codegen-hygiene.mjs` and `check-tsrs-serde-warnings.mjs` (all cheap) meaningful in the queue, so they run there too. The doc tests still don't.
- **The gate scripts** (import ratchets, function sizes, file sizes, the rest of the `docs` job) already ran in full in the queue (Phase 1); nothing changes there.
- **Why a name list:** the cost of a test run is the compile of the srv test binary, not the tests, so the filter only decides which of the already-built tests run. A test that scans the source tree gets added to the list by name, in the same PR that writes it.
- **Cost:** the queue now compiles the test targets, which `cargo check --tests` did not. See the PR for the measured time.

### Phase 8: the queue runs vitest

On 2026-11-10 main's `vitest (1/2)` went red for every PR. #6881 (Vite 8, merged at 10:14Z) added `scripts/shiki-no-themes.test.mjs`, whose last test runs the plugin against the installed Shiki; #6883 (mermaid 12 and Shiki 4.6.0) merged at 19:11Z, and 4.6.0 imports its themes in a form the plugin does not expect. #6883 went through the queue: its group's run (CI (PR), run 42881131825) had #6881 in its tree, and its `vitest (1/2)` job passed, but that job skipped the `vitest run` step (`if: needs.changes.outputs.queue != 'true'`) and ran only `tsc` and the generated-file checks, so no JavaScript test ever ran on the combined tree. The push to main was the first run of this one (run 42882800554). It is the JavaScript twin of Phase 7's race (11-02): about thirty vitest files read the source tree (the i18n key and literal ratchets, colour and token guards, import-layering tests) and a few read the installed packages, so a list by name, as Phase 7 keeps for the Rust tests, would be long and out of date within a week.

- **What runs in the queue now:** both frontend legs in full, including `vitest run --shard=N/2`. `frontend_shards` is no longer narrowed for a merge group.
- **Cost:** no added queue time. A full vitest leg takes about 280 to 305 s in a PR run (runs 42774863425 and 42882800554), and the queue's ubuntu Rust leg, which the group waits for anyway, takes about 410 s (run 42881131825). It is about 10 more runner minutes per group, not per PR, as the group of up to five PRs runs once.
- **Still not in the queue:** the Windows and macOS legs, the rest of the Rust tests and the doc tests; each ran on its PR and runs again on the push to main.

### Phase 9: an entry that changes no Rust input skips the Rust job (2026-11-24)

On 2026-11-24 each queue entry took 13.5 to 18.5 minutes (the last twelve `merge_group` runs of "CI (PR) — compile tests + run"), and almost all of it was the Ubuntu Rust job, whose nextest step alone took 13 min 22 s in run 45447896545. An entry of four files under `frontend/` and a changeset paid all of it. A pull request like that already skips the Rust job (R8 of `SPEC_CI_PATH_CONDITIONAL_CHECKS_2026_09_21.md`); the queue did not, because its `merge_group` branch wrote `rust=true` before the classifier ran.

- **What changes:** the `merge_group` branch of the `changes` job lists the files the entry changes (`git diff --name-only --no-renames base_sha head_sha`, the event's two shas) and runs `scripts/ci-classify-changes.mjs --queue`, which applies the pull-request rule to them. It takes two answers from it, `rust` and `cef`: `cef` gates the agentmux-cef Windows compile check, so an entry that changes what agentmux-cef is built from runs it (and the `cef-crate` leg that reads the same output). Everything else the queue sets stays: both frontend legs in full, the docs gates, `deps=false`, `queue=true`, the Ubuntu-only matrix.
- **Each entry is compared with the one ahead of it.** GitHub builds a group on the previous group's commit (the group's branch name ends in that base), so `base_sha` is the entry ahead, or main for the first. An entry is judged by what it adds, not by what the queue already holds.
- **Why it is safe:** the Rust job's result depends only on the Rust inputs and the paths under `frontend/` the crates read (`RUST_READS_FRONTEND`, which a test checks against the crates). An entry that changes none of them leaves the tree's Rust inputs as its base had them, so its Rust result is the base's. The base's Rust job ran the last time an entry that did change those inputs went through the queue, or on the push to main. Both checks the job ends with, "RPC bindings are current" and "ts-rs parses every serde attribute", read only Rust types and the build's warnings and `frontend/types/rpc/`, which is in the list, so a frontend-only entry cannot change what they see and nothing is moved out of the job.
- **What the queue no longer does:** it used to be a second chance for a path nobody listed (the R8 text said so). The test that lists every `frontend/` path the crates name is now the only guard for those, plus the push to main, which runs the whole suite and opens a `main-red` issue.
- **Fail open (R2):** no sha, a failed fetch or diff, an empty list, an entry that is not a path, a classifier error: `rust=true` and `cef=true`. The outputs are written once, after the decision. A workflow, a script, a manifest, a lock file, a Rust file or a path the classifier does not know runs the job. A release PR (R7) is not skipped in the queue: it changes manifests.
- **`CI required`** reads a skipped `rust` job as passed, as for a pull request, and fails when it ran and failed or when `changes` failed.

### Phase 10: the queue builds the core crate's test harness once (2026-11-24)

A queue entry that does change Rust took 14.4 minutes in the Ubuntu job (job 138636759675), of which 13.2 were cargo compiling in three staged calls of `scripts/ci-nextest-run.sh` and the 1,212 tests took 6.9 seconds. The verbose log of a queue-shaped run on a PR shows the core crate's test harness compiled in the first call (`--lib`) and again in the third (the run's call), 3.5 minutes each. The two compiles are the same unit, built against two builds of one third-party dependency: the `--lib` call resolves it one way, and the server layer's call and the run's call resolve it the other way. Why a `--lib` call alone differs was not pinned down.

- **What changes:** the queue lane drops the first call. It builds the server layer's harness alone (`--bin agentmux-srv`), checks the other crates, and the run's call builds the core's harness once, with only small crates beside it (mcp, common's one integration test).
- **Tried and not used:** one call for everything with one job. It builds each unit once but took 14.3 minutes of compiling, because with one job each rustc also gets one LLVM thread (the core's harness took 5.5 minutes, not 3.5).
- **Memory:** the staged calls existed so the core's harness (about 10 GB) and the server layer's (8 to 9 GB) are not compiled at the same time on a 16 GB runner. The order keeps that: the server layer's harness is built alone, and the core's is built later beside only small crates, as it already was in the third call. The resource trace, the memory ceiling, the time limits and the retry of a stalled attempt are unchanged.
- **Unchanged:** the pull-request lane keeps its staged builds; the bindings checks and the tests the queue runs are the same.

## 6. Order and size

1. Phase 0: #5118.
2. Phase 1: one PR (workflows, this spec). Safe on its own.
3. Phase 2: settings, after Phase 1 merges, with the canary and the announcement (Phase 3).
4. Phase 4: one PR, measured over a few runs before and after.
5. Phase 5: one PR.
6. Phase 6: one PR.

## 7. Risks and rollback

- **A required check never reports on `merge_group` and the queue stalls.** Phase 1 adds every required check before Phase 2 enables the queue; the canary catches anything missed; rollback is removing the ruleset.
- **The queue checks less than a PR run.** By design: no full test run in the queue (Phase 7 adds only the source-scanning tests). Any other test broken only by two PRs together is still caught by the push run on main, which Phase 5 now announces. Before this spec nothing caught any race at merge time.
- **Queue run time grows** if the Rust cache misses. The queue restores main's cache, which every push to main saves.
- **Agents' watchers misread a queued PR as not merged.** Phase 3's note, and the PR stays open, so nothing is lost; at worst a watcher reports "not merged yet".
- **A release PR waits in the queue** like any other. The auto-tagger finds the release commit by its subject on main, which the queue's squash commit keeps (`chore: release vX (#N)`).

## 8. Decisions for the owner

- **D1. Merge queue settings (§5 Phase 2):** squash, concurrency 5, groups of up to 5, 1 minute wait, only non-failing PRs. *Recommended as written.*
- **D2. No tests in the queue:** the queue re-runs the docs and size gates, `cargo check` and `tsc`, about 2–3 minutes, and leaves tests to the PR run and the push to main. *Recommended*, as decided on 2026-10-19 ("do the cheaper variant").
- **D3. Red main announced as one GitHub issue (§5 Phase 5).** *Recommended.* The alternative is a comment on the PR that broke it, which is harder to tell apart from review noise.
