# Competitive benchmark: a standing harness for memory and load time, AgentMux against other agent apps, on Windows, macOS and Linux

**Date:** 2026-12-07
**Status:** active — shipped: stage 1 (the result store, the statistics and the claim rule) in PR #9409, stage 2 (the products file with the terms gate, the profiles and the adapter contract) in PR #9413, stage 3 (the runner, the process-tree rule, memory sampling and the platform driver contract) in PR #9418, the Windows driver in PR #9422, the AgentMux adapter with the one-run self-check in PR #9430, and the self-check fixes in PR #9442. The self-check then passed on a clean Windows virtual machine, and then the memory runs that wait for the product's content, read the process list and memory in one call, and save pictures of the window at each step (PR #9444, after a warm launch showed content 95 s after its first window, unexplained). The mock model (the Anthropic, OpenAI chat and responses, and local-model protocols, with workload W1) followed in PR #9447. The macOS driver followed in PR #9448 (its Swift helper has not been compiled or run on a Mac yet; the first self-check there is its test). The report generator (tables per platform and kind, the claims the rule allows, the trend and the flags) followed in PR #9449, and the Linux driver (PSS from /proc, a Python window helper checked on a virtual X display) in PR #9506. The terminal launch mode for command-line products and the Claude Code adapter (run end to end against the mock model on Linux) followed in PR #9513. The Codex CLI adapter (run end to end against the mock model on Linux) followed in PR #9516. The Hermes Agent CLI adapter (run end to end against the mock model on Linux, from a pip install) followed in PR #9527. The Grok Build CLI adapter, built from its documentation and never run (its terms are unread, so the terms gate refuses every run), followed in PR #9530. Hermes Agent also ships as a desktop app (Electron over a gateway that outlives it), which is the like-for-like comparison with AgentMux's window. In review: the Hermes Desktop adapter, the campaign command that runs a window product's launches and memory passes from one command, a record of what the process tree held at each memory state, and on Windows an interactive marker that waits for the window to settle before it types (the second self-check showed the first change after typing was AgentMux's boot panel ticking, not an answer). Remaining, in order: a second self-check with the pictures on Windows (card sent) and a first one on macOS and on Linux, the other adapters (and with each the W2 tool-call turns and the mock wired into its sessions) and the monthly job. Nothing has been run against any other product. The scope is now desktop apps only (no command-line product is measured; the command-line adapters stay in the harness, unused), and the first Windows run is AgentMux against Hermes Desktop. The Emdash adapter (built from its source, not yet run) followed in PR #9672, together with the steady-memory settle and an echo proven by erasing the typed character (PR #9671). The Warp adapter (the Emdash and Warp adapters share one body) followed in PR #9681. The first run of both showed the Windows echo marker could still be fooled by a splash screen and by a shell that was still starting. An echo that must follow two keystrokes, with retries, and private bytes as the Windows memory number with the working set beside it followed in PR #9698 (numbers recorded before it used the working set and are not compared with later ones). The next run showed the echo marker is still not trustworthy (a looping splash bar can follow two keystrokes by chance, and live widgets move the time), and a product whose start screen has no input cannot have one at all. In review: the Windows driver keeps the working set it reads.
**Builds on:** the memory lab (`scripts/perf/memory-lab/`, `crates/procstats`), the lab rules in the workspace memory (a card per lab, a cap, one or two decisive runs), `REPORT_RENDERER_MEMORY_ROOT_CAUSES_2026_10_12.md`.

## 1. Requirement

Measure how much memory AgentMux uses and how long it takes to start, against the products people compare it with, on all three desktop platforms, and decide what, if anything, is published. The result must be a measurement a third party can repeat, with the method and scripts public, and with the claims limited to gaps larger than the spread.

**It is a standing benchmark, not a one-off:** it is meant to run about once a month, so it is built as a reusable and extensible harness (section 6.4): one adapter file per product, one driver per platform, versioned result data, a trend report, and an unattended monthly run under a standing card. Everything else in this spec is the content of that harness's first run; sections 4, 5 and 7 are its fixed method.

Two things shape the whole spec and are stated first:

1. **Two of the named products restrict benchmarking in their terms** (section 7). One cannot be measured or published without its written permission. That is a decision for the operator before any work starts on it.
2. **Most competitors cannot be driven by a scripted, model-free agent as ours can.** The memory lab runs a scripted stand-in for the agent CLI; the others need a real or a mock model endpoint (section 5), and some only by their own sign-in.

## 2. The field, and which comparisons are fair

Facts below are from each product's own pages and repositories as read on 2026-12-07; sources and the unread parts are in section 11. Versions are those current that day and are re-pinned when the campaign starts.

**Fair comparison rule.** The field is desktop apps only: AgentMux's window is compared with each product's own desktop app. Command-line agents are not measured (see 2.2). A cloud product is measured only on its local client and never on its service. A product with no desktop app is left out, and the report says so.

### 2.1 Desktop apps (compared with the AgentMux window)

| Product | What it is | Windows | macOS | Linux | Account and cost | Scripted or model-free? | Include |
|---|---|---|---|---|---|---|---|
| Emdash 1.2.16 | open-source (Apache-2.0) desktop app running agent CLIs in worktrees; installers 190 to 246 MB; probably Electron (not stated in its README) | native | native | native | none for the app; the CLI it runs brings its own | runs whatever CLI it hosts, so a mock endpoint works | **yes** |
| Nimbalyst 0.85.2 | open-source (MIT) Electron app; installers 475 to 650 MB | native | native | native | not established | not established | **yes** |
| Superset (renamed Paradev) 2.0.15 | open-source desktop app, parallel agents in worktrees; mac installer 253 MB | none | native | experimental | not established | a CLI and an MCP server exist; commands not read | **mac and Linux only** |
| Codex desktop app | OpenAI's app | native | native | preview | ChatGPT sign-in (a free plan exists) | cannot point at a mock endpoint as far as found | **yes, load and idle memory only** |
| Claude desktop, Code tab | Anthropic's app | native | native | beta | Claude account | same | **yes, load and idle memory only** |
| Grok Build desktop app 3.33 (the successor of the Cursor desktop app) | the Cursor app under its new name since 2026-11-30, with a rewritten "Agents window" that the vendor says loads faster and uses less memory (a claim this benchmark can test); probably still an Electron app (not confirmed from a page read) | native (x64 and ARM64) | native | native (x64 and ARM64; deb, rpm, AppImage) | sign-in; a free tier with limited agent requests | hosted models only; no bring-your-own key or local model found, so it cannot be pointed at a mock | **yes, load and idle memory only**; see 2.4 |
| Warp 2026.12.03 | Rust terminal app (open source, AGPL) with agents | native | native | native | free account (a free plan exists) | agent mode needs its login; not established | **yes**, as a terminal: its agent features measured only if a mock endpoint works |
| Hermes Agent desktop (Electron; version 1.0.0 released 2026-12-08) | desktop shell over the Hermes gateway (Windows: signed `.msixbundle`, x64 and ARM64); downloads 0.95 to 2.9 GB | native | native | native | none (local model) | local model, no key | **yes**; the gateway process stays running after the app quits and is counted |
| Factory desktop app | the Droids' desktop app | native (x64, ARM64) | native (Apple silicon, Intel) | native (x64, ARM64; script or deb) | free plan, bring-your-own inference | JSON-RPC and SDK exist | **only with written permission (section 7)** |

**Desktop apps re-checked on 2026-12-09, against each product's own pages:** every product in the table above ships a desktop app for the platforms shown (Codex: macOS, Windows, Linux; Claude desktop: Windows x64 and ARM64, also in the Microsoft Store, Linux in beta; Grok Build 3.33: all three; Factory: all three; Warp: all three; Emdash 1.2.17: all three; Hermes Desktop 1.0.0: Windows and macOS downloads, Linux as an AppImage). Conductor shows only a macOS app (no Windows or Linux mention on its pages) and stays out for its terms. The installer format and the framework are not stated on most pages; the campaign records them from the installed product.

### 2.2 Command-line agents: not measured

The scope is desktop apps only. A product that ships only a terminal client has no row, and the client of a product that also has a desktop app (Claude Code, the Codex CLI, the Hermes Agent CLI, the Grok Build `grok` client, Factory's Droid CLI, Gas Town) is not measured either. The adapters and the terminal launch mode that were built for them stay in the harness, unused, so a later command-line comparison would not start from nothing; no product in the products file points to them.

### 2.3 Left out, and why

- **Conductor.** Mac only. Its owner announced the cloud side's shutdown and that the local app receives no new models after early 2027, so a fresh install may not be possible; and its terms bar using its materials "for purposes of competitive analysis". Excluded unless it gives written permission.
- **Vibe Kanban.** Its repository says it is being sunset, and it is a browser UI, not an app.
- **Claude Squad and Gas Town.** Tmux command-line orchestrators: not desktop apps, so not measured.
- **Not checked for lack of time, to add later if wanted:** Zed's agent panel, Cline, Kilo Code, Amp, OpenCode's desktop app, Sculptor, T3 Code, cmux. A product is added by giving it a row in 2.1 or 2.2 with the same facts.

### 2.4 Grok Build, and what changed from Cursor

Grok Build is the successor of Cursor, not a separate competitor: Cursor is not a separate entry. As read on 2026-12-07, the cursor.com site carries the banner "Cursor is now Grok Build", its CLI documentation and its pricing page redirect to the Grok Build ones, and the press dates the rename to 2026-11-30 after the owner of xAI acquired Anysphere. What changed that matters for a benchmark:

- **The desktop app** keeps its download at the old address as version 3.33 for macOS (universal, Apple silicon, Intel), Windows (x64, ARM64; system or user installer) and Linux (deb, rpm, AppImage; x64, ARM64). Its agents window was rewritten and is in open beta; the vendor's own claim is faster loading and less memory, which makes it a direct test of a published claim.
- **The terminal client** is now `grok` (it replaced the `agent` / `cursor-agent` CLI). It is not measured: the scope is desktop apps.
- **Plans and prices** moved to the new owner's pricing (a free tier with limited agent requests, and paid tiers; third-party models are billed separately). Old Cursor plan prices were not found.
- **Terms:** the Cursor terms of service (updated 2026-09-03) were still the document on the old site and contain a benchmark clause (section 7). The new owner's terms and any end-user licence for Grok Build were not readable, and may supersede it.
- **Naming in the results:** one product, "Grok Build" (its desktop app). The history is noted once, in the product's entry, so a reader looking for Cursor finds it.

## 3. Rules that keep it fair

1. **Pre-registered.** The metrics (section 4), the workload (section 5), the exclusion rules (this section and section 7) and the claim rule (section 9) are fixed in this spec before the first run. A change after the first run is recorded as a change, with the reason.
2. **Our bias is disclosed.** AgentMux's own team writes the harness and knows how to make AgentMux look good. Mitigations: AgentMux is run from a production build with default settings (a `task package` portable, not a development build, whose Vite and dev-mode Solid inflate every number); it gets no tuning that a competitor does not get; every product is run by the same scripts; the scripts and raw data are published; a product's owners may reply and a correction is published.
3. **Each product's own recommended or default settings, with only three changes for all:** telemetry off, auto-update off, and the network held constant (section 5). Where a product has no switch, that is stated in the result.
4. **Versions pinned and recorded** (version, build, install date); all products measured inside one window of days; no product updates itself during it.
5. **No dev builds, no debug flags, no profilers attached** while measuring. The sampler reads what the operating system reports without privileges.
6. **A product we cannot measure fairly is left out and listed as left out with the reason**, not estimated.
7. **We report where we lose.** A table row is never dropped because it is unflattering.

## 4. The metrics

Each platform has its own table; numbers are never compared across platforms.

### 4.1 Load time

All times are wall-clock milliseconds on a monotonic clock, from the harness's launch call, measured **from outside the product**, so the product cannot choose what it counts. Product-internal markers (AgentMux's `[startup-perf]` timeline, for example) are kept as diagnostics and never go in a comparison table.

| Marker | Definition | How it is detected (outside) |
|---|---|---|
| T0 | the harness starts the product's launcher process | harness clock |
| T1, first window | the first visible top-level window of the product's process tree with a non-empty client area | Windows: window events or a 5 ms poll of the tree's windows; macOS: the window list; Linux: the X client list under a real X session (a Wayland session is a separate run) |
| T2, first content | the first frame in which the window shows something other than its splash or blank background | screen capture of the window at 60 frames a second or better, first frame whose pixels differ from the first frame by more than a set threshold |
| T3, interactive | the first typed character is echoed in the product's prompt or input. A window-product launch waits for the window to settle (nothing but a few cells changing for half a second), then types one marker character, erases it, types it again and erases it, and counts an echo only if the same cells change and go back each time (a splash that closes, a tooltip or a screen still loading does not); when the window does not follow, it settles again and retries. The marker time is the first moment the window settled, or the end of the last large change before the answered attempt, whichever is later. A product whose input is not focused or not visible therefore has no T3 rather than a wrong one | screen capture and a region test; for a TUI, the pseudo-terminal output instead |
| T4, agent ready | a prompt sent through the product's supported channel is accepted: for a CLI, its headless or protocol handshake (`initialize` for an ACP or app-server interface); for an app, the first prompt typed into the real input is accepted and a turn starts | per product, in the adapter table (section 6.3); every adapter is checked by hand against a screen recording once |

Three launch kinds, each reported separately:

- **First run:** a fresh profile on an image that never ran the product (setup, database creation, dependency installs happen here: the Hermes TUI installs its Node dependencies on first use, AgentMux creates its stores). Reported, but not the headline.
- **Cold:** the existing profile after a reboot or, on a virtual machine, a restored snapshot, so the operating system's file cache is empty. **Headline for load time.**
- **Warm:** the product quit cleanly 30 seconds ago, the cache is hot, a daemon that survives quitting is left as it is (and noted).

### 4.2 Memory

The **whole process tree the product starts**, including helpers, renderers, GPU and utility processes, the agent CLI processes it spawns, and any daemon it leaves behind (the Hermes gateway, AgentMux's server, a tmux server). A process belongs to the product if it descends from the launch, or started after T0 and runs from the product's install path, or is on a per-product list of known detached daemons recorded in the adapter table. A baseline process snapshot taken before T0 is subtracted so the tool's own processes and the operating system's are not counted.

| Platform | Headline number | Why | Also recorded |
|---|---|---|---|
| Windows | **private bytes** (committed private memory) summed over the tree | the system trims the working set of an idle process, so a working-set number falls the longer a product sits; private bytes do not, and shared DLLs are not counted twice | private working set (what Task Manager's Memory column shows) |
| macOS | **physical footprint** summed over the tree (what Activity Monitor's Memory column shows; includes compressed memory) | the number the system itself uses to judge an app | resident size |
| Linux | **proportional set size** (PSS, from `smaps_rollup`) summed over the tree | the only per-process number that splits shared pages fairly between the processes that share them | resident set size (RSS), anonymous memory |

The existing sampler (`crates/procstats`, `memtree`) reads private working set on Windows and physical footprint on macOS. On Linux it reads anonymous memory by design and deliberately not PSS (it is slow to read), so the benchmark adds a separate PSS reader that is used only here. The product's own claims, and the app's own 500 MB budget for its processes, are not used.

States, in the order they are run for one product on one host:

| State | Definition | Measured |
|---|---|---|
| S0 | launched, signed in where needed, no agent started, settled (at least 60 s and until the tree's memory is steady within 3% over 20 s, at most 240 s; the run notes say which) | median of 60 one-second samples |
| S1 | one agent session started and idle at its prompt, settled as S0 | same |
| S5 | five agent sessions idle (a product that has no multi-session view gets five instances of its window or CLI; that is stated) | same |
| SW | the five sessions all working the workload W1 (section 5) | the median and the peak over the working period |
| G | growth: the five sessions play the workload for **60 minutes** on a fixed schedule | the memory at the end of each 5-minute block, and the slope of a line through the block medians |

Each state is the median over its samples; every row also carries the spread over runs (section 6.2). Memory is read at one second intervals, which misses a process that starts and exits between samples; the tree membership rule counts what was seen at least once and reports a count of processes.

### 4.3 Optional, only if cheap

CPU seconds over S0 to SW (the memory lab already reports it per process group), idle CPU in S1 over 60 s, and installed size on disk. They go in the raw data; they go in a table only if the main metrics are in.

## 5. The workload

**Aim:** the same task, in the same repository, on the same model behaviour for every product, with no tokens spent and no network in the timing.

- **The repository.** One open-source repository of mid size at a fixed commit, cloned to the same path on each host before the campaign. Chosen when the campaign starts and published with the commit.
- **The model is replaced by a local mock.** A small local server that speaks the protocols the products use (the Anthropic messages API and the OpenAI responses and chat APIs, and a local-model endpoint) and replays recorded turns at a fixed pace. Products that accept a custom endpoint or a bring-your-own key point at it: Claude Code (`ANTHROPIC_BASE_URL`), Codex (custom provider and `--oss`), Grok Build CLI (custom model `base_url`), Droid (custom models), Hermes (a local model), and the agent CLIs inside Emdash, Nimbalyst, Superset and AgentMux. This takes the network, the provider's latency and the token bill out of the numbers.
- **What differs, and is said:** the products that cannot be pointed at a mock endpoint (the Codex and Claude desktop apps, the Grok Build desktop app, Warp's own agent) are measured on S0 and load time only, and on S1 only if a signed-in session is acceptable. Their rows are marked "load and idle only". No product is credited with a number it did not earn.
- **Two workloads.**
  - **W1 (required):** each of the five sessions receives the same prompt and streams a fixed reply of about 8,000 tokens in one minute, text only, no tool calls, five turns. It exercises streaming render and transcript growth and needs only the protocol adapter.
  - **W2 (where an adapter can be made):** a fixed ten-turn sequence in which the mock asks for tool calls (read a file, run a command, edit a file) with the tool names and argument shapes each product expects. Each product needs its own adapter, so W2 is added product by product and a row says whether it ran. AgentMux's existing generated conversation (`scripts/perf/memory-lab/lib/conversation.mjs`) is the model for it.
- **A real-model run is a separate, optional, small run** (section 8): one real task on the cheapest comparable model for the products that need it, to see whether the mock hides a difference. It is never mixed into the tables.
- **How "agent ready" is detected, per product,** goes in the adapter table: for each product, the exact channel, the exact string or message that means ready, the exact settings that turn telemetry and auto-update off, and the command that does it.

## 6. Method

### 6.1 Machines

One clean testbed host per platform; **never the operator's machine**. For each: a clean image (a virtual machine snapshot where the platform allows, so that every cold and first run starts from the same state), nothing else running, no other AgentMux or agents, the network blocked except what a product needs for sign-in, a fixed display size and scale, power-saving off, and the same resolution on the host for all products. Hardware, operating-system build and display are recorded and published. If two test hosts share one physical machine, they are not run at the same time. Each host's custodian is told in one message what, how long and which products, and says when; a run takes the screen and keyboard, so one run at a time per screen. Windows: a clean Windows 11. macOS: the Mac testbed (Apple silicon). Linux: the Linux testbed (check its free disk first), under a real X session.

### 6.2 Runs and repeats

The lab rules limit a lab to one or two decisive runs and a cap; a benchmark needs repeats for a median and a spread, so the plan is the least that gives both, and is a **series of small labs, one card each**, not one long one:

| Per product, per host | Runs | Machine time |
|---|---|---|
| install and pin (once; not timed) | 1 | 15 min |
| first run | 2 | 10 min |
| cold launch (snapshot restore each) | 5 | 15 min |
| warm launch | 10 | 10 min |
| memory states S0, S1, S5, SW | 3 passes | 40 min |
| growth G | 1 (a second only if the slope is ambiguous) | 70 min |

About 2.7 hours per product per host. With the field in section 2 (about 9 products on Windows, 8 on Linux, 7 on macOS, minus those left out and those measured on load and idle only) that is roughly 45 hours of machine time in all, 15 hours a host, in parallel. A card has a cap of 2 hours and a stop rule: **at the cap it stops and reports what it has**, a null or an inconclusive is a result. The default lab cap is 30 minutes, so each card asks AgentY for the longer cap in its own text; the growth runs are their own cards.

**Two profiles.** The table above is the **full profile**, run for the first campaign and every third month. The **monthly profile** drops the first-run launches and the 60-minute growth run (cold 5, warm 10, states S0, S1, S5 and SW once each): about 1.3 hours per product per host, so about 20 machine-hours a month across the field, 7 per host, in parallel. The growth run is a quarterly check, and is run at once for any product whose S5 or SW memory changed beyond the spread since last month.

A run is **valid** only if the product reached T4 and the process-tree and timing probes report no gaps; an invalid run is repeated once and then reported as invalid, never dropped silently.

### 6.3 What the harness is

A directory in the repository, `scripts/perf/competitive/`, in the same language and style as the memory lab (Node scripts, the Rust sampler where one exists). Its design is section 6.4. It reuses the memory lab's isolation habits (a private data folder per run, a private debug port) and its comparison margins as a starting point.

### 6.4 The standing harness

**Layout.**

```
scripts/perf/competitive/
  core/            launch clock, run state machine, validity checks, result writer, report generator (no product or OS names in it)
  platform/        windows.mjs  macos.mjs  linux.mjs   (one driver each, one interface)
  adapters/        agentmux.mjs  emdash.mjs  claude-code.mjs  ...   (one file per product)
  mock-model/      the local model server and its recorded turns (Anthropic, OpenAI and local-model protocols)
  config/          products.json  hosts.json  profiles.json
  schema/          run.schema.json  summary.schema.json
  tests/           unit tests with a fake adapter and a fake platform driver
```

**One product is one adapter** (a module with one default export, no change to `core/`). It implements:

| Method | What it does |
|---|---|
| `describe()` | id, display name, kind (`desktop` or `cli`), the platforms it runs on natively, whether it accepts a mock endpoint, whether it can be scripted |
| `locate()` / `install(version)` / `uninstall()` | find an existing install, or install the given version into a harness-owned location (never over a person's own install); remove it and its data |
| `version()` | the installed version, build and install path, read from the product itself |
| `settings()` | the files, flags and environment that turn telemetry and auto-update off and point it at the mock endpoint, written into the run's private profile |
| `launch(ctx)` | start the product with the run's private data folder; return its root process |
| `ready(ctx)` | the T4 detector: resolves when a prompt sent through the supported channel is accepted, with the evidence it saw |
| `processTree(ctx)` | the roots and the rule for belonging (descendants, install path, the list of detached daemons) |
| `session(ctx, n)` | start n agent sessions (or n instances, said so) and drive the workload turns |
| `stop(ctx)` | quit cleanly, then confirm the tree and its daemons are gone |

**A new product is a new adapter file plus one entry in `config/products.json`**, which holds: the adapter name, the pin policy (a fixed version, or "the latest at the run date", which is then recorded), the include level (`measure`, `load-and-idle-only`, `control`), the platforms, and a `terms` record: when the terms were last read, the source URLs, and a status of `allowed`, `allowed-with-conditions`, `restricted` or `unread`. **The harness refuses to run a product whose terms status is `restricted` or `unread`**, and refuses to publish one whose `publish` flag is not set by a person. A product's entry therefore cannot enter the campaign before its terms are read, which makes section 7 an enforced gate, not a note.

**One platform driver per OS, one interface** (`platform/*.mjs`): `spawnClocked`, `visibleWindows(tree)`, `captureFrames(window, fps)`, `typeKey`, `processSnapshot()` and `memory(tree, metric)` (the headline number of section 4.2 for that OS), `dropCaches()` or `restoreSnapshot()` (a cold start), `quiesce()` (the idle check before a run: no other AgentMux or agent process, load below a threshold for 60 seconds, otherwise the run is skipped and reported), `hardwareInfo()`. Adding a platform adds a driver.

**Versions pinned per run and recorded.** Each run starts by reading every product's version and writing it into the run's file; the harness's own commit and the hash of its config are recorded. A product that updated itself during the run makes the run invalid.

**Results are versioned data.** One JSON file per run, validated against `schema/run.schema.json` (a `schemaVersion`, the harness commit, the host: operating system and build, hardware, display and scale, the product, its version and install date, the profile, the run kind, the markers T0 to T4, every memory state with its samples, the process count, the validity and the reason). One `summary.json` per host and month is computed from the run files by the generator and never edited by hand. A schema change bumps `schemaVersion`, and the generator reads old versions, so a trend runs across a schema change.

```
results/<yyyy-mm>/<host-id>/<product>/<run-id>.json
results/<yyyy-mm>/<host-id>/summary.json
results/<yyyy-mm>/report.md      (generated)
```

**The report generator** (`core/report.mjs --month 2026-12 --baseline 2026-11`) writes: the tables of section 9 per platform; a **trend** column against last month (and against the same product's own history), for every metric; and **flags** where a change goes beyond the spread by the claim rule of section 9 (ranges do not overlap and the medians differ by 10% or more), in both directions, for every product. A flag on AgentMux's own row is an alarm: it is filed as a task for the owning seat with the two runs attached. A product whose version changed between the months is marked, so a jump is read with its cause.

**Unattended, monthly.** A scheduled job on the platform lead's side (the Schedule tool or a drone, on the testbed host) runs one platform's profile on the first working week of the month. Before it starts, it sends the host's custodian one message (what, how long, which products), as the testbed-host rule asks; the custodian can stop it. It stops itself at the card's cap (section 6.2): at the cap it writes what it has, marks the rest "not run" and reports. **The standing card:** the lab rules ask for a card per lab; for a monthly run the operator approves **one standing card once**, which states the question (has any product's memory or load time moved, and where do we stand), the decision it informs (what to fix in AgentMux and what, if anything, may be published), the hosts, the profile, the cap, the stop rule and the custodians' right to stop it. Each month's run is still a capped lab under that card, and a change of the card's content (a new product, a longer cap, a new host) needs approval again. The job reads its inputs only from the repository, so a month's run can be repeated from the commit and the config.

**Where it lives, and what can be published.**

| What | Where | Public? |
|---|---|---|
| Harness code, adapters (install and start commands, settings that turn telemetry off), schemas, tests, the method (this spec's sections 4 and 5), the mock model | `scripts/perf/competitive/` in the main repository | public: a published result needs its scripts public, and the code contains no product's private material |
| `products.json` terms records (status, dates, source URLs) | the same folder | public; it holds only the status, the dates and the URLs, never a quotation; the reading and quotations are section 7 of this spec, confirmed by a person before anything is published |
| Results: the run files, summaries and generated reports | a **private** repository (the company repository, in a `benchmarks/` folder, or a new private one: decision 11) | private. They name products whose terms are `unread`, `restricted` or not yet cleared, and contain the host's hardware |
| Screen recordings of cold runs | kept on the testbed host for 90 days; not in git | private |
| A published extract: the tables for the products cleared for publication, with the date, versions, hardware, method link and raw data for those products | generated by the report generator with `--publish`, which includes only products whose `publish` flag a person set | public, only on the operator's decision; the result report for a month goes to the operator first |

**Tests of the harness itself:** unit tests with a fake adapter and a fake platform driver (state machine, validity rules, the terms gate, the schema, the report's trend and flag rules on recorded data), run in the repository's normal CI; a one-run self-check on each host (AgentMux and one control product) that must pass before a month's first run.

## 7. Terms of use: what each product says about benchmarking

Read from each product's own legal pages on 2026-12-07 through a page reader, so each clause is a short quotation to be confirmed in a browser by a person before anything is published. **This is a research summary, not legal advice;** see decision 3.

| Product | What its terms say (short quotations) | Consequence |
|---|---|---|
| Factory | SaaS product terms (updated 2026-11-06): no right to "publish benchmarks or performance information about the Factory Technology"; the end-user licence (2026-04-29): the same for "the Product"; the individual terms (2026-07-14) bar use "for benchmarking or competitive analysis of the Service". All three also bar reverse engineering and building a competing product. | **Do not measure or publish without Factory's written permission.** The individual terms bar the use itself, so even a private run is outside them. |
| Grok Build (the successor of Cursor; desktop app and CLI) | **Cursor terms of service (updated 2026-09-03; the document still on the old site), section 1.5(vii):** no giving third parties "the results of any benchmark tests of the Service, unless you include all necessary information for others to replicate the tests". The new owner's current terms and any Grok Build licence could not be fetched (access refused), so **nothing current from them was read**; a third-party archive quotes an older enterprise clause of that owner that bars using tools to "benchmark any Services" (captured before its October 2026 version). The CLI itself is Apache-2.0 open source. | Publishing is allowed under the Cursor terms if the method is replicable, which this spec requires anyway; **a person reads the new owner's current terms in a browser before anything is run or published**, and which terms govern a local run of the open-source CLI is part of that reading. |
| Conductor | Terms (2026-11-03): no use of its materials "for purposes of competitive analysis"; no collecting data "using automated means (without our prior permission)". | Excluded unless permitted in writing. |
| Hermes Agent (Nous) | The software is MIT-licensed, with no benchmarking clause found. The terms of the hosted Nous Portal (2026-11-10) bar monitoring "the availability, performance or functionality" of the service without consent. | Fine for the software with a local model. **Never use the hosted Portal** in the campaign. |
| Codex, Claude Code and Claude desktop, Warp, Emdash, Nimbalyst, Superset | No benchmarking or result-publication clause found in the documents read (listed in the research notes). Each bars reverse engineering and building a competing model or product. Anthropic's consumer terms bar access "through automated or non-human means" except by API key or with permission. | Allowed. Use **API keys, not subscription logins**, for any scripted run of Claude Code; leave the products' own code alone (the harness only launches, types, captures and reads process numbers). |

Rules that follow: nothing is published about a product whose terms bar it; a product's name appears only in the descriptive way a table needs; every published table carries the date, the versions, the hardware, the method, the scripts and the raw data (which is also what Cursor's terms ask); and a vendor's request for a correction is answered.

## 8. Accounts and spending

Creating an account and spending money need the operator's word, so they are decisions (section 10), not steps. The default identity is the test account the workspace already uses. The plan needs the fewest accounts possible: the mock model removes most of them.

| Product | Needs an account for | Free route | Paid route (only if the free route fails) |
|---|---|---|---|
| Claude Code | scripted runs: an API key, to a local mock, so **no spend**; a real API key only for the optional real-model run | the mock endpoint | a funded API key for the optional run |
| Codex desktop app | a sign-in (a free plan exists) | free plan | none planned |
| Grok Build (desktop app) | a sign-in; a free tier exists | free tier | the paid tiers are not needed unless the free tier blocks a run (pricing not confirmed from an official page) |
| Droid / Factory | a free plan (bring-your-own inference) | only with permission | none |
| Hermes | none (local model or mock) | yes | none |
| Warp | a free account | yes | none |
| Emdash, Nimbalyst, Superset | none found | yes | none |
| The optional real-model run | an API key with a small prepaid balance | none | a cap (decision 6) |

Core plan spend: **zero**, apart from time. Account creation: up to five free accounts (Codex, Claude, Grok Build, Warp and Factory if permitted).

## 9. Output

1. **One table per platform** (Windows, macOS, Linux), one row per product, in the sections: load (first run, cold, warm: T1, T2, T3, T4, each a median with its low and high over the runs) and memory (S0, S1, S5, SW with the median and peak, G with the slope). Desktop apps and command-line agents are in separate tables, and a product measured on load and idle only is marked.
2. **The raw data** in one folder per campaign: every sample, every run's validity, the screen recordings of the cold runs, the versions file, the adapter settings.
3. **The claim rule.** A sentence of the form "X uses less memory than Y" or "X starts faster than Y" is written only if the ranges over runs do not overlap **and** the medians differ by at least 10% of the smaller one (so the answer is the same whichever product is named first). Each client of a product (the desktop app, the CLI) has its own product id, and results of different clients are never pooled. Otherwise the table says "no difference beyond the spread". A number measured on a mock endpoint says so beside it.
4. **What goes on a public page** (the landing page, a blog post), if anything: a short table of the comparable desktop apps only, on the platform where AgentMux wins or ties and on the one where it loses, with a link to the method, the scripts and the raw data; never a comparison of a window with a CLI; nothing about a product whose terms bar it. The decision to publish is the operator's, after the data is in.
5. **Where it lives:** section 6.4: the harness public, the results private, the published extract only on the operator's decision. Every month's report has the trend against the last.

## 10. Decisions for the operator, with a recommendation each

1. **Factory.** Its terms bar benchmarking and publishing. Recommendation: **leave Factory out** of the campaign unless it grants written permission; if the operator wants it in, the company asks Factory (a person, in writing) first. Nothing about Factory is measured in the meantime.
2. **Grok Build (the successor of Cursor).** The old Cursor terms allow publishing a replicable benchmark; the new owner's current terms are unread. Recommendation: a person reads those terms in a browser, then both clients are measured as one product with two entries; until then they are in the plan but not run.
3. **Legal review.** Recommendation: a lawyer (or the person who owns that review) reads the legal rows in section 7 and the draft of any public page before it goes out; the spec's reading is a research summary.
4. **The field.** Recommendation: the nine in section 2 minus Factory, plus Gas Town as a control on macOS and Linux; add the products in "not checked" later as separate rows. Conductor stays out.
5. **Mock model against real model.** Recommendation: the mock for the required workload W1, W2 where an adapter can be made, and **one optional small real-model run** to show the mock hides nothing. Alternative: real model throughout (costs tokens, adds network noise, and the spread would hide the gaps).
6. **Accounts and spending.** Recommendation: create the free accounts listed in section 8 with the test identity, spend **nothing** on the core plan, and approve a prepaid balance of at most the operator's chosen cap (a small one) for the optional real-model run only. Anthropic API key, not a subscription login, for scripted Claude Code runs.
7. **Lab caps.** Recommendation: approve a 2-hour cap per card for this campaign (one card per host and product group) in place of the 30-minute default, with the growth runs as their own cards.
8. **Order.** Recommendation: Windows first (the largest field and the most native products), Linux second, macOS third; AgentMux, Emdash and Hermes first on each as the pilot that proves the harness before the others.
9. **Whether to publish.** Recommendation: decide after the data. Build the harness and run it first.
10. **Cadence and profiles.** Recommendation: monthly profile each month, full profile at the start and every third month (section 6.2), Windows first.
11. **Where the results live.** Recommendation: harness public in the main repository; results in a **private** repository, and a new private repository for them rather than the company records (so the data can be shared with the custodians and agents who run it without opening the company folder). Creating a repository is an account-level change and so the operator's word. Alternative: a folder in the existing company repository.
12. **The standing card and the unattended job.** Recommendation: the operator approves one standing card (section 6.4) once; each platform's job starts only after the custodian's message; a change to the field or the cap needs the card approved again.

**Estimates.** Harness: about 18 agent-days (core, schemas and the terms gate, 3; platform drivers and samplers, 4; the mock server with its protocols, 3; adapters, about 0.5 each for the first nine, 4; the report generator with the trend and flags, 2; harness tests and the unattended job, 2). A new product afterwards: about half a day for its adapter and config line. Machine time: about 45 hours in total (15 per host, in parallel) for the first, full campaign; about 20 hours a month (7 per host) for each monthly profile after it. Calendar time: about four weeks from approval to the first full campaign, with the custodians' time to book each card; the monthly job after that needs no agent time except to read the report and act on the flags (about half a day a month). Human review: the person reading the legal pages (one to two hours) and the operator's decisions above.

## 11. Unconfirmed and left for the build

- Whether the new owner's current terms change the benchmark clause that the Cursor terms carry (unread); whether the desktop app is Electron (not confirmed from a page read); the desktop app's release date, size and its telemetry and auto-update switches; and any bring-your-own-key or local-model route for the desktop app (none found).
- xAI's current terms (access refused); the legal pages of Factory and Nous were read through a page reader and need a person's confirmation; Warp's privacy terms, the Codex desktop app's own licence, and Factory's acceptable-use and enterprise terms were not read.
- For several desktop apps no process model, install size, version or telemetry switch was found (the Codex and Claude desktop apps, the Grok Build desktop app, Nimbalyst's account needs, Superset's commands). The adapter table fills these in at the start of the campaign, from the installed product.
- The Warp one-shot command and its flags; whether Factory's free plan works without a Factory sign-in; whether Hermes on native Windows is a stable tier (one source said "early beta").
- Pricing for Grok Build rests on one third-party page; no official page was reachable.
- No product documents how a harness detects "ready for a prompt"; every T4 detector is built and checked by hand per product (section 6.3).
- Nothing was installed, run or measured for this spec.

## 12. Decisions taken

- Factory stays out unless it grants written permission; Conductor stays out.
- Grok Build: its adapter is built, and nothing is run or published until a person has read the new owner's current terms in a browser.
- The legal reading and the quotation checks in section 7 stay as written: nothing is published until a person has confirmed them.
- A mock model for the main runs; a 2-hour cap per lab card; one standing card for the monthly runs on the testbed hosts, sent to the custodians before the first run.
- Results live in a folder of an existing private repository for now, not a new repository.
- Any sign-up (even a free plan) and any paid real-model run need the operator's own word and are asked for when reached.
- Build order, one pull request per stage: core; the products file with the terms gate; the Windows driver and the AgentMux adapter; then the other drivers, the mock model, the other adapters, the report generator and the monthly job.
