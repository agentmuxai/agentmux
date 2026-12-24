# Spec: Rehearse the real upgrade to the signed candidate before the release is published

**Status:** active (slice 1, Linux Headless: PR #10790; slice 2, Windows Headless: PR #10808; slice 3, macOS Headless: PR #10831; follows the release skill's step 6a)
**Date:** 2026-12-19. Repository: agentmux. Workflow: `release-core.yml`.
**Related:** `SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md` (the apply and its rollback), `SPEC_ROBUST_CI_AND_RELEASE_2026_12_03.md`
(item 8, the release rehearsal), `SPEC_UPGRADE_FLOOR_IN_SIGNED_MANIFEST_2026_11_20.md`, `scripts/headless-upgrade-harness/`,
`scripts/test-release/`, `.github/workflows/release-rehearsal.yml`, `.github/workflows/headless-upgrade-check.yml`.

## 0. Why

An installed AgentMux, and `agentmux update` on a Headless install, upgrades only to the **latest published** release, reading
GitHub's `releases/latest`. `release-core.yml`'s `publish` job uploads every file as a draft and publishes in one step, and a
published release cannot be changed (its files and tag are fixed). So the upgrade from the previous release to a release can today
be tried for real only **after** every installed updater can see it. A Headless install applies a published release by itself
about 30 minutes after it has downloaded it, so a candidate that cannot upgrade reaches machines before anyone has seen the
failure. The post-publish checks (the Headless and Linux package harnesses, and the testbed upgrade of step 6a) report; they cannot
prevent.

Goal: **a rehearsal of the real upgrade, from the previous release to the real signed candidate, that runs before the release is
published and stops the publish when it fails.**

## 1. What the rehearsal must prove

The pass line is the one of step 6a: the new version is running, App health is clean, every agent is back, and no failure marker
was left. For the pre-publish run on a clean install, that is:

1. the **previous release's own, unmodified program** finds the candidate as the latest release (the check and its parse);
2. it **verifies the candidate's signed manifest** with the keys it carries (a candidate signed by a key an older program does not
   trust, or a manifest it cannot read, fails here, and only here);
3. it downloads and **verifies every file it uses** against that manifest, and refuses a changed one;
4. it stages, hands over to the helper, **starts the candidate** and the candidate answers as the new version;
5. when the candidate does not answer, **the helper rolls back** and the old version answers again (the rollback is the safety, so
   it is exercised against the real package too, not only against test builds);
6. the result record says `ok`, the previous version is recorded, and no failure marker remains.

Two properties of the way it is done matter as much as the list:

- **The code under test is the code users run.** The previous release's published program, and the candidate's real signed files,
  not test builds and not a build with a different update source.
- **Nothing is visible to anyone else.** No second release, prerelease or tag appears, no updater outside the job can see the
  candidate, and the candidate is not served from anywhere a person can reach.

## 2. Constraints from today's code

- A release build reads one place only: `crates/srv-core/src/backend/update/release_urls.rs` is GitHub's addresses, and a test
  asserts a release build contains no other. The `test-release-source` feature that moves them is refused by the release gate
  (`compile_error!` in `crates/common/src/lib.rs`), and it also swaps the trusted key for a throwaway one, so a test build cannot
  rehearse the real signed candidate.
- The updater reads `releases/latest`; a draft or a prerelease is never offered (`check.rs`). A draft's files are not readable
  without a credential.
- The candidate's signed files exist before publish: `sign-release` makes the manifest and the signatures, and `publish` collects
  every file into `dist-flat/` (with `scripts/release-flatten.sh`, which `release-rehearsal.yml` already runs over a run's artifacts).
- The system's trust store decides what an HTTPS client accepts on Linux, macOS and Windows (the server reads the platform
  certificates once at start; `SSL_CERT_FILE` is honoured on Linux).

## 3. Options

| # | Option | Rehearses the real client | Visible outside | Changes shipped code | Cost / risk |
|---|---|---|---|---|---|
| A | **Look-alike source in the job:** the previous release's real program runs in a throwaway container or runner where the hosts it reads (`api.github.com`, `github.com`, `raw.githubusercontent.com`) resolve to a local server holding the candidate's real signed files, and the job's own trust store trusts a throwaway CA for them | **Yes**, every step, unmodified | No | **No** | A new job and a small server mode; needs root in the job (containers and hosted runners have it); a trust-store step per platform |
| B | **Publish as a prerelease, rehearse, then promote** to the latest | Partly: the updater never offers a prerelease, so the rehearsal needs a pin to a named tag that the shipped program does not have | **Yes**, a public prerelease page and files | Yes (a pin in shipped code) | Not available: immutable releases are on for this repository, so a published release, a prerelease included, is locked (tag and files), and whether the prerelease flag can still change is unverified |
| C | **A candidate source in the shipped program** (an environment variable or setting that names another release source) | Yes | No | **Yes**, in every build | Rejected: an update source that can be moved in a signed build is the first thing an attacker with a user's environment would use, even with signatures checked (it enables a freeze or a replay of an old signed release) |
| D | **An environment approval on `publish`** that waits for a person to run the testbed upgrade | Yes, on real hosts, after the fact | No | No | Still needs a way for a test install to see the candidate (A, B or C); a human gate on every release; slow |
| E | **Stay post-publish and retract:** report after publish; delete the release if it fails | Yes | Yes, until retracted | No | Does not prevent: Headless installs may already have downloaded it; a retraction is not guaranteed once published |

**Recommendation: A.** It is the only option that runs the real client against the real signed candidate with no change to shipped
code and nothing visible. It keeps the post-publish checks and the testbed step (what a runner cannot show). B is not a fallback: with immutable releases on,
a prerelease cannot be corrected, so a platform that A cannot rehearse is covered by the testbed step after publish.

## 4. Design (option A)

### 4.1 Where it sits

A new job `upgrade-rehearsal` in `release-core.yml`, **after `sign-release` and before `publish`**. The signed manifest exists only
after `sign-release`, so the job cannot overlap the builds; it runs serially, with `timeout-minutes: 30` and a target under 20
(release runs take 3 to 4.3 hours, so this is about 12% at the limit).

- **Its condition:** it runs only after a *successful* `sign-release`. `sign-release` itself runs only when
  `vars.RELEASE_SIGNING_ENABLED == 'true'` and `publish` accepts it as `success` or `skipped`; the new job must not let a skipped
  gate slip through. `publish` therefore requires
  `needs.upgrade-rehearsal.result == 'success' || (needs.sign-release.result == 'skipped' && needs.upgrade-rehearsal.result == 'skipped')`
  (no signing means nothing to rehearse, and the job is skipped with it), plus the digest check below. `skipped` for any other reason
  stops `publish`.
- **Its permissions:** `contents: read` only. No `environment: release-signing`, no `id-token`, no secret: the signing role must not
  be reachable from it. It uploads nothing.

### 4.2 The same bytes

The job collects the candidate exactly as `publish` does (it downloads the same `release-artifacts`, runs `release-flatten.sh` into
`dist-flat/`, and verifies the manifest with `release-manifest.mjs verify` against `update-keys.json`), writes
the SHA-256 of every file to its summary and to a job output, and **`publish` compares the rehearsed list with the digests of the
very `dist-flat/` it uploads from** (the one it flattened itself, not a second collection made for the check) and stops if they differ. The rehearsal therefore proves the files that are uploaded, not a look-alike set.

### 4.3 The look-alike source

- `scripts/test-release/serve.mjs` already serves the three read paths (latest answer, tag page and download, raw floor file) under
  a path prefix for test builds. A **host-named mode** serves the same answers for the real host names, from `dist-flat/`: the latest
  release is the candidate's tag, its asset list and digests come from the files, the downloads are the files. It answers
  everything the updater reads (`release_urls.rs`): the `releases/latest` API answer and its web page's redirect, the tag page, the
  downloads, and the candidate tag's `UPGRADE_FLOOR` file on `raw.githubusercontent.com`. The version it serves as latest must be
  newer than the previous package's, or the program under test will not treat it as an upgrade.
- The job gives the container or runner **only**: a hosts entry pointing those three names at the local server, and a CA made in the
  job and thrown away, added to that environment's trust store (Linux: the system bundle in the container; Windows and macOS runners:
  the machine store of the hosted runner; the program uses the platform's own verifier, so the system store is what to extend). The
  server's certificate is for those three names. The server answers on the job's own machine only, a disposable runner used for
  one job: on macOS it listens on all of that machine's addresses (an ordinary user can take port 443 there only on the wildcard
  address), which is no wider than the machine itself. Nothing here touches a person's machine or a testbed.
- The program under test is the **previous release's published package**, fetched from the real release by its tag and checked
  against that release's own signed manifest before it is used (the harness's `real` mode already does this for the post-publish
  run).

### 4.4 The cases

On a clean install of the previous release, started as the harness does today (a direct start, `agentmux update --yes`):

1. **Upgrade:** the previous release upgrades to the candidate; the section 1 pass line holds.
2. **Refusal of a changed file:** the same server serves the candidate with one downloaded file altered; the update is refused, the
   old version keeps answering, `current` has not moved and no half-unpacked folder remains. (This is the check that the rehearsal
   can fail: a rehearsal that always passes proves nothing.)
3. **Rollback:** the candidate's server program is replaced, in the staged copy only, by one that never answers; the helper rolls back
   to the previous version, which answers again, and the result says `rolled back`. This proves the rollback against the real
   package layout. It is the slow case (the helper waits several minutes), so it runs in parallel with case 1 on a second copy.

The candidate's real signed files are used in case 1 only; cases 2 and 3 alter a copy on the job's disk, never the files that are
later uploaded (section 4.2).

### 4.5 Platforms and slices

| Slice | What | Runner | Added minutes (serial, after `sign-release`) |
|---|---|---|---|
| 1 | Linux Headless package (user install, direct start) | `ubuntu-latest` container | aim under 20, cap 30 |
| 2 | Windows Headless package (the same Windows hand-off code the desktop uses, though not the desktop's own restart) | `windows-latest` (hosts file and machine trust store of the hosted runner) | similar |
| 3 | macOS Headless package, only when macOS changed | `macos-latest` | similar |
| not here | the desktop app's own restart, the installer paths, the service managers (`systemd --user`, `launchd`, the Windows service), a machine with agents and real state | the testbed step 6a, after publish | not on the critical path |

Slices 2 and 3 are separate PRs; each is worth shipping alone. The desktop paths stay a testbed step because a hosted runner has no
interactive desktop; the pre-publish rehearsal removes the **mechanics** failures (manifest, signature, download, package layout,
helper, rollback) that are common to all of them.

### 4.6 When there is nothing to rehearse

The job is `skipped` (and `publish` accepts that) only when the previous release is older than the first release whose updater the
harness supports (0.60.58, as the existing check decides) or no previous release exists. Any other outcome other than `success` stops
`publish`. A rehearsal that cannot start (a runner failure) is retried with `gh run rerun --failed`, as any job; the release is held until it
passes. Publishing without it, if ever wanted, is a **repository variable** (`vars.UPGRADE_REHEARSAL_SKIP == 'true'`) that only a repository
admin can set and that the core workflow reads from `main`, never a workflow input: `release.yml` is the tag's own copy and can pass
anything on a tag someone made, so an input would let whoever can push a tag skip the gate on a legitimate release commit. The core
records the variable's value in the run summary whenever it is set.

### 4.7 Reporting

A failure is an error annotation naming the case and the step, the harness log as a job artifact, and the job summary table (case,
pass or fail, the version pair, the digests). The release run's own summary links it. A pass writes the digest list the publish job
compares.

## 5. What it does not prove

- A real person's install: agents running, a large state, a desktop window. The testbed upgrade of step 6a (Windows desktop, Windows
  and macOS Headless on real hosts) stays after publish, and its result is still read before the release is called good.
- The service managers' own behaviour on a real host (section 4.5).
- A change to GitHub itself (a different redirect, a rate limit): the look-alike serves what the program expects today. The
  post-publish harness against the real GitHub stays, as the check that the look-alike and the real source still agree.

## 6. Security

- **No shipped-code change.** The release builds keep the hard-wired source and the single trusted key list; the test that asserts
  that stays.
- The throwaway CA is made inside the job, trusted only in that job's container or runner, never uploaded, and the job has no
  secret and no signing key. A job that could serve a different candidate than `publish` uploads is caught by the digest check
  (section 4.2).
- The rehearsal cannot publish and cannot reach the signing environment; `upgrade-rehearsal` is not in `sign-release`'s `needs`.
- The CA and hosts changes are made in the job's disposable environment only; on a self-hosted runner the job refuses to run (it
  checks that the runner is hosted).

## 7. Verification of the build (each point can fail)

- With the real previous release and the real candidate of a tag, case 1 passes and the summary lists the candidate's digests.
- A candidate whose manifest is signed by a key the previous program does not carry **fails case 1 at step 2** (the check that a
  key rotation or a new signature format will break old programs, found before the release).
- Case 2 refuses; if the refusal is removed from the server's side the case fails (shown once, deliberately).
- Case 3 rolls back; a package whose program starts passes case 1 and fails case 3's own assertion if the rollback is not performed.
- `publish` stops when the digest list differs by one byte, and when `upgrade-rehearsal` did not succeed.
- A pull request that changes the job, `scripts/test-release/` or the harness runs the same job against the latest two published
  releases (the existing harness workflow's own pattern), so the rehearsal is exercised before a release needs it.

## 8. Order of work

1. Slice 1 (Linux Headless): the host-named server mode, the job, the digest hand-off, the `publish` `needs` change, the two refusal
   cases, the PR-time run. The release workflow change gets a second review.
2. Slice 2 (Windows Headless; built in PR #10808), then slice 3 (macOS Headless; built in PR #10831. The macOS package is built in every release, so the job runs whenever the release is signed, in parallel with the others).
3. The release skill: step 6a notes that the mechanics are proved before publish, and the testbed step is for the desktop and
   service paths. (The skill owner updates it when slice 1 ships.)
4. A platform this cannot rehearse stays on the testbed step after publish (option B is not available: immutable releases).

## 9. Decisions to confirm

1. **Option A** as the design (recommended). There is no fallback of publishing a prerelease first: immutable releases are on.
2. **Linux first,** Windows and macOS Headless as follow-ups; the desktop paths remain the testbed step after publish.
3. **The gate may add up to 30 minutes** to the critical path of a release (it runs in parallel with the other pre-publish jobs where
   it can; it is on the critical path because `publish` waits for it).
4. **Publishing without the rehearsal** only by the admin-set repository variable `UPGRADE_REHEARSAL_SKIP`, read by the core from `main` and
   recorded in the run summary (section 4.6); never by a workflow input and never by default.
