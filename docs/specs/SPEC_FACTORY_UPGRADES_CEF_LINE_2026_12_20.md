# Spec: the "Upgrades" factory, with CEF upgrades as its first line

**Status:** active, approved 2026-12-20. Shipped in PR #10876: the plan, saved in `docs/cef-build/upgrades-factory-plan.json`, and its test. The Factory is made and its watcher drone runs daily (section 6). Remains: the acceptance run, now on a newer patch of the pinned milestone, in Bump and build.
**Owner:** Factory and Drone module lead.
**Builds on:** `docs/cef-build/CEF_FORK_MAINTENANCE.md` (the upgrade practice: branch rules R1-R5, the 33-probe gate, the runbook §6, artifact checks §7, pinning §8), `docs/specs/SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md` (the Factory's plan, gates and tool), and the Factory tool's `create`, `change`, `staff`, `line`, `bottlenecks`, `gate_mark`, `gate_clear` and `watch` actions.

## 1. What this is, and what it is not

A real factory named **Upgrades**, built with the Factory as it exists, that carries every CEF upgrade from "upstream released something" to "merged into AgentMux and shipped in the next release". It is the first formal factory in daily use: the same pane, gates, seats and watchers a user gets, applied to a process we already run by hand and have already got wrong silently twice (`CEF_FORK_MAINTENANCE.md` §1).

It adds no engine. Where the Factory lacks something, §8 lists it as a separate wish, and the factory runs without it.

It never publishes a release. A release stays the operator's word, through the release seat. The factory's last station only notices that an upgrade rode a release.

## 2. How the Factory's model carries it

- **One upgrade is one task** on the Upgrades board, titled "CEF <version>" (for example "CEF 156.0.8078.149"). The task holds the notes; its PR links are the fork PRs and the AgentMux pin PR.
- **A station is a stage or a gate.** The board has at most 8 stages, each showing one or more of the Kanban's task sources, so a seven-station process cannot be seven stages. The stages carry where the work is; the gates (at most 12 per plan) carry what has been proven. A gate is attested by an agent with evidence (`gate_mark` passed or failed, evidence text, cleared by `gate_clear`), or computed by the Kanban (checks, review, merge queue).
- **Gates describe; they do not hold the merge.** The fleet's rules hold the merge: an approved PR with armed auto-merge merges, and a look check is a deadline of 2 hours after approval, not a gate. The factory makes that visible and raises it to its owner.
- **One upgrade at a time.** Two upgrades at once means two merges into one integration branch, which is how the forward-merge gap happened (§1.1 of the maintenance doc). The Bump and build stage has a limit of 1, enforced. A newer upstream release that arrives meanwhile becomes a note on the task in progress, and the owner decides at triage of the next one whether it supersedes (§4, Triage).

## 3. The stages

| Stage | Shows | Seat | Limit and age | What is in it |
|---|---|---|---|---|
| Watch | backlog | watcher (a drone, §6) | age 1 day | A release noticed upstream, filed as a task by the watcher. |
| Triage | research, spec approved | cef-owner | age 1 day | The owner decides patch-level or milestone and writes the decision on the task. |
| Bump and build | in progress | cef-owner | wip 1 (enforced), age 7 days | Fork branch, carry-set check, bindings, three platform builds, artifact checks, pin PR opened. |
| Needs a person | needs | cef-owner | age 1 day | A patch will not apply, a build failed for a reason the owner cannot clear, a decision is needed. A watcher tells the owner and the leader. |
| Review | review | reviewer | age 2 days | The pin PR: CI, smoke on each OS, look check, second check, muxreview, merge queue. |
| Merged | merged | none | none | The PR is in main. |
| Shipped | released | release | none | A release carrying it has been published, by the release seat on the operator's word. |

The Kanban's own sources decide where a task is; an agent does not move a card by hand. The seven stations of the first suggestion fold in: Watch is a stage, Bump and Build and Test are one stage with gates, Look check is gates in Review, PR merged and Shipped are stages.

## 4. Stations: owner, host, inputs, done, time cap

Hosts are named by role here; the build task maps each role to its machine. Builds never run on the operator's own machine, and CI does what CI can (the pin PR's checks).

| Station | Owner seat | Host role | Inputs | Done means | Cap |
|---|---|---|---|---|---|
| **Watch** | watcher drone | the app, daily | The pinned Chromium version (read from `scripts/cef-build/cef-runtime-pins.sh` on main), Chromium's stable release feed, upstream CEF's branch list, upstream cef-rs releases. | A task "CEF <version>" exists, once per version, with the three source links. | Noticed within 1 day of the release. |
| **Triage** | cef-owner | none | The task. Upstream release notes, the CEF branch, and the carry-set inventory (`CEF_FORK_MAINTENANCE.md` §3). | A decision on the task: *patch-level* (merge upstream into the integration branch for the current milestone) or *milestone* (the full runbook §6). Whether it supersedes an upgrade in progress. For a security release: the one line that says so. | 1 day (security releases: 4 hours). |
| **Bump** | cef-owner | a build host with the fork checked out | The decision; the fork's integration branch for the milestone; the cef-rs fork's default branch. | The integration branch has the upstream merge or port with every carry-set item; the fork PR is merged (R1-R5); bindings are bumped in the cef-rs fork. Gate `carry-set`: `scripts/cef-verify.sh --ref <branch>` printed 33 OK, with the commit SHA in the evidence. | 2 days. |
| **Build** | one build seat per platform | Windows, macOS and Linux build hosts (each its host's steward) | One fork commit (the platforms build from the same commit; `patch.cfg` is shared). | One gate per platform, `build-windows`, `build-macos`, `build-linux`: the runtime archive is published on the fork's releases, its tag, size and the commit are in the evidence, and the elapsed time. | 6 hours of build per platform, 3 days for the station. |
| **Artifact checks** | cef-owner | the build hosts | The three published archives. | Gate `artifact-checks`: the symbol probes (§7.2), the patch differential compile (§7.2b), the patcher sanity count (§7.1) and the platform functional checks (§7.3), with the output in the evidence. | 1 day. |
| **Pin PR** | cef-owner | the owner's clone | Three tags that match the leading Chromium milestone, and the Windows tag matching its own pin file. | One PR in the AgentMux repository moves all pins together (`cef-runtime-pins.sh` and `windows-runtime-pin.sh`) and bumps the binding crate; auto-merge is armed on open. The task goes to Review. | 1 day after artifact checks. |
| **CI** | computed | CI | The PR. | The `checks` gate: the repository's required checks pass, including the build workflows that download the pinned runtimes (a build check: CI runs no browser-pane smoke on any OS, which is why `smoke` is a gate). | the repository's own. |
| **Smoke** | smoke seat per OS | a build host per OS | The built AgentMux from the PR's head on each OS. | Gate `smoke`: on each OS a browser pane opens a page, plays a video, takes a right click, drags a frameless window and shows transparent chrome where the platform needs it (the §7.3 table), with a note per OS. Marked with `new_head` reset: a new commit voids it. | 1 day. |
| **Look check** | platform testers (macOS, Linux) | their hosts | The PR's head. | Gate `look-check`: pass or fail per platform with screenshots of anything wrong, through the standing look-check rule. A deadline, not a gate on the merge: 2 hours after approval; if none came, the PR merges and the unchecked platform is named in the PR and to the owner. `new_head` reset. | 2 hours after approval. |
| **Second check** | checker (a Claude agent of the owning seat) | any | The PR, when its author is not on a Claude model. | Gate `second-check`: the upgrade-path rule's check is in the PR (a testbed upgrade run from the current release, or a Claude review as a PR comment). When the author is a Claude model the owner marks it passed with the evidence "author on a Claude model: not needed". `new_head` reset. | 1 day; if no checker is free in a few hours, the owner tells the leader instead of merging without it. |
| **Review and merge** | muxreview, the merge queue | none | The PR. | The computed `review` and `merge-queue` gates. | the repository's own. |
| **Shipped** | release seat | none | The merge. | The task reaches the Shipped stage when the Kanban sees a release carrying the merge. The factory does nothing to cause it. | at the next release. |

The CEF and cef-rs forks are both public repositories and carry the same rules as the AgentMux repository for what may be written in them.

### 4.1 Who owns it today

Read from the repository history and the fork's pull requests, 2026-12-20; confirmed by the platform leader on 2026-12-20: the CEF seat is the owner of record for both forks, under the product leader.

- The AgentMux-side CEF seat today: the browser and CEF seat on the product leader's team, held by a Claude agent. Its pull requests are the recent fork PRs (the 156 merge on the fork, the Chromium 160 checkout and the dialog patches) and the browser-pane changes in the AgentMux repository.
- The previous holder of the fork work (the 154 and 156 merges, the bindings changes in the cef-rs fork, the hibernation API) is another Claude agent, now on the web side. It is the fallback for questions, not an owner.
- The cef-rs fork follows its upstream (`tauri-apps/cef-rs`, default branch `dev`), with our commits for the window drag, the autocomplete API, the discard API and the overlay clip rects. No one has owned it as its own seat; the CEF seat owns both.

## 5. Plan, seats and limits as the Factory takes them

- **Plan type:** the nearest built-in type (Software; the build task checks that a custom plan may carry it), name "Upgrades", created from a plan document (`Factory create` with `plan`), not from a built-in, because the stage seats and the gates differ. The document is saved in the repository with the build PR so the factory can be made again and reviewed.
- **Gates (11 of the 12 allowed):** `carry-set`, `build-windows`, `build-macos`, `build-linux`, `artifact-checks` (all after in progress, attested by agents, reset `none`); `smoke`, `look-check`, `second-check` (after review, attested by agents, reset `new_head`); `checks`, `review`, `merge-queue` (computed). The twelfth is kept free; a second line that needs more gets its own board (§7).
- **Seats:** `watcher`, `cef-owner`, `reviewer`, `release`, plus the per-platform `build-windows`, `build-macos`, `build-linux` and `smoke` seats, and `checker`. Staffing is the Factory's `staff` action on agents that already exist (never `staff: create`): the platform stewards, the platform testers, the CEF seat and the release seat. An agent that already has both a qualifier and an area is refused by `staff`; for those the stage's seat is matched on the agent's existing area text, and the build task checks each agent first.
- **Limits:** Bump and build wip 1, enforced; age limits as the table in §3, advisory.
- **Watchers:** the owner and the leader subscribe to `over_limit`, `age_limit`, `gate_failed` and `gate_waiting_over`, so a stalled build host, a failed gate or a look check past its deadline reaches a person without anyone polling.

## 6. The watcher

A Drone, using the existing blocks only: a daily schedule (14:00 UTC) and API calls for the pin file on `main`, the newest Chromium Extended Stable patch on the pinned milestone, and the newest Extended Stable release. When the pin file does not name the newest patch, a Once step and a Task block file "CEF <version>" on the Upgrades board with the source links; a new Extended Stable milestone files one "CEF milestone <n>". It never runs a build, never changes a repository, and sends nothing but the task, with one exception: a feed that cannot be read sends the module lead a message, so it is never a silent "nothing new".

It differs from the first draft of this section in three ways:

- **Once per version** comes from the Once step and the Task block's dedupe key (both keyed on the version), not from a query for an open task of the same title.
- **Only the Chromium Extended Stable feed is compared**, not every stable release: CEF does not branch for each one. The CEF builds index and the cef-rs releases are links in the task for Triage to read: the CEF index is larger than the API block's answer limit.
- **An unreadable feed sends a message** rather than failing the run: the engine has no step that fails on purpose.

**Moving a card along.** Every card goes through Triage, then on to Bump and build as the same card: `advance` takes it from Watch into Triage and from Triage into Bump and build, whatever kind it was filed with. A stage with a seat is taken by an agent of that seat.

## 7. What the pane shows

Today's Factory pane answers three of the four questions, and the fourth needs a note-taking habit rather than a new feature:

- **Where an upgrade is:** the line view (`line`): the stage it sits in, the gates it has passed, is waiting at or has failed, and who holds it.
- **What failed and why:** a failed gate shows its evidence text; Needs a person holds the task with the owner's note; the factory's watchers tell the owner and the leader.
- **How long each station took:** the age in each stage, and, for each gate, the mark's time. The mark evidence for builds and checks states start and finish times, so durations are readable and exact without a feature.
- **The history of upgrades:** the board's finished tasks, one per upgrade, each with its marks and notes. The factory ledger records changes to the factory itself (a limit changed, a gate added), not upgrades.

**Later lines on the same pattern** (the Rust toolchain, Node, the other pinned dependencies): the stage structure (Watch, Triage, Bump and build, Needs a person, Review, Merged, Shipped) is generic and only the gates are CEF-specific. A new line is a new board made from this board's exported plan (`export`) with its own gates set by a `change` patch, named for the dependency. Designed for, not built; the build task only checks that the plan exports and imports cleanly.

## 8. Gaps, as wishes (none is needed to start)

1. A per-station duration column in the pane (computed from stage entry times and mark times).
2. A template for "an upstream release becomes a task" so the watcher is a saved template, not a hand-built Drone.
3. A CI browser-pane smoke. CI on main runs no browser-pane smoke on any OS (the only browser line in the PR workflow is a build check), so the `smoke` gate is the only functional check of a CEF upgrade on macOS and Linux. An automated smoke is a follow-up, not part of this build.

## 9. Acceptance (the build task)

1. The factory exists as described: `Factory line` shows 7 stages and 11 gates, every seat staffed, the limits and watchers in place.
2. The watcher runs once and files nothing while the pin is current, and files exactly one task when the pin is made stale in a test copy.
3. **The run on the next real CEF release** (the next Chromium point release of the milestone in use, or the next milestone) goes through the stations end to end, with the marks, the PR and the merge. The report gives each station's time, each stall, and what the factory showed or failed to show. The release itself is not part of the acceptance: it stays the operator's word.

## 10. Decisions to take before the build

- The CEF seat is the owner of record for both forks (§4.1).
- The build seats are the platform stewards; the smoke seats are the same agents; the look-check seats are the platform testers.
- A Chromium security release supersedes an upgrade in progress at the owner's call; a milestone does not.
- The twelfth gate stays free.
