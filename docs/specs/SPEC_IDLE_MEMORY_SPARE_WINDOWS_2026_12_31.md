# Spec: less memory when AgentMux is doing nothing

**Date:** 2026-12-31
**Status:** proposed — approved; nothing shipped yet, built one fix at a time
**Continues:** [PLAN_MEMORY_BUDGET_CLOSE_THE_GAP_2026_10_18](PLAN_MEMORY_BUDGET_CLOSE_THE_GAP_2026_10_18.md). This is its next step, not a second plan; §6 says where that plan stands.

## 1. Goal

With one terminal open and nothing else going on, AgentMux holds **at least 220 MiB less on Windows and Linux, and 280 MiB less on macOS**, than 0.60.105 does on the same computer. With five terminals open it holds **at least 220 MiB less on Windows and Linux, and 330 MiB less on macOS**. Nothing a person uses goes away; some windows open more slowly the first time (§4). §8 says what decides "met".

Fixes 1 to 3 (§5) meet this except for five terminals on macOS:

| Five terminals, MiB | Windows | macOS | Linux |
|---|---:|---:|---:|
| 0.60.105 | 995 | 844 | 709 |
| After fixes 1 to 3 (by subtraction) | 763 | 570 | 488 |
| Saved, against the goal | 232 of 220 | 274 of 330 | 221 of 220 |

**macOS stays about 55 MiB short.** What is left over is mostly the GPU process, which grows from 148 MiB with one terminal to 180 with five. Fixes 5 and 6 could give up to 50 MiB of the 55. The GPU process work (§5, last part) would have to give the rest or, if 5 and 6 give little, nearly all of it; **how much it can give is not known**, because what fills it has not been measured on a real screen.

## 2. Where the memory is

AgentMux 0.60.105, one terminal, about 90 s after the start. One run per system: Windows in a virtual machine without a graphics card (private bytes), macOS on an Apple M1 with the window off-screen (physical footprint), Linux (proportional set size). The three measures differ, so compare a column with itself only. GPU figures are likely to differ on a real screen.

| MiB | Windows | macOS | Linux |
|---|---:|---:|---:|
| **Three hidden spare windows** | **235** | **281** | **226** |
| Main window | 116 | 114 | 141 |
| GPU process | 125 | 148 | 81 |
| Browser process and launcher | 57 | 103 | 6 + not readable |
| Server (srv) | 48 | 47 | not readable |
| Network, storage and audio processes | 36 | 81 | 74 |
| One more, unnamed renderer | 15 | 26 | 16 |
| Zygotes and AppImage runtime | | | 62 |
| The terminal's shell | 69 | 2 | not counted |
| **Total** | **700** | **802** | **606, plus about 107 for the two not readable** |

- **The spare windows are the largest cost.** AgentMux keeps two hidden windows ready for a new window or a tear-off (`POOL_TARGET_SIZE`) and one for a floating pane (`PANE_POOL_TARGET_SIZE`). Each is a whole copy of the app: a renderer with about 340 DOM nodes and 15 MiB of JavaScript heap, 75 to 95 MiB in all.
- On Windows the spares' private working set (what Task Manager shows) falls to under 20 MiB each after a few idle minutes; their committed memory stays near 80 MiB each. On macOS the footprint stays.
- **A second terminal and the ones after it cost little beyond their shell:** five terminals against one adds about 10 MiB each in AgentMux's own processes on Windows and macOS, and nothing measurable on Linux. A Windows PowerShell adds about 65 MiB of its own.
- **An idle agent pane** added under 10 MiB on Windows (no agent started in it) and 45 MiB on macOS (with a stand-in program as the agent, 15 MiB of that its own). A real agent CLI and its MCP server are outside this spec: about 80 MiB per agent on one macOS reading.
- **Growth over hours was not measured** for this spec. Renderer growth is covered by the recycle governor (§6); the server has been seen at over 200 MiB after a day of use on Windows.

## 3. What is used before anyone opens a browser pane, and what could wait

Nothing is loaded for browser panes in particular: a browser pane is a view of the same engine. What is running before one opens, and could wait:

| Could wait until needed | Windows | macOS | Linux | Needed when |
|---|---:|---:|---:|---|
| The unnamed renderer (likely the engine's own spare; confirm first) | 15 | 26 | 16 | a new renderer starts, e.g. the first browser pane |
| Audio process (up to; some moves into the browser process) | 8 | 24 | 29 | sound: voice input, a played file, a web page |
| On-device model process (seen after 6 minutes, Windows) | 11 | | | never: AgentMux does not use it |

The network and storage processes cannot wait: the app itself is loaded and kept through them. The spare windows are not for browser panes.

## 4. The spare windows: what they buy

A window taken from a spare opens in 150 to 650 ms. Without one, a floating pane took 0.5 to 1.9 s on Windows ([the warm-pool spec](SPEC_WINDOW_OPEN_LATENCY_AND_WARM_POOLS_2026_10_13.md), measured 2026-10-13). A cold new window now uses the same cache as a floating pane, so the same range is expected; it was not measured again, and macOS and Linux cold times were never measured. The cold path already exists and runs today whenever the spares are gone: at critical memory pressure, and when they are used up.

So the trade is: **about 75 to 95 MiB per spare, against roughly half a second to a second and a half on a window that is opened without warning.** Tear-off is where it shows most, because the person is dragging.

## 5. Fixes, largest return first

Each is one small pull request, measured before and after (§8).

| # | Change | Saves (Windows / macOS / Linux) | What the person loses |
|---|---|---|---|
| 1 | Keep one spare window instead of two. It is already refilled right after it is used. | 78 / 95 / 76 | A second new window or tear-off within a few seconds of the first opens cold. Closed windows are still kept for reuse, up to three in all. |
| 2 | No floating-pane spare until there is a sign one is wanted (the pointer on "Open in Floating Pane", or the start of a pane drag). Close it again after 10 idle minutes. | 78 / 96 / 76 | The first floating pane after a quiet spell can open cold. |
| 3 | The same for the last window spare: fill it on the start of a tab or pane drag, the pointer on a "new window" entry, or the shortcut's first key; close it after 10 idle minutes. | 78 / 90 / 76 | The first new window or tear-off after a quiet spell can open cold, up to about 2 s. |
| 4 | Turn off the engine's on-device model process. | 11 / 0 / 0 | Nothing. |
| 5 | Identify the unnamed renderer; if it is the engine's spare, turn it off. | 15 / 26 / 16 | The next new renderer starts a little more slowly. |
| 6 | Run audio without its own process, if voice input and playback are unharmed. | up to 8 / 24 / 29 | Nothing intended; needs a try of voice input and media on each system. |

**Fixes 1 to 3 together meet the one-terminal goal; 1 and 2 alone do not** on any system (about 150 to 190 MiB).

**Decided: no spare window is kept while idle.** One is made only when it looks wanted, and **the window's frame shows at once**: on a tear-off, a new window or a floating pane with no spare, the frame appears immediately and the content follows. How soon a cold window can show one has not been measured. If the first try (fix 2) cannot show the frame at once, **no spare is kept by default all the same**: work stops there, the wait and the memory are measured on each system, and what to do is decided on those figures. Keeping one spare misses the goal on all three systems:

| One spare kept, MiB | Windows | macOS | Linux |
|---|---:|---:|---:|
| What it holds | 78 | 90 to 96 | 76 |
| Saved with one terminal, against the goal | about 156 of 220 | 191 of 280 | 152 of 220 |
| Saved with five terminals, against the goal | about 154 of 220 | 184 of 330 | 145 of 220 |

The goal is then **not met on any system**, and fixes 4 to 6 do not close it: at their best they add 34, 50 and 45. A window spare does not serve a floating pane, or the reverse, so if neither can show its frame at once, two stay and the saving is only fix 1's (76 to 95).

- The sign-based filling in fixes 2 and 3 is the new part. A drag usually lasts about as long as a cold window takes, but that is an expectation; the first try of fix 2 measures the wait and whether the frame shows at once, and fix 3 follows only if it does.
- The rules at critical memory pressure stay as they are.

### Not in the first round, because what fills them is not known yet

- **Main window (114 to 141 MiB)** and **GPU process (81 to 148 MiB).** Each needs an allocator-level memory dump on a computer with real graphics before a fix is named. The GPU process has its own spec: [SPEC_GPU_PROCESS_MEMORY](SPEC_GPU_PROCESS_MEMORY_2026_10_13.md). With five terminals on macOS the GPU process (180 MiB) matters more.
- **Server (about 47 MiB at start, far more after long use).** Track E of the plan.

## 6. Where the earlier plan stands

| Track | State | Gain seen |
|---|---|---|
| A. Measurement and a CI gate | Memory lab and a Windows soak job built; the job is started by hand and only reports. | |
| B. Recycle an idle window's renderer | Built: reload keeps everything, a command, and the governor. | 175 to 190 MiB right after; the window fills again while agents work. |
| C. Put hidden panes to sleep | Browser panes: built. Agent panes' rows: proposed, not built. | About 550 MiB for seven browser pages. |
| D1. Terminal WebGL | A closed terminal releases its context. Limiting it to visible terminals and capping the atlas: not built. | |
| D2. GPU process on Windows | Specified, not built. | |
| E. Server under 90 MiB | The server logs what holds its memory. The target is not met after long use. | |

The renderer fixes 1 to 3, 7 and 8 of [PLAN_RENDERER_MEMORY_FIXES](PLAN_RENDERER_MEMORY_FIXES_2026_10_12.md) shipped. Item 3 there chose to keep the spares at "Warn" pressure, for speed; fixes 1 to 3 here revisit how many are kept when nothing is happening.

## 7. What is not changed

No working-set trimming, no JavaScript heap caps, no flag that trades correct drawing for memory. No change to what survives a restart, to message delivery, or to any pane's content.

## 8. How it is measured

**What decides "met":** the starting benchmark run again, with the same script, on the same computers, at least three times each, with one terminal and with five. The readings below are for checking what each fix gains; they do not decide it.

- The process tree by type, as in §2, on the same computer, installed or packaged build, own data folder and channel: one terminal and five terminals, at 90 s and after 6 minutes, **three runs** each before and after every fix. On Linux the two unreadable processes are given as their unshared memory and marked.
- The time to a usable window for: new window, floating pane and tear-off, with and without a spare, three runs each, on all three systems. This is what the fixes give up, so it is reported with every memory figure.
- One try by hand of dragging a tab out, on each system, before fix 3 merges.
