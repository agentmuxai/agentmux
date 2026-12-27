# SPEC: skip the build on documentation-only PRs, safely

**Date:** 2026-09-21
**Status:** implemented — #3491 ([`scripts/ci-classify-changes.mjs`](../../scripts/ci-classify-changes.mjs) + its unit
tests, and the `changes` job in [`.github/workflows/ci-pr.yml`](../../.github/workflows/ci-pr.yml)). **Corrected
2026-09-22 (#3507):** #3491 shipped with a real regression this spec did not
anticipate — see the erratum in §1 and §5's now-outdated "No `ci-gate`
aggregate job" bullet. Original text preserved below; corrections are called
out inline rather than silently edited.
**Trigger:** Repo owner: *"can builds be conditional on files? if the PR only
has md files, it should require no builds."*
**Builds on:** `SPEC_CI_CHECK_PLACEMENT_PROTOCOL_2026_09_21.md` (what belongs
on a PR versus the nightly). This spec is orthogonal: that one decides *which*
checks exist, this one decides *when* they need to run at all.

---

## 1. The mechanism, and the trap next to it

GitHub has two ways to not run a check, and they behave oppositely:

| How | What the check reports | Effect on a required check |
|---|---|---|
| Workflow-level `paths:` / `paths-ignore:` / `[skip ci]` | **nothing — stays Pending** | **PR blocked forever** |
| Job-level `if:` conditional | **skipped** | **counts as passing** |

GitHub's own documentation is explicit on both halves: successful check
statuses are *success, skipped, and neutral*, and — directly — *"you should
not use path or branch filtering to skip workflow runs if the workflow is
required to pass before merging."*

This matters here specifically: `ci-pr.yml`'s header records that
`"check --tests + test (windows-latest)"` and `"vitest"` are intended as
required status checks, and that job names are frozen so the branch-protection
rule keeps matching them.

> **Erratum, 2026-09-22 (#3506, fixed by #3507):** this paragraph missed a
> case, and the miss reached production. `"frozen job names"` does not help a
> MATRIX job: when a matrix job is skipped by a job-level `if:`, GitHub
> reports one check under the job's **unexpanded** name (`"check --tests +
> test (${{ matrix.os }})"`, the literal template string) — never the
> **expanded** per-leg name (`"check --tests + test (windows-latest)"`) that
> branch protection was actually pinned to, which only exists once the job
> runs. A docs-only PR that skips `rust` therefore never produces the
> expanded context, and is permanently `BLOCKED` regardless of review or
> re-runs — live example #3505, the first genuinely docs-only PR after #3491
> shipped. §5's "No `ci-gate` aggregate job" bullet below is corrected to
> match: that aggregate now exists (`ci-required` in `ci-pr.yml`), branch
> protection points at it instead of the matrix leg, and this exact class of
> bug can no longer recur regardless of what jobs get renamed or added later.

**Therefore: job-level `if:` only. The workflow-level `paths:` key is banned in
`ci-pr.yml`,** and this spec exists partly to make that a written rule rather
than folklore.

Consequence worth stating: because skipped counts as passing, **the skip
decision is itself safety-critical**. A wrong answer does not fail loudly — it
produces a green check on code nobody compiled. Everything in §2 follows from
that.

## 2. Safety rules

### R1 — "ALL files are docs", never "ANY file is a doc"

The question is *"is every changed file documentation?"*, not *"did any
documentation change?"* Most off-the-shelf path filters answer the second.
A PR touching `README.md` **and** `agentmux-srv/src/lib.rs` must run
everything; a filter answering "any" would say "docs changed → skip".

### R2 — Default to running

Any uncertainty — API error, empty file list, an unrecognised path, a
pagination failure — resolves to **run the build**. The failure mode of this
system must be a wasted six minutes, never an untested merge.

### R3 — CI configuration is never documentation

A change under [`.github/`](../../.github), [`scripts/`](../../scripts), [`tools/`](../../tools), or the Taskfile must run
everything. Otherwise a PR editing the test configuration could skip the very
tests it edits. This is the single most dangerous misclassification available,
because it is self-concealing.

### R4 — Only pull requests are eligible

`ci-pr.yml` also runs on `push: branches: [main]`. Post-merge runs always do
the full job: that is the last line of defence before a release, the volume is
low, and it removes any dependency on diffing against the right base.

### R5 — A failed classifier must not become a silent skip

The rules above assume the `changes` job produces an answer. If it *fails*
— runner death, API outage, a bad edit to the script — its dependents are
skipped by default, and skipped counts as passing. The failure mode of the
safety mechanism would be the exact outcome it exists to prevent.

Two inversions in the `if:` close this, and both are load-bearing:

```yaml
if: ${{ !cancelled() && needs.changes.outputs.rust != 'false' }}
```

- **`!= 'false'`, not `== 'true'`.** When `changes` fails or is skipped its
  outputs are the empty string. Empty is not `'false'`, so the build runs.
  Only an explicit, successfully-computed `false` skips anything.
- **`!cancelled()`, not the default implicit `success()`.** Without a status
  function, GitHub skips a dependent job whenever its `needs:` failed — so
  the `if:` would never be consulted at all. `!cancelled()` lets the job
  evaluate after a failed `changes` while still respecting a real
  cancellation.

Written the obvious way (`== 'true'`, no status function), a broken
classifier would skip the build and report the PR green. The `changes` job
additionally never exits non-zero: every internal failure path writes
"run everything" itself, so this is a second line of defence, not the first.

### R6 — The decision is code, and it is tested

The classification lives in [`scripts/ci-classify-changes.mjs`](../../scripts/ci-classify-changes.mjs) with unit tests,
not in a YAML expression. YAML conditionals cannot be tested, and R1–R3 are
exactly the kind of logic that is wrong in ways nobody notices — the whole
point is that a wrong answer is invisible. A reviewer can read the tests.

### R7 — A PR that only moves the release version needs no build (added 2026-10-08)

A release PR ([`scripts/release.sh`](../../scripts/release.sh), `task release:patch`) bumps the version
in `Cargo.toml`, `Cargo.lock`, `package.json` and `package-lock.json`, adds
`VERSION_HISTORY.md` lines and deletes the consumed changesets. The manifests
are code by path, so it ran the full Rust, frontend and specs-index jobs, plus
the srv image build (about 35 runner-minutes, 14 minutes wall clock for
#4462) to re-test code nothing changed; the post-merge release build compiles
and packages everything anyway.

`classifyPullFiles` reads the PR files API's entries **with their diffs** and
calls a PR version-only only when all of these hold:

- every file is documentation (R1's list) or one of those four manifests at
  the repo root (a crate's own `Cargo.toml` is code);
- `package.json` is among them, and every manifest has a diff (the API omits
  one for a huge or binary file);
- every added or removed manifest line is a version line;
- every removed version is one value A, every added one is one value B, A ≠ B,
  as many added as removed;
- A and B are valid semantic versions (`X.Y.Z`, optional `-pre` and `+build`).
  A value Cargo or npm would reject can still agree across the files, which is
  all the release consistency check verifies, so it builds.

A dependency bump fails the last two (its own version pair, a lockfile
checksum or dependency line), so a "release" PR that also changes a
dependency runs everything, and so does a Dependabot lockfile PR. Malformed or
missing input still runs everything (R2). A version-only PR sets
`rust`, `frontend_build` and `docs_index` false and `version_only` true; the
`docs` job and the other quick gates still run, as does the release consistency
check.

`frontend` stays true, so the vitest job (the type check, the generated-file
checks and the tests) runs: a test can depend on the version number, for
instance by using a literal that the release turns into the running version.
While it was false such a test failed first in the merge queue, which runs
vitest for a release, and the release PR fell out after it was approved. The
demo job stays out of a version-only PR; its tests run in the vitest shards.
The Rust tests have the same gap and keep it: the PR skips the `rust` job, the
queue builds the tests and runs only those that read the source tree, and the
rest first run with the new number on the push to main. `srv-image.yml`'s build is skipped the same way (it isn't a required
check). The decision is proven from the diff, never from a path, branch name
or title.

### R8 — A PR that only touches the frontend needs no Rust leg (added 2026-11-12)

A PR whose changed files are all documentation or under `frontend/` used to run every Rust leg (the Ubuntu
`cargo nextest`, the Windows check and nextest build, the macOS check), 13 to 20 minutes of wall clock, and was
exposed to their stalls: on 2026-11-12 a frontend-only PR waited on an Ubuntu nextest step that stalled twice to the
job limit.

`classifyChanges` now sets `rust` false and `frontend` true when every non-documentation file is under `frontend/` and
is not one the Rust side reads. Those are listed in `RUST_READS_FRONTEND` (`scripts/ci-classify-changes.mjs`): the
ts-rs output and schemas under `frontend/types/rpc/`, the key table cef includes at build time, the manifest and the
widget singleton file srv tests read, and the layout vectors another srv test reads. A test scans the crates for every
path of `frontend/` they name (an `include_str!`, a join on the manifest directory, ts-rs's `export_to`) and fails when
one is not listed, so a new read cannot slip past; a file outside `frontend/` (a manifest, a script, a workflow)
runs everything. A renamed file counts under both names (the API's `previous_filename`), so moving a listed file to a
plain frontend path still runs the Rust legs.

What the skipped Rust job used to check for these files is not lost: the RPC codegen hygiene check (pure node over the
committed generated types and `frontend/app`) moved into the frontend job, which every non-documentation PR runs; the
bindings gate, the ts-rs warnings check and the tests only read what the list above sends to the Rust legs. A skipped
job counts as passed for `CI required` (R5's aggregate), as for a documentation-only PR. The merge queue applies the
same rule to each entry's own diff against the entry ahead of it (`classifyQueueEntry`, `ci-classify-changes.mjs
--queue`; `SPEC_CI_MERGE_QUEUE_AND_FAST_GATES_2026_10_19.md` Phase 9) and takes only `rust` from it: an entry that
changes no Rust input has its base's Rust result, so the queue skips the Rust job for it and still runs the fast gates
and both frontend legs on the merged result. (Until 2026-11-24 the queue ran the Ubuntu Rust leg for every entry, as a
second chance for a path nobody listed; now the list and its test are the guard, and the push to main runs the suite.)

The nextest step itself no longer costs 40 silent minutes when a runner stalls: `scripts/ci-nextest-run.sh` keeps a
5-second resource trace in a file (uploaded when the step fails or is cancelled), kills the biggest process when memory
and swap are both nearly gone (the runner starves and cannot even stream its log), limits an attempt to 25 minutes (12
in the queue) and retries a stalled attempt once.

### R9 — The production frontend build runs on a PR unless only Rust files changed (added 2026-11-15)

No PR job built the frontend; only the release and nightly packaging did. `tsc` and vitest read past what only the
bundler rejects, so on 2026-11-15 a source file with a byte that is not UTF-8 passed every PR check and broke the
Linux packaging on main. The UTF-8 gate closes that one cause; this closes the class.

The frontend job's second leg now runs the build the packaging runs (`scripts/vite-build.sh --mode production`,
`VITE_PLATFORM=linux`) as a step after vitest. A step and not a job: the checkout and `npm ci` are already paid for
there, and that leg is the shorter of the two, so the lane takes no longer. The crates' licence list (`cargo
metadata`, in the notices plugin) is left out with `AGENTMUX_NOTICES_SKIP_RUST`, since that runner has neither the
toolchain nor the crates; a release build still fails without the list.

`classifyChanges` sets `frontend_build` false only when every non-documentation file is one of `BUILD_NEVER_READS`:
`crates/`, the Cargo manifests and lock file, the toolchain pin, `.cargo/` and the nextest config. Any other file
runs the build, whether or not a list names it (the frontend, the vite and ts configs, the scripts the vite config
imports, the npm manifests, `schema/`, `licenses/`, a workflow), and so does missing or malformed input (R2). A test
scans what the build bundles for a path that reaches into `crates/`. The merge queue and a push to main run it.

It needs no change to the branch protection. A failing step fails the frontend job, which `CI required` reads (R5's
aggregate). Where the step does not run it is skipped inside a job that reports as usual, so no check is left
pending.

### R12 — A documentation file a Rust test reads is not documentation-only (added 2026-11-24)

Two files under `docs/specs/` are inputs of Rust tests: the app API manifest (`app-api-manifest.json`, which three crates
check their routes against) and the redaction vectors (`fixtures/redaction-vectors.json`, shared with the frontend).
`docs/**` counts as documentation, so a change to only one of them set `rust` false: the Rust job was skipped on the pull
request and, since the merge queue applies the same rule to each entry's diff (`SPEC_CI_MERGE_QUEUE_AND_FAST_GATES_2026_10_19.md`
Phase 9), in the queue too; only the push to main would have run the tests that read them.

`RUST_READS_DOCS` (`scripts/ci-classify-changes.mjs`) lists them, and `isDocsOnlyPath` treats a listed file like a CI
file (R3): not documentation, so the Rust legs run, and with them the frontend legs (conservative: the classifier does
not know whether a frontend test also reads them). A test scans the crates for a file of `docs/` named within a few
lines of `CARGO_MANIFEST_DIR` or a `repo_root()` call and fails when one is not listed, as R8's test does for `frontend/`.

## 3. Design

```
┌──────────────┐   file list via gh api (no git history)
│   changes    │──────────────┐
└──────────────┘              │  outputs: rust, frontend, docs_only
         │                    ▼
         │        scripts/ci-classify-changes.mjs
         ▼
  rust job    if: !cancelled() && needs.changes.outputs.rust     != 'false'
  vitest job  if: !cancelled() && needs.changes.outputs.frontend != 'false'
  docs job    ALWAYS RUNS
```

Note the `if:` shape — `!= 'false'` and `!cancelled()`, per R5. `== 'true'`
is the natural way to write this and is unsafe.

**The `changes` job never diffs against a base.** It asks the API for the PR's
file list (`gh api repos/{owner}/{repo}/pulls/{n}/files --paginate`). This
sidesteps the `fetch-depth` class of bug entirely — the default shallow clone
has no parent commit to diff against, which is a common and quiet failure in
this pattern. It does take a checkout, but a `sparse-checkout` of the single
classifier file with no history, which costs nothing.

**The `docs` job always runs.** Its gates (doc status vocabulary, the lifecycle
ratchet, spec citations, link resolution) are precisely what a documentation
PR needs checked. Skipping them on a docs-only PR would invert the intent.

### Classification

`rust` is true when any changed file is **not** provably irrelevant to the Rust
build. Same for `frontend`. Concretely, a path is docs-only when it matches:

- `docs/**` — except that a doc change still runs the `docs` job, which always runs
- `**/*.md`, `**/*.mdx`
- `.changesets/**`
- `LICENSE`, `NOTICE`, `**/*.txt` under [`docs/`](..)

Everything else — including any path this list does not recognise — means run
(R2).

## 4. Expected effect

A documentation-only PR drops from ~15 min (the Windows leg, per
`REPORT_CI_PR_LANE_BUDGET_2026_09_21.md`) to the `changes` job plus the `docs`
job: **well under a minute**, with `rust` and `vitest` reporting *skipped*,
which branch protection accepts.

A PR touching any code is completely unaffected.

## 5. What this deliberately does not do

- **No dependency-graph awareness.** A path filter cannot follow imports. This
  design does not try: it only ever declares something docs-only, and
  documentation is not imported by Rust or TypeScript. The shared-code problem
  that breaks naive monorepo filters does not arise, because the only thing
  being skipped is "everything", on the basis of "nothing here is code".

  **This rests on one assumption, verified 2026-09-21: no build input reads a
  markdown file.** Checked directly — no `include_str!("*.md")` in any crate,
  and no `.md` import in the frontend. The residual risk is that someone later
  adds one (`#![doc = include_str!("../README.md")]` is the usual way it
  appears, and it makes a `.md` edit genuinely able to break the build). If
  that happens, a doc-only PR touching that file would skip a build it should
  have run. The cheap guard, if it ever seems warranted, is a grep gate in the
  `docs` job — deliberately not added now, since adding an untriggered gate
  for a hypothetical is its own cost.
- **No `ci-gate` aggregate job.** *(Corrected 2026-09-22 — this decision is
  no longer current; see the erratum in §1. Original reasoning preserved
  below for the record.)* The widely-recommended terminal aggregate
  (`needs:` everything, `if: always()`) would let branch protection point at a
  single context. It is a genuine improvement but requires repointing branch
  protection, which needs repository-admin access this change does not have.
  Noted as a follow-up, not silently skipped. Note also the trap if it is
  added later: an aggregate job that can itself be skipped always reports
  success, so it needs a level of indirection to be meaningful.

  **What actually shipped (#3507):** the "follow-up" arrived sooner than
  expected — as the fix for the exact `if:` correctly warns about above. This
  spec deferred the aggregate as a nice-to-have; the trigger for actually
  building it was `rust` being a matrix job, which made the deferred case a
  live production bug instead of a hypothetical one. `ci-required` in
  `ci-pr.yml` `needs: [changes, rust, frontend]`, runs unconditionally
  (`if: always()`), and avoids exactly the trap this bullet warned about: it
  does NOT rely on GitHub's default `needs`-success gating (which would fail
  it on any legitimately skipped leg) — [`scripts/ci-required-check.mjs`](../../scripts/ci-required-check.mjs)
  inspects each dependency's own `result` explicitly, treating `success`/
  `skipped` as passing and everything else (`failure`, `cancelled`, an
  unrecognized value) as failing closed. Branch protection was repointed at
  this one job in the same change.
- **No third-party action.** `dorny/paths-filter` is the usual choice and is
  fine, but it answers "ANY" (R1), needs SHA-pinning and extra permissions, and
  would put the safety-critical logic somewhere untestable. A dozen lines of
  `gh api` plus a tested script is less machinery and more verifiable.
