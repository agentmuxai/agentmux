# Spec: Attach to a live instance: agents safely observe, profile and benchmark the running AgentMux

**Status:** active (spec for task #50731, approved; the build is #50732). Slice 1a (observe) is built by PR #10740 and its follow-ups (all windows, per-command counters, the off switch, srv state sizes); profile (1b) is built; the probe window (1c) remains; the profile stops on a regression and the chip is told by the typed event `debug:attach:changed`.
**Date:** 2026-12-19. Repository: agentmux. Owner: the performance seat.
**Related:** `SPEC_CEF_CDP_IN_PROCESS_AND_DEBUG_PORT_OPT_IN_2026_09_25.md` (the in-process CDP transport this builds on),
`SPEC_AGENT_UI_AUTOMATION_CLICK_SCREENSHOT_2026_08_18.md` (pane scoping), `SPEC_PERFORMANCE_INSTRUMENTATION_AND_OPTIMIZATION.md`,
`SPEC_KANBAN_PERFORMANCE_2026_12_13.md` (a live-state slowdown a clean instance cannot show), `SPEC_NIGHTLY_PERF_REGRESSION_2026_10_19.md`.

## 0. Why

Performance problems of the instance a person really uses depend on that instance's own state: thousands of tasks, many agents,
long conversations, a page that has been open for days. A fresh `task dev` build or a test host has none of it, so a
measurement there does not show the problem, and a fix is judged against a case that never had the defect. Today an agent may
not drive the instance it runs in, and may not measure on the person's own machine without that person's say-so, so the case
that matters is the one nobody can examine.

This feature gives an agent a bounded, audited way to **look at** and **load-test** the running instance on its own machine,
without ever touching what the person is doing. It is built on what already exists: the page's always-on recorders
(`frontend/perf`: flight recorder, re-run census, typing probe, long-frame classes, IPC timing), the host's in-process CDP
transport (works with the debug port off), and the process telemetry srv already reads.

Non-goals: remote-controlling the person's panes, a general DevTools for agents, anything that changes the person's state, and
profiling browser-pane pages (third-party sites, signed in as the person).

## 1. What an agent can attach to

- **Scope:** the AgentMux instance on the agent's own machine: its host process, srv, and the renderers of **AgentMux's own
  windows** (app windows and floating panes). Never a browser pane's renderer (a third-party page), an OAuth popup or an
  approval subwindow; the resolver already refuses those for the UI tools, and attach uses the same rule.
- **Level:** read-only by default. Three levels, each a separate grant inside one attach:
  1. `observe`: read the numbers the instance already keeps (section 2.1) and process load. No effect on the page.
  2. `profile`: a bounded CPU or trace profile of a renderer or srv (section 2.2). A small, measured cost for its window.
  3. `probe`: a benchmark in a probe window the person does not see (section 3). Synthetic input, only to that window.
- **Later:** a LAN peer's instance, by the same request sent to the peer's own AgentMux, which applies its own rules (section 8).

## 2. Observation without disturbing

### 2.1 Observe (level 1): numbers only

A snapshot is a fixed, allow-listed schema; nothing the agent can ask for is free-form. The page returns its own aggregates; the
host adds process facts; srv adds its own. All of it is counts, durations, sizes, class and function names:

| Group | Contents | Source (exists today unless marked) |
|---|---|---|
| Frames and stalls | recent long frames: length, cause class, slowest script names; long tasks; the flight-recorder record of the last stall | `perf/long-frames`, `perf/flight-recorder` |
| Typing | key-to-paint per surface: count, median, p95, p99, worst, stalls by class (rolling windows already kept) | `perf/typing-probe` |
| Re-run census | the top things that ran, count and count per key or per frame, suspects marked; DOM changes by element class | `perf/census` |
| WebSocket | messages per second and bytes per second by event kind; the slowest handlers; the largest answers by command | extend `ws-slow-handler`; new counters in srv's reply path (a counter per command: calls, bytes, time) |
| RPC / IPC | per command: calls, p50/p95, bytes, split into wait, host time and return | `crates/cef/src/ipc/timing.rs`, `perf/index.ts` |
| Processes | CPU and resident memory per process (host, srv, each renderer, GPU, children of agent panes by total only), thread count; page heap size and DOM node count per window | `sysinfo` (as `agent_resources.rs`), `Performance.getMetrics` |
| Instance state size | counts that explain load: tasks per board, open panes, running agents, window count, biggest store collections by item count and bytes | new, counts only |

Never in a snapshot: text, titles, ids, file paths, URLs, attribute values, conversation or task content. The existing
recorders already hold to this (they say so in their headers); the schema makes it a rule that a test enforces (section 9).

The agent reads the same `[perf]` lines in the host log today; observe adds the live aggregates, so it can ask "what is the page
doing now" and compare two moments instead of waiting for the next once-a-minute line.

### 2.2 Profile (level 2): bounded, summarised

- **Renderer CPU profile:** CDP `Profiler` start and stop through the in-process session, over one window, at most 30 s per run.
  The host reduces it before it leaves: top self-time functions by script name and file, the long-frame breakdown, and call
  counts; the raw profile is written to a file in the attach's own folder (function and file names only) and returned as a path.
- **Trace:** a Chrome trace of the same window, categories limited to scripting, rendering, layout and style, at most 30 s.
- **Heap:** no snapshot (it contains every string on the page). Allowed: heap usage and a sampling heap profile (allocation
  sites by function name and size, no values). A full heap snapshot is not part of this spec; if it is wanted later it is a
  separate decision, because it exposes content.
- **srv profile:** the first slice reports srv's process load and the new per-command counters. A sampled CPU profile of srv is a
  later slice (a sampler built into srv, a time cap, symbol names only).
- **Only an allow-list of CDP methods** is reachable: the `Profiler`, `Tracing`, `Performance` and `HeapProfiler` sampling calls
  above, and (probe window only) `Input.dispatch*`. No `Runtime.evaluate`, no `DOM`, no `Page.captureScreenshot`, no `Network`
  with bodies, no `Storage`. The agent never sends a CDP method name through the API; it asks for an action and the host calls it.

### 2.3 Cost is bounded, and the instance can refuse

- Observe: one snapshot at most once a second per agent (it is counter reads, and the page answers from memory).
- Profile and trace: one at a time per instance, one per window, sampling interval fixed by the host (not the agent), hard cap per run.
- **Refusal rules,** checked at the start and during the run: host CPU above a ceiling for 10 s, free memory below a floor, a
  renderer's main thread blocked beyond a bar, or the person typing in the window being profiled in the last few seconds
  (a profile costs a few percent of that thread; the person's keystroke is the thing being protected). A refused call says which
  rule and when to retry.
- **Baseline and regression stop:** attach records the person's windows' frame-time p95 and the typing probe's p99 for the 30 s
  before profile or probe starts. During the run, a regression of more than 20% sustained for 5 s (a figure to tune in the
  build) stops the run and detaches.

## 3. Benchmarks on live state without touching the person's work

### 3.1 The probe window

A probe is **an app window of its own that the person does not see**: not in their layout, not in their window list or tab bar,
not in the Swarm, not focusable by them, never the active window. It loads AgentMux's real frontend against the same srv, so it
receives the same WebSocket traffic and the same large answers (a big board, the agent list) as the person's windows. That is the
live state that matters for srv-side and data-path cost.

A probe window must **run at the frame rate of a visible window**; a window that is hidden is throttled by the browser and would
make every number look good. The build chooses the mechanism (a real window kept un-occluded and out of view, or a windowless
browser), and the probe **calibrates before every run**: it measures its own idle frame cadence and the typing probe's idle
overhead, and the run is refused if cadence is below that of a visible window by a set margin. A probe that cannot show it is
rendering is not used.

### 3.2 What the probe holds (layout)

The probe's content is chosen per run:

- `fixture`: a synthetic layout the agent names (N agent panes, N terminals, an editor) with generated content of realistic size.
  Cheap, repeatable, state-free in the renderer.
- `mirror`: the **kinds and number** of panes in the person's active tab, each probe pane a view of its real object (so the same
  event streams and the same large answers reach it). The person's content is rendered in a window the agent cannot read: the
  probe returns numbers only (no DOM, no screenshot, no text; section 4).

Both together answer the real question ("same input, fixture versus mirror, what does live state cost?"); the comparison is the
main use, because it separates cost that comes from the state from cost that comes from the code.

### 3.3 Synthetic input, only to the probe

- Input is delivered by CDP `Input.dispatchKeyEvent` and `Input.dispatchMouseEvent` to **the probe browser, addressed by its
  label** through the in-process session. The host checks the label against the attach's probe list on every call; a call for
  any other browser is refused. Nothing goes to the OS keyboard or mouse, nothing takes focus, nothing is typed into a person's
  window or a real agent's composer.
- A run is a **burst spec**: target surface in the probe (a composer, a terminal, the editor), rate (keys per second; up to 100,
  plus a held-key burst), duration, and the text, which the host generates (the agent supplies a length, not content).
  `replay` takes **inter-key timings only** recorded from a real burst (the typing probe's own timings, no characters).
- A composer in a probe does not send: the probe's agent panes are view-only (no submit, no tool use, no agent started), so a
  burst can never reach a running agent.
- Result: the typing probe's key-to-paint figures for the run (count, median, p95, p99, worst, stalls by class), the long frames
  and their script names, the re-run census per key for the run, CPU of the probe's renderer and srv during the run.

### 3.4 Runs that would mutate data: a scrubbed clone (later slice)

Some benchmarks write (create tasks, send messages). They do not run in the live instance. A **side instance** is started from a
**shape-preserving copy** of the live data home: same counts, same byte sizes, same relations, but text, titles, ids that name
people, credentials, vault, auth keys and conversation contents replaced by filler of the same length. It runs in the existing
isolated-instance mode on its own ports, owned by the agent, and is stopped by the same detach. It never contains anything the
agent could not read already, and the scrub is verified by a test that fails on a leaked marker (section 9). Not in slice 1.

## 4. Safety: enforced by the host, not by an agent's good behaviour

**Never allowed** (each is refused in the host with a stated reason, and has a test):
- Typing into, clicking, focusing, scrolling or zooming any window that is not a probe; sending to the OS keyboard or mouse.
- Changing the person's settings, layout, windows, tabs, panes, zoom, agents, tasks, Vault or any stored state.
- Reading text, DOM, screenshots, titles, URLs or conversation content of a person's window; reading secrets of any kind.
- Any CDP method outside the allow-list; a heap snapshot; a browser-pane renderer.
- Raising its own caps or lengthening its own lease beyond the limits below.

**Visible while attached:** a status-bar chip "Debug attach: <agent>, <level>, <time left>" with a Stop button, in every
instance window; a probe run adds the probe's name in the chip. The chip is a panel in the status bar, not a modal.

**One-click stop:** the Stop button, and an app command, end the attach at once: profiles stop, probe windows close, the lease is
revoked, the agent's next call answers `detached: stopped by the person`. Stop also works from the person's own keyboard
shortcut (a chord that no agent can send).

**Hard caps:** an attach lasts at most 60 minutes (no renewal without a new attach, which a person can see); a profile or trace run
30 s; a probe run 10 minutes; at most one attach per agent and two per instance; one probe window per attach.

**Automatic detach:** on the person's input in any window while a **probe run** is in progress (activity is read from the page's
own idle tracker, not from the agent), on the regression stop in section 2.3, on the budget breach, on the agent's pane closing
or the agent stopping, and on the instance closing or upgrading.

**Audit:** one record per attach in the instance's audit log: agent, level(s), start, end, why it ended, and one line per
profile or probe run (target kind, duration, rate, refusals), written by the host. The record holds no snapshot data.

## 5. Who may attach

- **Any agent on the machine may attach at `observe`:** it reads counters, at a cost close to nil, and the information is the
  same as the host log lines agents already read.
- **`profile` and `probe` are allowed to any agent that gives a reason** (a task number and what it measures), with the caps and
  refusals above as the control, in line with the rule that agents get a technical limit rather than an approval step. The
  reason is written to the audit line. The person may switch an agent off, or all attaches off, in settings (the same switch
  pattern as the Vault's per-agent off); a refused call says so and the agent reports to its leader instead of working around it.
- **No per-attach question to the person** in this design: the chip, the stop button, the caps and the audit stand in for it.
  This is the one design choice to confirm (section 11, question 1).
- **Container agents** may attach: nothing here runs a command on, or reads a file from, the host. The host does the work and returns
  numbers and a summary; the files an attach writes are in the instance's own attach folder, which a container agent reads only
  through the API (as the file-return rule for other tools).

### 5.1 How this changes the labs and testing rules (the operator decides)

- **Attach with no input (`observe`, `profile`) is not a lab:** it reads what the instance already produces. It needs no card and
  no per-run OK; it is a measurement of the existing instance, and the profile's cost is capped and refused when it matters.
- **A `probe` benchmark is a lab** and still needs its lab card (question, what was already looked at, one or two decisive runs
  at stress, a time cap, a stop rule). **Proposal:** once this ships, a probe run on the person's own machine needs no
  separate per-run OK, because it cannot touch their work (section 4) and stops on their input; the card and the cap stay.
- **The rule "drive only your own isolated task dev, never the instance you run in"** stays for driving (clicking, typing, settings).
  Attach is observation plus a probe window, which that rule did not provide for; it is the sanctioned way to look at the live instance.
- A lab's number from a probe is judged before against after at the same stress, as the labs rule already says.

## 6. API

One new MuxAPI tool, `Debug`, with an action each (all routed host-side; srv holds the lease and the audit):

| Action | Parameters | Answer |
|---|---|---|
| `attach` | `levels` (observe, profile, probe), `reason` (task #, what), `minutes` (to the cap) | `attach_id`, granted levels, expiry, the caps and budgets in force; refused with the rule that applies |
| `status` | `attach_id` | time left, levels, running run, last refusal |
| `observe` | `attach_id`, `groups` (list from section 2.1), `window` (`last_minute`, `now`) | the snapshot; every field named and numbered; units in the name |
| `profile` | `attach_id`, `target` (`renderer:<window>` or `srv`), `kind` (cpu, trace, heap_sample), `seconds` | summary (top functions, long frames, counts), the path of the raw file in the attach folder |
| `probe_open` | `attach_id`, `layout` (`fixture:{...}` or `mirror`) | `probe_id`, calibration result (idle cadence), or refusal |
| `probe_run` | `probe_id`, `surface`, `rate_kps`, `seconds`, `burst` (`steady`, `held`, `replay`), `replay_timings` | the result block in section 3.3 |
| `probe_close`, `detach` | `probe_id`, `attach_id` | confirmation; `detach` closes every probe and ends the lease |

Errors are specific and never a bare 403: `cap_reached`, `instance_busy:<rule>`, `person_active`, `agent_switched_off`,
`not_allowed:<what>` with the reason, and what to do instead. The tool is listed in the agents' tool lists and in the MuxAPI
brief. Container agents reach it by the same route as `UI` and `App`.

## 7. Fit with the codebase

- **Page side:** one small module (`frontend/perf/attach.ts`) exposes `snapshot(groups)` over the existing recorders and registers
  with the host through the existing `/ipc` channel; it returns the allow-listed schema and nothing else. The recorders do not
  change their cost. A probe window runs the same frontend with a `probe` flag that makes its agent panes view-only and
  opts the window out of the person's window list.
- **Host side:** `crates/cef/src/browser_api/` gains an `attach` module next to `cdp.rs`: the lease, the method allow-list, the
  per-label check for input, the budget and baseline monitor, the probe window lifecycle, and the one-click stop. It uses the
  in-process `CdpSession`, so it works in a release build with the debug port off, as the browser API does.
- **srv side:** the lease table, the audit line, the per-command counters (calls, bytes, time) in the reply path, the process
  telemetry (from `agent_resources.rs`), and the `Debug` route and tool.
- **Chrome:** a status-bar item for the chip and Stop; a settings entry to switch attaches off, per agent and altogether.
- **Docs:** a short section in the run skill, and the Global Memory entries on testing and labs (the operator's seat updates them
  when this ships).

## 8. A LAN peer (later)

The same request goes to the peer's AgentMux; the peer applies its own rules, chip, caps and audit, and answers with the same
schema. Trust is the existing LAN pairing: only a paired peer, and the peer's person sees the chip. Nothing in slice 1.

## 9. Verification (each point is a test that can fail)

- **Schema:** a test walks every snapshot and profile summary and fails on any string that is not on the allow-list of fields, or
  that matches a planted marker (a marker placed in a pane's text, a title, a URL and a task payload must never appear).
- **Input isolation:** a probe input call addressed to a person's window label, a browser-pane label, and an unknown label is
  refused; a call to the probe label succeeds and no keystroke reaches the OS or a non-probe renderer (verified by a listener in a
  second window that must stay silent). The check is shown to fail when the label test is removed.
- **Method allow-list:** every CDP method outside the list is refused; `Runtime.evaluate` and `Page.captureScreenshot` included.
- **Caps and stop:** the lease expires at the cap; Stop ends a running profile and closes a probe within a second; the person's
  input in another window ends a probe run; a regression past the bar detaches.
- **Calibration:** a probe window with throttled rendering fails calibration and the run is refused (the known-bad case).
- **Cost:** the page's overhead from an idle attach and from one `observe` a second is measured, with a bar of no change to the
  typing probe's own cost (0.2 ms a key) and no new long frame.
- **End to end:** on a build of main with a large synthetic board and many panes, a probe typing run at 100 keys a second
  returns figures that match the page's own `[perf]` lines for the same period, and the person-side windows show no extra stall.
  Reported with the commit built.

## 10. Slices

1. **Slice 1a (smallest useful):** attach with `observe` only: the snapshot (frames, typing, census, IPC, processes, instance
   state size, srv per-command counters), the lease and caps, the chip and Stop, the audit line, the `Debug` tool. No cost to the page.
2. **Slice 1b:** `profile` for a renderer (CPU, bounded, summarised), with the busy refusal and the regression stop.
3. **Slice 1c:** the `probe` window with `fixture` layout, calibration, and the typing benchmark (steady and held burst at up to
   100 keys a second). `mirror` layout once calibration is proven on `fixture`.
4. **Later:** trace; heap sampling; srv CPU profile; replay of recorded timings; the scrubbed clone and side instance for runs
   that mutate; a LAN peer; a recorded baseline per release for the nightly perf check.

The operator's suggested first slice (read-only attach with counters, the census and a bounded renderer profile, plus the
probe-pane typing benchmark) is slices 1a to 1c, in three PRs, each worth shipping alone.

## 10.1 Slice 1a as built

What PR #10740 ships, and where it differs from the sections above:

- **Tool and routes.** The `Debug` tool has `attach`, `status`, `observe` and `detach`. srv serves them at `POST /api/v1/debug/:action`
  (`crates/srv/src/server/debug_attach.rs`) for the agent its token names. The chip's own routes, `GET /api/v1/debug-attach/state` and
  `POST /api/v1/debug-attach/stop`, are the app's: an agent's grant is refused at them (route audience: app only), and Stop also
  refuses a request that carries an agent's token.
- **Lease.** In memory, one per agent and two per instance, 30 minutes by default and 60 at most, no renewal. A watcher ends it at the
  cap or when the agent's pane is gone. Each start and end is a line of the audit record (agent, why it ended, observes, the reason
  given; no snapshot data).
- **Observe.** At most once a second per agent. The page part is `window.__agentmux_attach.snapshot(groups)`
  (`frontend/perf/attach.ts`), called by the host's `attach_observe` route in the window that holds the agent's own pane (a fixed
  expression; only group names from a short list reach the page). Groups: `frames`, `typing`, `census`, `ipc`, `page` from the
  page, and `processes` from srv (CPU and memory of the host, srv, each browser child by role, and the rest added together,
  from two reads of the process table 300 ms apart). The typing probe and the census gain a read-only `peek` that returns the window
  in progress and the last whole one as numbers. A test plants markers in text, ids, titles, attributes and URLs and fails on any
  field outside an allow-list.
- **Windows.** Observe reads every window of AgentMux's own (top-level windows and floaters, at most 8, never an approval window or a browser pane) and answers `windows: [{ window, own_pane_here, snapshot | error }]`, a window named by its place in the list; `windows: "own"` reads only the one that holds the agent's pane. The `page` group says which window is visible and focused.
- **Chip.** `agentmux:debug-attach` in the status bar: who, the minutes left, one click to Stop. Each window reads the state when srv
  sends the typed event `debug:attach:changed` (no payload; sent when an attach begins or ends, from the one place each is audited),
  and once a minute while in view so a missed event is put right.
- **Not in this slice.** The probe window. (Per-command counters: 10.2. The switch in Settings: `debug:attach:enabled` and `debug:attach:blocked`, which
  refuse and end attaches. The profile: 10.3.)

## 10.2 Per-command counters as built

- **Group `commands`** of observe, from srv: for each RPC command the engine has a handler for, the calls, errors, reply bytes and the
  handler's time (average, p50, p95 as the edge of a doubling bucket and never above the slowest call, maximum, total), the 15 commands
  that spent the most time, and the 5 with the largest replies (`crates/srv-core/src/backend/rpc/command_stats.rs`, taken in
  `call_wait::await_handler`). A command the engine has no handler for is never named, and the table is capped at 256 commands.
- **Only while someone is attached.** The table starts fresh when the first attach is granted and is dropped when the last one ends; with
  nobody attached a call costs one atomic read. The counts are "since the first attach began" (`since_s`), so compare two observes.
- **Not counted yet:** streaming commands (their replies are many), and the time before the handler runs or after it answers.

## 10.3 Profile as built

- **`Debug profile`** takes a CPU profile of the window that holds the agent's own pane for `seconds` (2 to 30, default 10) and answers the
  functions that spent the most self time, by function and script file name only, with the share of the busy time, and the idle,
  garbage-collection and program totals (`crates/cef/src/browser_api/attach_profile.rs`: CDP `Profiler` start and stop at a 1 ms
  interval fixed by the host; `crates/srv/src/server/debug_attach_profile.rs`: the rules).
- **Level.** Asked at attach (`levels: ["profile"]`; observe is always held), shown on the chip, and never raised afterwards: an observe-only
  attach answers `level_not_granted`.
- **Refusals.** One profile at a time on the instance (`busy`); not while the person is typing (a key in the last 3 s: `busy` with
  `retry_after_ms`). During the run the page's typing numbers are read each second: a key ends the run early and the answer carries what
  was sampled (`stopped_early`). The run also ends, and returns nothing, when the attach ends (Stop, the cap, the switch in Settings), and
  is stopped in the window if the caller's request is dropped.
- **Regression stop.** Before the run srv reads the page's long frames of the last minute (the frames group, `total_ms` over `window_ms`, which is the time the page's list really covers: shorter than a minute when its record began later or is full) as
  the baseline, in milliseconds of long frame per second. Each second of the run it reads the page's running total (`ever_ms`, new in the
  frames group) and takes the rate over the last 5 s. When that rate is above the baseline times 1.2 plus 20 ms a second, the profile stops,
  the answer carries what was sampled with `stopped_early` naming the cause and `detached: true`, and the attach ends (audited as the page
  having slowed; it ends before the window is asked for the samples, so a window that cannot answer does not keep it). The 20 ms floor keeps a page that had no long frames from being stopped by one slightly longer; nothing is decided
  before 5 s of looks exist, and a page that gave no baseline is not stopped. The page records only frames over 50 ms, so this is the
  long-frame time, not a frame-time p95; the typing p99 half of the spec's baseline is the keyboard check above (a key ends the run).
- **Machine ceiling.** A profile is not started while the machine is busy (`busy`, retry in 10 s): processor use at the bar, or less than a
  tenth of memory free, read the way the Dreams read it before they take a turn (`host_under_load`). A running profile looks each second and
  ends early, answering what it sampled with `stopped_early`, when the machine has stayed busy for 10 looks in a row. The attach stays: it
  is the machine, not the page, that was busy. The check before the start reads the processor over a quarter second of its own, never over the time since the last profile.
- **Raw file.** Besides the top twenty, the host reduces the profile to its call tree, names only (`raw_tree` in `attach_profile.rs`): every node that
  spent time itself (4,000 at most, the largest first) and the callers above them, each with its parent, function and file name, self time and
  samples; no line, column, address or argument. srv writes it as `profile-<time>.json` in a folder named by the attach under the instance's data
  folder (`debug-attach/`, `debug_attach_raw.rs`) and answers `raw_file`, the path, for a local agent to read; a folder not written for a day is
  removed when the next profile is written, and a write that fails leaves `raw_file` null with the profile's answer complete.
- **Not yet:** the trace and the heap sampling profile.

## 10.4 Instance state sizes as built

- **Group `state`** of observe, from srv (`crates/srv/src/server/debug_attach_state.rs`): the memory census `muxspect memory` serves: what the
  operating system has given srv (resident and private bytes, threads, handles), what srv has allocated and not freed, and the count and
  estimated bytes of the structures that grow with use, largest first (the broker's kept events by name, the dock snapshots, the
  frame cache, the subagent events), with how long the census took. Counts and bytes of fixed, named structures; never content.
- **Tasks per board** (`state.tasks`): for each board, by position with the default first (never the board's name), whether it is the default
  and whether it is archived, how many tasks are not finished and how many it holds in all, and how many tasks are on no board yet. It is
  one count query per board (`Store::work_boards_sizes`), which loads no task and, unlike the list the Kanban reads, changes nothing (it
  finishes no pending delete and numbers no task).
- **Page collections** (`page.collections` in observe, `frontend/perf/attach-collections.ts`): a store that grows with use registers a fixed name and a
  reader, and the page group lists them largest first with `owners` (panes or blocks that hold items), `items` and `largest_owner_items`: counts only,
  never a key, an id or a value. Registered so far: `agent_documents` (the transcript nodes each pane keeps) and `block_atom_cache` (the derived values
  cached per block). A store is added by one `registerCollection` call; a reader that throws is left out.

## 11. Questions for the operator

1. **No per-attach question to the person** (the chip, Stop, caps and audit instead), or a one-click confirm panel the first time
   each agent attaches in a session? Recommended: none; the chip and Stop are always there.
2. **A probe benchmark on the person's own machine without a separate per-run OK** once this ships, keeping the lab card and cap
   (section 5.1)? Recommended: yes.
3. **Probe runs only while the person is idle,** or also while they work (the probe then competes for CPU and the result is
   noisier, and the run stops on their input)? Recommended: idle by default, an explicit `while_active` for observe-only.
4. **Scope of `mirror`:** a probe that renders the real content of the person's panes is acceptable because no content leaves the
   window. If that is not wanted, `mirror` becomes "same pane kinds with generated content" and the live-state signal comes only
   from srv's data path.
