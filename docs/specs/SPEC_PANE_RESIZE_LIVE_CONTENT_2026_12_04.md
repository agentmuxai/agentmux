# Pane resize: content that follows the border

**Status:** active — S1 built in PR #9084 (Jory@narko, 2026-12-04, task 49226); S2 (heavy measured, not named by view kind) and S3 (the transcript, task 48765) are not built. RCA with measurements, and a design. Ships with the PR of S1.

The doc corrections it calls for are listed in `REPORT_PANE_RESIZE_DOC_AUDIT_2026_12_04.md`.
Evidence files: Jory's workspace, `rca-resize-lag/` (frames, per-frame numbers, the lab's JSON, the lab scripts).
Code read at origin/main 28dcc6f.

## 1. What the operator sees

Two phases of one recording (2026-12-04 15:24, 14 s, 4K, 30 fps), same tab (Agent picker, CPU, Swarm, Editor, Shortcuts):

1. **Dragging a splitter between two panes.** The border and the headers follow the pointer. The content does not:
   it stays at the old size, then jumps. In between: a black strip where a pane grew, a CPU chart drawn into part of its
   pane, a Shortcuts grid that has re-flowed beside an Editor that has not. After a pause everything snaps.
2. **Dragging the window's edge.** Every pane's content follows every frame, consistently, no stale area.

The operator's reading: "it is not performance but design".

## 2. The history, from the record (nothing here is new work; it is what was already written down)

| When | Who / where | What |
| --- | --- | --- |
| 2026-09-24 | `SPEC_WINDOW_RESIZE_NO_PAINT_DELAY` §4.5 | The rule: "A resize handler must never gate **painting** behind a trailing debounce." Timers are for side effects that leave the renderer (IPC, PTY, persistence). Scoped by its text to window resize. |
| 2026-11-24 | PR #8159 (Jory) | Bodies had been held for the whole drag ("stale content on screen for the whole drag"); now they re-lay out on one shared 120 ms clock. Browser pages follow on the same tick. Only the resized panes are held. |
| 2026-11-25 | operator, task #48711 | "when I resize the window, moving the mouse when clicking down is very smooth, but when resizing the pane, it is slow and waits for the repainting ... can the pane resize make the same as the window resize?" |
| 2026-11-25 | PR #8386, #8393, #8411 (Jory) | The 120 ms timer made 100 ms frames on a crowded tab (median frame 50 to 66 ms). Replaced by one rAF loop: one body per frame, never in a late frame, on a pause (80 ms) or after **500 ms**. Agent panes made heavy by view kind: pause or 2 s. PR #8386 lists the cost as "Not checked": "a body can show its old size for up to 500 ms ... (it was 120 ms)". |
| 2026-11-27 | operator, task #48765 | "i like the smooth pane resize that we got deliveried, it is very good. but can the content update faster (as fast as possible) while keeping the pane border drag smooth?" |
| 2026-11-27 | PR #8426, #8439 | Measure-only `[perf] border-content` line (how far behind each view's body was) and the catch-up cost. |
| 2026-11-27 and 28 | #48765 notes, `SPEC_AGENT_TRANSCRIPT_CATCH_UP_FITS_A_FRAME_2026_11_28` | 13 real-mouse drags on a heavy 20-pane window (10 transcripts of 120 turns): content "in a continuous drag, no body catches up at all"; a catch-up is one frame of 33 to 117 ms. The task was held for the operator's "looks good" on that spec, which covers the agent transcript only. |
| 2026-12-04 | the recording above | The same lag on a light tab. |

What the record does not contain: any reason that 500 ms was chosen over the 150 and 250 ms that were tried on 2026-11-25
(Jory's lab files `drag-perf-pace150.json` and `drag-perf-pace250.json`: frames p50 16.7 ms, p95 33 ms, one frame over
50 ms per drag, on the heavy tab; no cost to the border was recorded). The 500 ms went in with the "Not checked" note above and stayed.

## 3. Measurements

Source E1 is the recording. E2 is the operator's own host log (installed 0.60.56, three drags on 2026-12-04). E3 is a
lab run for this spec (section 3.1). E4 is the 2026-11-25 lab and the #48765 heavy-window run. All figures below are
as measured; none is derived.

**E1. The recording** (per-frame mean absolute difference between consecutive frames; "frozen" is a frame with no change):

| | frames | duration | changed | frozen | longest frozen run |
| --- | --- | --- | --- | --- | --- |
| splitter drag | 36 to 206 | 5.7 s | 143 | 28 (16%) | 8 frames, 266 ms |
| window resize | 250 to 376 | 4.2 s | 121 | 6 (5%) | 1 frame, 33 ms |

**E2. The operator's log lines** (`[perf] border-content`, three drags): a catch-up arrived 423 to 455 ms behind its frame
(Swarm and Tower: p50 455 and 479 ms; an agent pane: 423 ms and, in another drag, 106 ms). Each catch-up cost the frame
after it **17 ms** for Swarm and Tower (an ordinary frame) and 17 to 33 ms for the agent pane. The border's lag was p50 25 ms.

### 3.1 The lab (E3)

Question: on this tab, can the bodies catch up much more often without hurting the border? Decision: whether the pace
should follow measured cost. Build: my own off-screen `task dev` of origin/main 28dcc6f plus the Browser-series line
(unrelated to resize), port 5303, a tab of Agent picker, CPU, Swarm, Editor, Shortcuts, a browser page and three scripted
agent panes. Input: CDP pointer events (nothing on the real mouse). One border (the one between the picker and the rest),
3 drags per arm of 150 moves in 2.4 s. Wall time about 25 minutes including a failed first attempt (below).

| arm | content catch-ups per drag | how far behind (p50 / worst) | cost of a catch-up (frame after) | border lag p50 / p95 / late over 50 ms | frames over 50 ms |
| --- | --- | --- | --- | --- | --- |
| pace 500 (today) | 6 per view | 512 ms / 528 ms | 17 ms | 14, 15, 14 / 23, 24, 21 / 1, 1, 0 | 1, 0, 0 |
| pace 16 | 81 to 84 per view | 30 ms / 56 ms | 17 ms | 15, 16, 15 / 24, 24, 23 / 0, 0, 0 | 0, 0, 0 |
| window resize (viewport steps, same tab) | not applicable | not applicable | not applicable | not applicable | 1, 0, 0 (worst frame 100, 50, 50 ms) |

Reading: with the pace at 16 ms the content is 17 times fresher (512 to 30 ms), costs the same single ordinary frame per
catch-up, and the border is no worse (p50 within 1 ms, p95 within 2 ms, no late draw in three drags against two). The
window-resize arm is not smoother than the pace-16 splitter drag on this tab.

What the lab does not show (stated so it is not read as shown):

- **Agent panes.** Only Swarm and Sysinfo (the CPU chart) caught up mid-drag in the pace-16 arm; no agent-view line appeared,
  which is what the code says should happen (heavy by kind, section 4.3). A fourth arm to allow agent bodies to catch up
  was run twice and is **invalid**: after a page reload the lab window had a different layout and the drag moved a border
  that holds no pane, so every view reported 0 catch-ups and "behind at release 0". No conclusion is drawn from it.
- **A heavy tab.** The lab tab has no 120-turn transcripts. For that, E4.
- **The real mouse, macOS, Linux.** Not run.
- The lab's first attempt failed for a reason worth recording: the on-screen window was covered by other windows, the
  renderer did not draw, and every synthetic mouse event waited exactly 5 s for its acknowledgement. Labs run on an
  `AGENTMUX_TEST_OFFSCREEN=1` build (the run skill's 3c).

**E4.** Heavy tab, 2026-11-25 lab (3 agent panes with 120-turn transcripts, 2 terminals, a browser, a Kanban): pace 150 and 250
gave frames p50 16.7 ms, p95 33 ms, one frame over 50 ms per drag, worst 50 to 67 ms, against 0 to 1 at 500. Heavy window
(#48765, real mouse, 20 panes): border lag p50 32 to 36 ms, 1 to 5 late frames per drag; an agent catch-up costs one frame of 33 to 117 ms.

## 4. Root cause

The splitter drag's content is held on purpose, and what it is held to is a number that was never tuned to what it costs:

1. **A trailing timer gates painting.** `pane-body-hold.ts`: a held body paints at its starting size until the
   pointer pauses 80 ms (`DRAG_PAUSE_MS`) or 500 ms pass (`DEFAULT_DRAG_REFRESH_MS`). That is the pattern the
   2026-09-24 spec's section 4.5 forbids for window resize, and its own comment records no exemption. Window resize
   (`onContainerResize`, `layoutResize.ts`) has no hold and lays bodies out per frame, which is why phase 2 is smooth.
2. **One pace for every body, not set by cost.** The clock measures what a catch-up costs the next frame
   (`noteFrameGap`, `heavy`), but only to demote a body, never to let a cheap one go faster. Lab: a catch-up costs
   17 ms, an ordinary frame, for the bodies that did catch up, and they waited 512 ms.
3. **Heavy by view kind.** `HEAVY_VIEWS = {agent}` (`:30`) puts every agent-view body, a 120-turn transcript or the
   empty agent picker alike, on pause-or-2-s. The comment that justifies it (`:97-98`) names "a long transcript". In a
   continuous drag a heavy body never catches up (#48765 measured 1 to 3 s behind at release), so the picker in the
   recording stayed at its old width for the whole drag. This follows from the code and from #48765; the lab did not
   measure the picker's own catch-up cost (3.1).
4. **One body per frame.** Bodies are serialised, so a tab with several cheap bodies refreshes them in turn, and a
   single frame mixes old and new sizes (the Shortcuts and Editor panes in the recording).
5. **The cause is recorded nowhere.** The hold's header names no spec; the only PR text that states its cost is a
   "Not checked" line; the 150 and 250 ms lab results were never written down.

It is design, as the operator said: the hold's pace is a constant chosen conservatively on a heavy tab and applied to a
light one. It is also performance for the one body that is really heavy; the two are different bodies.

## 5. Design

The border stays exactly as smooth as today (the gate: border lag p50 and p95 and late count no worse on the same drag;
no catch-up frame over 33 ms). Three steps, each with its own evidence:

**S1. Catch up on measured cost, not on a fixed pace (evidence complete for light bodies).**
A body whose last catch-up cost the frame after it no more than one ordinary frame (the `frame-after` figure the clock
already records, with a margin: `CHEAP_FRAME_MS` = 24 ms, under the 28 ms that makes a frame late) catches up on every
frame its size has changed, as a window resize lays it out. As built: a body that has not caught up yet in this drag is
tried once, on the first frame its size has changed, and that catch-up's cost says which it is (cheap: it keeps following;
over 24 ms: back to the present pace; a late frame: the existing `heavy` demotion to pause-only, unchanged). The state is
per drag. A "quick" round (cheap or untried bodies) runs between the pace's rounds and does not move the pace's clock or the
browser pages' tick. The shared "one body per frame" round stays as the guard for a tab of many bodies. **Follow-up (macOS look check of PR #9084, nine panes):** one body per frame made six light panes a ring of six frames, so cheap bodies now share a frame, a group that makes the next frame late is halved (no body is blamed for it), the pace's round leaves the cheap bodies to the quick rounds, and a body called heavy by one late frame is cheap again after a quiet catch-up (agent panes stay heavy by kind until S2). Lab: 512 to 30 ms, border no worse.
Expected: the recording's CPU, Swarm, Shortcuts and Editor panes follow within about two frames.

**S2. Heavy is measured, not named (evidence for the rule exists; the picker's cost needs one measurement).**
Remove `HEAVY_VIEWS`. An agent body begins on the existing pause-only pace, is promoted by S1 after its first cheap catch-up
(the empty picker, or a short transcript), and stays demoted if a catch-up makes a frame late (a long transcript, as #48765
measured 33 to 117 ms). Needs, before merge: the border-content line on a tab with the picker and one with a 120-turn
transcript, from a testbed host (Area54, real mouse).

**S3. A heavy transcript that fits a frame (already specified).** `SPEC_AGENT_TRANSCRIPT_CATCH_UP_FITS_A_FRAME_2026_11_28`
stands unchanged; S1 and S2 do not depend on it and do not make it unnecessary.

Not proposed: removing the hold (#48711 measured median frames of 50 to 66 ms on a heavy tab when every held body laid out together); browser
pages (they catch up on the same tick today; their own change is in `SPEC_PANE_RESIZE_BADGE_AND_DRAG_LAG`).

## 6. Acceptance

- Same lab, same arms, built from the change: content behind p50 under 50 ms for light bodies; border lag p50 and p95,
  late draws and frames over 50 ms no worse than the pace-500 row above.
- A heavy tab (the 2026-11-25 one, or Area54's 20-pane window with real mouse): border lag and late count no worse than
  today; agent bodies behind at release no worse; no catch-up frame over 33 ms outside the demotion.
- A new recording of the operator's tab, measured as E1: the splitter phase's frozen-frame share and longest run
  within a factor of 1.5 of the window-resize phase.
- Unit tests: a body is promoted after a cheap catch-up and demoted after a late frame; a heavy body never delays a light one;
  the hold still drops on release; the `[perf] border-content` line keeps its fields.
- macOS and Linux look checks (visible change), as the workspace rule.

## 7. Out of scope

The size badge over a browser page; the native pane resize architecture; the window-resize path (it is the reference).
