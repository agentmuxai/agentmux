# Tools/tests

Ad-hoc test harnesses for behaviour that's hard to unit-test.

All scripts here target a running **dev** agentmux-cef instance and
discover it via `authkey.dev`, the file that debug builds write to
their data dir at startup. See
[`docs/specs/SPEC_TEST_API_ACCESS.md`](../../docs/specs/SPEC_TEST_API_ACCESS.md)
§5–§6 for the file format and security model. Release builds do not
write the file, so these scripts only work against `task dev`.

**The dev build refuses the window's commands to a connection that is not the window**, like every other build: the
key in `authkey.dev` opens `/ws`, and a command that is not open to every connection is the window's alone. A harness
that drives one over `/ws` with the key (`bench-term-echo.mjs`, `bench-term-cross-pane.mjs`, `scripts/test-app-api.mjs`, and the memory lab's `wsworker.mjs`, which subscribes to an event of its own)
needs the instance started with `AGENTMUX_DEV_OPEN_RPC=1` (for example `AGENTMUX_DEV_OPEN_RPC=1 task dev`); only a dev
build honours it, and every other build ignores it. Harnesses that drive the window over the debugging port
(CDP) are the window and need nothing.

**The instance key opens neither `/ws` nor `/agentmux/service` in a build that is not started this way** (only the methods that prove their caller in their own arguments). With `AGENTMUX_DEV_OPEN_RPC=1` both take it, as the window's credential published in `authkey.dev` (`window_key`) does on the service route.

## `authfile.ps1`

Helper module sourced by the other scripts. Exports:

- `Get-AgentMuxAuthFile` — finds the newest `authkey.dev` under
  `%APPDATA%\ai.agentmux.cef.*`, validates the recorded `host_pid`
  is alive, and returns the parsed JSON as a PSCustomObject.
- `Invoke-AgentMuxService` — POSTs to `/agentmux/service` with the
  auth key. Returns the response `data` field, throws on error.
- `Get-AgentMuxHostLogPath` — resolves the host log file for the
  instance described by an authfile object.

```powershell
. .\tools\tests\authfile.ps1
$auth = Get-AgentMuxAuthFile
$client = Invoke-AgentMuxService -Auth $auth -Service client -Method GetClientData
```

## `bench-term-echo.mjs`

Node.js benchmark for **terminal input echo latency** — the interval from
sending a command into a PTY via MuxAPI until its echo appears in
the PTY output stream. Uses the sentinel-echo pattern to avoid false
matches from concurrent output.

```bash
# Basic run (quiet terminal, 60 samples)
node tools/tests/bench-term-echo.mjs

# With busy-terminal scenario and results file
node tools/tests/bench-term-echo.mjs --busy --output-file results.json

# Manual target (production instance)
node tools/tests/bench-term-echo.mjs --ws-url ws://127.0.0.1:PORT/ws --auth-key KEY
```

Reports p50/p95/p99/max in ms. Save `--output-file` before and after a
fix to compare distributions. Full spec at
[`docs/specs/SPEC_TERMINAL_LATENCY_BENCHMARK_2026_05_19.md`](../../docs/specs/SPEC_TERMINAL_LATENCY_BENCHMARK_2026_05_19.md).

## `bench-agent-keystroke.mjs`

Node.js benchmark for **agent composer keystroke latency** — the
synchronous cost of the `<textarea>` `onInput` handler plus the
RAF-coalesced scroll callback. Counterpart to `bench-term-echo.mjs`,
but for the agent pane.

CDP-driven (not App-API-driven) — connects to CEF's debug port
(9223 dev / 9222 release), dispatches synthetic keystrokes via
`Input.dispatchKeyEvent`, and reads `agent-keystroke:*` and
`agent-input-raf-cb:*` perf measures via `performance.getEntriesByType`.

**Prereq:** an agent pane must be open before running (the bench finds
the textarea via `document.querySelector('.agent-input')`). The bench
does NOT submit and clears the textarea on exit — zero token cost.

```bash
# Basic run (200 keystrokes, 50 ms apart)
node tools/tests/bench-agent-keystroke.mjs

# Custom thresholds + results file
node tools/tests/bench-agent-keystroke.mjs --count 500 --p95-threshold-ms 30 --output-file results.json

# Different CDP port (release build)
node tools/tests/bench-agent-keystroke.mjs --cdp-port 9222
```

Reports p50/p95/p99/max for `agent-keystroke` (handler cost) and
`agent-input-raf-cb` (RAF callback cost). Exits non-zero if keystroke
P95 exceeds `--p95-threshold-ms` (default 50 ms — the spec's "snappy"
internal target). Limitation: dispatches DOM-level events; does not
exercise the OS keyboard pipeline.

Spec: [`docs/specs/SPEC_INPUT_RESPONSIVENESS_TERMINAL_AND_AGENT_2026_05_29.md`](../../docs/specs/SPEC_INPUT_RESPONSIVENESS_TERMINAL_AND_AGENT_2026_05_29.md) §7.2.

## `pane-load.mjs`

On-demand PTY output load, for reproducing **cross-pane input lag by hand**.
Run it in one pane, type in another while it floods, and see whether your
keystrokes stutter. It measures nothing about the other pane — your fingers
are the instrument — it just produces load heavy and varied enough to provoke
the symptom, for a window long enough to type in.

```bash
node tools/tests/pane-load.mjs                       # mixed, 10s
node tools/tests/pane-load.mjs --mode paint --secs 15
node tools/tests/pane-load.mjs --mode spinner --throttle-ms 1
node tools/tests/pane-load.mjs --help
```

**Recipe:** open two panes → run this in A → move your cursor to B during the
countdown → type continuously for the whole flood → note stutter, dropped
characters, or lag between keypress and echo.

**The mode that reproduces is the finding, not a detail.** Each leans on a
different mechanism, so narrowing tells you where to look:

| mode | shape | implicates |
|---|---|---|
| `text` | bulk bytes, moderate writes | WS egress, FileStore write-through, xterm raw parse |
| `paint` | bulk escape sequences | xterm parser + renderer; real repaint work per frame |
| `spinner` | many tiny writes | per-write overhead: WS frames, event dispatch, `PTY_COALESCE_WINDOW` — **only past the coalescing window, see below** |
| `mixed` | rotates all three | default — find out *if* it reproduces, then narrow |

**Spinner's claim needs a caveat at the default pacing.** The backend batches
PTY reads for up to `PTY_COALESCE_WINDOW` (20ms) or 256 KiB before sending even
one WS frame downstream. At this script's default auto-paced rate (~6.4 MB/s),
every mode stays under that byte threshold, so all three end up flushing on the
same 20ms clock regardless of how many tiny writes spinner made getting there
— the "many small writes" story is real on the *producer* side but proves
nothing about downstream WS-frame count unless the write rate is fast enough
to blow through that window. Use `--unpaced`, or a `--throttle-ms` picked
deliberately low, if you actually want to isolate that layer.

**Why not just `yes`:** `bench-term-cross-pane.mjs` floods with `yes` — a
stream of `y
`, maximal bytes and near-zero terminal work, which xterm parses
almost for free. Output that actually makes a UI feel bad is escape-sequence
heavy (cursor jumps, colour churn, in-place redraws). A repro built on `yes`
can be perfectly green while the thing users complain about is untouched.

**Two defaults worth knowing**, both there because the naive version is a
footgun:

- **`--max-mb 64`** is a safety valve, not a tuning knob. A pane's terminal
  output is written through to the FileStore for scrollback persistence, so an
  unbounded flood is an unbounded write to your disk.
- **Auto-pacing** spreads that budget across the requested duration
  (64 MB / 10 s ≈ 6.4 MB/s, sustained). Without it these modes hit the cap in
  a fraction of a second and the typing window disappears before you can move
  your hands. `--throttle-ms` or `--unpaced` opts out.

**Scope — this is the xterm path only.** It loads a *terminal* surface: a
Terminal pane, or an agent pane's shell drawer. The agent pane's own
conversation rendering (markdown/SolidJS, `MarkdownBlock`/`ChunkList`) is a
different code path that this cannot touch. To load *that*, have an agent emit
a large amount of text — e.g. ask it to `cat` a big file so the output streams
into the conversation. Less controllable, but it is the only way to exercise
that renderer, and the original cross-pane report was about an *agent* pane
producing output — so ruling one in does not rule the other out.

## `term-keyrepeat-hiccups.mjs`

CDP-driven diagnostic for the **"not silky" stutter felt while HOLDING a key**
in a terminal pane (sustained key-repeat) — a distinct failure mode from
single-keystroke echo latency (`bench-term-echo.mjs`) and the agent composer
(`bench-agent-keystroke.mjs`).

Attaches an in-page monitor to **every** shell window over CDP (9223 dev /
9222 release) and, while you hold a key, records per window:

- **rAF frame intervals** → dropped/janky frames (>20 / >33 / >50 / >100 ms)
- **`longtask`** entries → main-thread JS blocking ≥ 50 ms
- **perf measures** → `term-keypress` / `term-echo-render` / `term-raf-write`
- **focus + active-element sampling** and an **xterm-rows `MutationObserver`** —
  these *prove* the terminal was focused and actually echoing in the measured
  window, so a run is marked **VALID** only when the keystrokes truly landed (and
  rendered) there. A mis-focused capture can't masquerade as data.

It auto-selects the active terminal window and classifies the hiccup as
**main-thread JS** (schedulable/fixable), **xterm write cost**, or
**compositor/GPU stall** (render-path, not scheduler).

```bash
# focus a terminal pane, run this, then HOLD a key for the whole countdown
node tools/tests/term-keyrepeat-hiccups.mjs                       # 18 s, port 9223
node tools/tests/term-keyrepeat-hiccups.mjs --secs 30 --json out.json
node tools/tests/term-keyrepeat-hiccups.mjs --cdp-port 9222       # release build
```

Limitation: `longtask` only fires for blocks ≥ 50 ms, so a 17–49 ms main-thread
task can drop a frame without being counted. For definitive frame-by-frame
attribution, follow up with a CDP `Tracing` capture.

Spec: [`docs/specs/SPEC_INPUT_RESPONSIVENESS_TERMINAL_AND_AGENT_2026_05_29.md`](../../docs/specs/SPEC_INPUT_RESPONSIVENESS_TERMINAL_AND_AGENT_2026_05_29.md) · Umbrella: [discussion #1161](https://github.com/agentmuxai/agentmux/discussions/1161).

## `pane-focus-smoke.ps1`

Minimum-viable harness sanity check: reads the auth file and calls
`client.GetClientData`. Use this to confirm the harness↔backend path
is wired correctly before debugging the longer stress test.

```powershell
pwsh tools/tests/pane-focus-smoke.ps1
```

Exit 0 = ready to run pane-focus-stress.ps1. Exit 1 = no dev
instance, stale auth file, or auth/route mismatch.

## `three-pane-layout.ps1`

Helper module (dot-source only — not a standalone script). Exports:

- `New-AgentMuxTestTab` — creates a fresh tab in the active
  workspace via `workspace.CreateTab` and returns `{tabid,
  workspaceid}`.
- `New-AgentMuxThreePaneLayout` — calls `object.CreateBlock` three
  times (browser, terminal, browser) targeting the test tab via
  `uicontext.activetabid`, then sends three layout intents (`insert` +
  two `splithorizontal`) through `object.ApplyLayoutIntent`. srv computes
  and stores the tree; the window shows it.
- `New-AgentMuxLayoutLeaf`, `Invoke-AgentMuxLayoutIntent` — build a pane
  for a block, and apply one layout intent (throws if srv refuses it).
- `Remove-AgentMuxTestTab` — closes the test tab via
  `workspace.CloseTab`. Safe to call on an already-closed tab.

## `layout-smoke.ps1`

Proves the three-pane helper works end-to-end. Creates the layout,
asserts the tab has three blocks referenced and a `rootnode` on the
LayoutState, then cleans up. Use after `pane-focus-smoke.ps1` passes
and before touching `-CreateLayout`.

```powershell
pwsh tools/tests/layout-smoke.ps1             # create + verify + cleanup
pwsh tools/tests/layout-smoke.ps1 -KeepTab    # leave the tab around for inspection
```

## `pane-focus-stress.ps1`

Drives the 4-round pane-focus stress workload from
[`docs/specs/SPEC_PANE_FOCUS_STRESS_TEST.md`](../../docs/specs/SPEC_PANE_FOCUS_STRESS_TEST.md).
Asserts log-side invariants (Chrome_RenderWidgetHostHWND located,
no key events leaked to pane HWNDs during main-focus steps, etc.).
Does not attempt to read Chromium DOM values — UIA doesn't expose
them — so the log is the ground truth.

### Run (recommended: `-CreateLayout`)

```powershell
pwsh tools/tests/pane-focus-stress.ps1 -CreateLayout
```

With `-CreateLayout` the harness:

1. Reads `authkey.dev` and finds the dev instance.
2. Repositions the window to `(50, 50, 1300, 900)`.
3. Calls `New-AgentMuxTestTab` + `New-AgentMuxThreePaneLayout` to
   build a fresh `P1 | T | P2` tab programmatically (see the helper
   docs above). Both browsers are navigated to google.com.
4. Auto-computes click coordinates from the known window geometry —
   `pane-focus-stress.targets.json` is not needed.
5. Runs the 4 stress rounds.
6. Closes the test tab via `Remove-AgentMuxTestTab` in `finally`,
   even if a round failed mid-way.

### Run (manual layout)

If you've set up the layout yourself and want to test on it:

1. `task dev` in the repo root. Wait for the window to appear.
2. Set up a 3-pane layout manually — right-click the initial block →
   **Replace With…** → **browser** → P1. Right-click P1 → **Split
   Right** → terminal block T. Right-click T → **Split Right** →
   another browser → P2. Navigate both browsers to google.com.
3. Measure pixel coordinates for P1 search + address, P2 search +
   address, terminal prompt; copy
   `pane-focus-stress.targets.json.example` to
   `pane-focus-stress.targets.json` and fill them in.
4. Run:

   ```powershell
   pwsh tools/tests/pane-focus-stress.ps1
   ```

With `-SkipAuthFile` the harness falls back to image-name discovery,
which can target the wrong process if multiple `agentmux-cef`
instances are running.

Pass: exits 0 with `PASS (24/24 steps)`.

Fail: exits 1, writes a full per-step failure report to
`$env:TEMP/pane-focus-stress-<ts>.log` with the log delta around
each failed step.

### Limits

- **Auto-computed coordinates are approximate.** `-CreateLayout` uses
  a static geometry model based on the fixed (50, 50, 1300, 900)
  window — they should land inside the target elements, but a
  fractional-DPI display or a frontend chrome-height change could
  miss. Override with `pane-focus-stress.targets.json` if that
  happens. (Better long-term: have the harness ask the frontend for
  each block's rect via a new service method.)
- **Pixel coordinates** still break if you resize the window mid-run.
- **Host-log only** (no sidecar log). If a failure looks like it
  lives in `agentmux-srv`, add a `-SrvLogPath` parameter — kept out
  for now to keep the harness narrow.

## `vim-freeze-probe.mjs`

Drives a **real terminal pane with real synthetic keystrokes** (CDP
`Input.dispatchKeyEvent`) and checks they survive a full-screen alternate-screen
program. Written to diagnose "vim freezes the pane", which turned out to be an
esbuild miscompile of xterm's DECRQM handler
([`docs/retro/retro-xterm-requestmode-minify-freeze-2026-09-17.md`](../../docs/retro/retro-xterm-requestmode-minify-freeze-2026-09-17.md)).

```bash
# Drive vim end to end. Discover the port first — do NOT assume 9222/9223:
node tools/tests/vim-freeze-probe.mjs --cdp-port <port>

# ALWAYS run this first. It types a plain `echo > file` with no vim involved.
node tools/tests/vim-freeze-probe.mjs --cdp-port <port> --control
```

**The control is not optional.** The first version of this probe reported
"FREEZE REPRODUCED" against a pane it had never managed to focus — a false
positive that looked exactly like the real bug. If `--control` fails, the
harness is broken and the vim result means nothing. Two harness defects were
found that way and are fixed here:

- `el.focus()` sets DOM focus but does not drive the app's focused-pane routing,
  so keystrokes reach `.xterm-helper-textarea` and are then discarded. The probe
  clicks with a real `Input.dispatchMouseEvent` instead.
- xterm.js does **not** take printable characters from `keydown` — it encodes
  only the special keys itself and takes text from the textarea's `input` event.
  So `keydown`+`char` per letter delivers real events that xterm correctly
  ignores, and only the Enter arrives. Text goes through `Input.insertText`;
  Enter/Escape keep the genuine keydown path.

Ground truth is the **file vim writes**, not the screen: the WebGL renderer
paints to a canvas that cannot be read back as text, so asserting on the
rendered frame would assert on nothing.

Other modes: `--recon` dumps the pane/block structure, `--eval <js>` evaluates
in the page, `--cmd "<shell>"` types a command into a pane, `--block <id>`
targets a specific pane.

**Find the port with [`lib/instance-discovery.mjs`](lib/instance-discovery.mjs)**, never a constant — 9222/9223
are only *preferred* values, and on a machine running several instances the
constant names whichever one won the race. Attaching to the wrong instance is
silent: it happened during this probe's own development, and clicks and
keystrokes went into an unrelated live session.

