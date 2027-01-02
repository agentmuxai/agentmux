# Spec: a release that reaches every channel by itself, and says when one is behind

**Status:** active — approved 2026-12-03 with the decisions of section 4 (task #49125; the build is #49126); item 1 is the first pull request. **Owner:** Rafe@narko. **Date:** 2026-12-03.
**Audit behind it:** kept privately. This public spec states only what the build guarantees and how it is tested.

## 1. The requirement

A release is made by one act: the release commit lands on main and its tag is made. After that, with no person acting:

1. The GitHub Release holds the signed files and the signed manifest, and nothing else.
2. Every other channel is moved to the same version: the in-app update, the install scripts and download pages, the Linux package repositories, the container image, the Homebrew cask, the documentation's version and download links.
3. A channel that is switched off on purpose (the Microsoft Store, WinGet) says so in the release's summary; one that is behind without being switched off is a failure that names it.
4. Every publishing step can be run again, alone, for a published tag, and does nothing when the channel is already at that version.
5. A step that failed for a known infrastructure reason is tried again by rule; any other failure stays red and is named.
6. Signing steps each run in a job of their own, behind a gated environment, with no long-lived secret; the build jobs hold no credential.

Not in scope: what the app does; the Store and WinGet submissions themselves (they are off until the app move and the first submission), only their place in the ledger.

## 2. What changes, in the order to build it

Each item is one small PR with its own tests, and each is useful without the next.

1. **The channel ledger** (`scripts/release-channels.mjs`, a job `channels` at the end of the release, and a scheduled workflow `release-watch.yml`). For the latest release it asks each channel which version it serves, using that channel's public address, and prints one line per channel: `ok`, `behind (serves X, release is Y)`, `off (switched off by <variable>)`, or `unreachable`. The release run's last job fails when a channel that is on is behind after a bounded wait (a channel gets 30 minutes to catch up, polling). The scheduled run does the same every 30 minutes, opens no issue, and sends one message to the release's owner the first time a channel is seen behind for longer than its bound, and one when it recovers. Channels and what proves each:
   - GitHub Release: the release and its manifest exist, and every file's digest is the manifest's.
   - Updater: the manifest the app fetches is the release's (same bytes as the release asset).
   - Install scripts and download pages: the page's published version and each download link's target.
   - Linux repositories: the package index lists the version.
   - Container image: the tag resolves to the digest in the manifest.
   - Homebrew: the cask on the tap's main names the version and the manifest's digest.
   - Documentation: the site's stated version (see item 5).
2. **Homebrew follows the release.** The release's publishing job asks the tap's bump to run as soon as the release is public, instead of waiting for the tap's schedule, which GitHub starts every 6 to 12 hours. The tap's schedule stays as the backstop. The pull request it opens is the same one as today: the cask rendered from the signed manifest. When the checks that prove it is exactly what the signed release renders pass, it merges without a person (D1); otherwise it waits for one. **Decision for the operator (section 4, D1).**
3. **A republish workflow** (`release-channels.yml`, dispatched from main with a published tag and a channel). It verifies the tag's signed manifest first, then runs only that channel's publish step. Each channel's step is idempotent (the publish job already is: a published release with the same files is accepted, a different one stops). It is what the ledger's "behind" message tells the owner to run.
4. **Retry by rule.** A job whose failure log matches an allow-list of known infrastructure messages (the disk image tool's "Resource busy" and "temporarily unavailable", a registry's rate limit, a runner that lost its connection) is re-run once, failed jobs only, by the release watcher; a second failure, or any message not on the list, stays red and is reported with the matching line. The list lives in the repository next to its test.
5. **Documentation follows the release** the same way as the tap: the documentation repository's deploy is dispatched by the release for the version change only (the page that states the version and the downloads), on top of the on-demand deploy it has today, so a release no longer waits for someone to deploy the docs. **Decision D2.**
6. **A named owner and a rule for every scheduled workflow.** A comment line `# owner: <seat>` in each scheduled workflow, a test that fails a scheduled workflow without one, and a rule for a red scheduled workflow: two failed scheduled runs with no success since, or three runs in a row without one (a cancelled run counts), put it in one standing issue (`red-watch.yml`, `scripts/red-watch.mjs`) that names the workflow and its owner, and the issue closes by itself when they pass. A workflow cannot file a task in the queue, so the standing issue is the same shape as the release watch. Today nobody owns a red nightly by default.
7. **The trust chain on one page.** The five statements of section 5, in the private repository with the test that enforces each named beside it; the public spec states them as guarantees and the tests as proof.
8. **A release-path rehearsal.** A `sign_test` dispatch on main exercises a platform's build and signing, but not the release's own collection of files and its manifest step, which is where v0.60.55 stopped (the unsigned intermediate was a package-named file; fixed in #8986). The rehearsal is a dispatch of the release's collection and manifest checks (no signing, no publishing) over the artifacts of a given successful build run, so a change to what a build uploads is proved against the collector before a release finds it.
9. **Housekeeping, no design:** remove the scratch workflows left in the landing repository, make the Dependabot update failures visible (they fail without a message to anyone).

## 3. What stays

The gate that only a release commit on main is built; the `suite` on the tagged commit; the main-only called workflows; the signed manifest and the check of the files against it; the draft-then-publish release that can be re-run; the macOS pieces (server, host, helpers) on three runners and its separate signing job; the Windows signing job; the broker for every cross-repository token; `release.yml` as a thin trigger with no logic.

## 4. Decisions for the operator

**Decided 2026-12-03:** D1 yes, D2 yes, D3 not yet, D4 later (after the app move), D5 yes. The text below is each decision as it was put.

- **D1. The Homebrew bump pull request merges without a person** when the checks that prove it is exactly what the signed release renders pass. *Recommend: yes.* The cask is byte-for-byte what main renders from the signed release, and the review that matters is the check of exactly that; a person approving the same diff adds a wait and no information. If no: the dispatch in item 2 still opens the pull request within a minute, and an agent approves it.
- **D2. The documentation follows every release** (a version-only deploy), instead of only on demand. *Recommend: yes,* with the existing "deploy deletes more than half the bucket" guard kept. Cost: one short deploy per release.
- **D3. A paid larger macOS runner** for the server build. *Recommend: not yet.* After the three-runner split the macOS leg is about the server build plus ten minutes: under 90 minutes on a typical runner. Take the larger runner only if the next releases' timings show the slow tail still costing a release more than a few hours; a hedged second server build (first to finish wins) is cheaper but needs a second grant of the same credential per run.
- **D4. Store and WinGet automation** after the app move: *no decision now;* the ledger shows them as `off` until their switches are on, and each gets its step when its first submission has merged.
- **D5. Automatic retry by rule** (item 4). *Recommend: yes,* limited to the allow-list and one retry.

## 5. The guarantees, and the tests that prove them

1. Only main's copy of a workflow file runs with a credential: a test reads every release workflow and fails when a job with an environment or an identity-token permission is not in a file called from main, or when a called workflow is referenced by anything but `@main`. (Exists in part: `workflow-main-only-gate.test.mjs`, `workflow-macos-signing-split.test.mjs`, `workflow-windows-signing.test.mjs`.)
2. Only a release commit on main is built, from the commit the run was created for: the gate's tests (`release-gate.test.mjs`).
3. No job that runs the built commit's code holds a credential, and the signing jobs run only their own revision's scripts: the macOS and Windows signing tests above.
4. Every published file is covered by the signed manifest and checked against it before it goes out: `release-manifest` tests and the publish job's check.
5. No release is published twice differently: the publish job's state check (a test for its three cases: new, draft, published with the same files, published with different files).
6. **New:** every channel has a ledger probe and a republish step: a test fails when a channel named in the release workflow has neither.
7. **New:** every scheduled workflow names its owner (item 6).
8. **New:** a value a job makes itself and puts in its environment is masked first (`workflow-secret-env-masked.test.mjs`, from #49124).

## 6. Per repository

- **agentmux:** items 1, 3, 4, 6, 7 (the release job, scripts, tests, the watcher).
- **homebrew-tap:** item 2 (the bump runs on a dispatch as well as its schedule; the rest is unchanged). Coordinate with Lazo; no change is made to the tap without them.
- **agentmux-docs:** item 5 (a dispatch trigger for the version-only deploy). **agentmux-landing:** a probe for the ledger; its release dispatch gets an acknowledgement, so a missed one is a red job instead of a stale site. Coordinate with the landing and docs seats.
- **agentmux-cloud:** nothing for the release; Klon's deploys stay as they are. **muxreview:** nothing changes there except as D1 decides.

## 7. How the work is cut

1. Ledger script and tests (read-only: it can ship first and runs on the next release).
2. Ledger job in the release and the scheduled watcher (with the one-message alert).
3. Republish workflow, channel by channel.
4. Homebrew dispatch (needs its credential path reviewed by AgentY, and D1).
5. Documentation dispatch (D2).
6. Retry by rule.
7. Owners and the nightly rule; housekeeping.

Each step ships as its own pull request with its own tests; nothing here changes how a release is signed.

Agent: Rafe@narko
