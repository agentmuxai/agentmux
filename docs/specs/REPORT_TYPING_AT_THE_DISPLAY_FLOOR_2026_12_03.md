# Report: typing at the display floor

**Status:** analysis — research with measurement labs on a test machine (one null candidate, and the source of the per-stage figures below); its first fix (the window's overscan) shipped with it.
Author: Hollis@narko. Date: 2026-12-03. Basis: `origin/main` at `5ac7b4737`; a 35-minute typing log of a real session (1,957 composer keys) and the same method on three earlier releases; four stored lab traces; one alternating lab run (24,000 keys, 100 keys per second, 20 streaming panes, a real 4K 60 Hz display) whose raw trace carries Chromium's own per-stage input latency events. Nothing was run on the machine the log came from.

The requirement, in our words: a keystroke should show on screen as soon as the display allows, with no key arriving late; say how close that is today, what is left to gain, and what a 10 ms target would take.

---

## 1. Verdict

There are two different measures of "typing latency", and the answer differs.

- **(a) Key to the page's frame produced** (the app's own `key-to-paint` probe: 23 ms median today, 37 ms 95th percentile). It ends when the page has finished the frame, before the compositor, the GPU and the display.
- **(b) Key to glass** (what the person sees; Chromium's event-latency and Event Timing, which is what the slow-key log line records). It adds the engine's pipeline after the page.

1. **Our share per key is already under the target.** The key's own handler takes a median 0.4 ms, 95th percentile 1.2 ms, 99th 1.5 ms (24,000 lab keys, even with the page saturated). The target was under 4 ms.
2. **What a key waits for in measure (a) is the page's frame, not its own work.** The wait for the next frame averages 8.3 ms at 60 Hz, and the frame costs a median 20.7 ms under 20 streaming panes (13 ms in a lighter stress). **The layer pass (`PaintArtifactCompositor::Update`) alone is 11 ms of it, every frame**, whichever pane changed. Today's 23 ms is about 8 ms of wait plus about 15 ms of frame.
3. **After the page's frame, the engine's pipeline costs a measured 28 ms at 60 Hz, almost all of it waiting for the display, and it does not depend on our load.** Per stage (median / 95th percentile, from Chromium's own events in the lab trace): wait for the draw slot 11.3 / 14.4 ms, draw 2.6 / 5.5 ms, swap to presentation 13.7 / 13.9 ms, commit to activation 3.7 / 4.1 ms; the sum from submit to presented is 28.3 / 32.0 ms. The GPU's own work is only the 2.6 ms; the other 25 ms are the refresh waits.
4. **So the key to glass has a floor of about 43 ms at 60 Hz even with an idle page** (8 ms wait for the frame, about 1 ms handler, about 3 ms frame, about 4 ms commit and submit, 28 ms of refresh waits and draw). The logged slow keys (median presentation 44 ms, 9.8% of keys, logged only at 48 ms or more) are ordinary keys of this pipeline with a 13 to 20 ms page frame, not rare anomalies; a key arriving just after a frame started also pays up to one more period. The page's own share above the floor is the frame work, 5 to 15 ms.
5. **10 ms:**
   - Measure (a), key to the page's frame: reachable only on 120 Hz or faster with frame work under about 6 ms (median 7 to 10 ms); not on 60 Hz (the wait alone is 8.3 ms).
   - Measure (b), key to glass: **not reachable at any consumer refresh rate through the engine's normal path** (model in section 5, with frame work cut to 3 to 6 ms: 43 to 46 ms at 60 Hz, 27 to 30 ms at 120 Hz, 25 to 28 ms at 144 Hz). Below that only leaves the compositor's refresh waits: vsync-off presentation (tearing) or a low-latency canvas (the terminal only).
6. **The layer-count hypothesis is a null.** Cutting layers from 211 to 157 made the layer pass slower (16 ms against 11 to 12 ms), and the noise between identical arms (2.3 times) was larger than any effect. The layer count is not the driver of the layer pass.
7. **Ranked fixes** are in section 6. All are performance work and fit the beta freeze; each ships only on a measured alternating A/B.

---

## 2. Our share of the 23 ms (measure a)

| Piece | Value | Source |
|---|---|---|
| Key handler (the keydown's own processing) | median 0.4 ms, 95th percentile 1.2 ms, 99th 1.5 ms | lab, 24,000 keys (Event Timing, processing time) |
| Input delay (main thread busy before the handler) | median 5 ms on the slow keys of the real log | real log |
| The probe's own cost | 0.02 to 0.04 ms per key | the probe line |
| Wait for the next frame | 0 to 16.7 ms, mean 8.3 ms | the refresh period |
| The page's frame production | median 20.7 ms under 20 streaming panes (13 ms in a lighter stored stress) | lab trace, main-frame events |
| of which the layer pass | median 11.1 ms, 95th percentile 13 ms, every frame | lab trace |

What the composer does per key, read from the code (`composer-actions.ts`, `agent-input-history.ts`): one map write for the draft, one debounced timer for the draft's save, a check for `/` autocomplete, and one animation-frame callback per typing frame that jumps the transcript to the bottom (three layout reads). No store update, no transcript render and no network on the key path. This matches the 0.4 ms.

**Conclusion: the per-key target is met. What the key pays for is the frame it shares with every streaming pane.**

## 3. Late keys, with the engine's own stages

Reference log (a real session):
- 9.8% of composer keys are logged slow (48 ms or more; earlier releases 5.0% to 14.8%), with a presentation delay median of 44 ms among those; the same 41 to 48 ms on every release from 0.60.48 to 0.60.54.
- The frame meter shows almost every frame on time (3,816 frames with none over 33 ms in one five-minute window; 5,367 with 16 over 33 ms in the worst). So the slow keys are not slow page frames in the main.

The pipeline per key, from Chromium's event-latency events in the lab trace (key presses that reached the display, median): handler 1 to 2 ms; wait for the main thread and for the page's frame (here saturated: the lab keeps the page 90 to 100% busy, so this is the part the load makes large); commit, activation and submit about 4 ms; **wait for the draw slot 11.3 ms; draw 2.6 ms; swap to presentation 13.7 ms**. The last three do not move with load (their 95th percentiles are 14.4, 5.5 and 13.9 ms): they are the refresh waits of a 60 Hz display. The sum matches the real log: 8 ms (frame wait) + 1 + 13 to 20 (page frame) + 4 + 28 = 54 to 61 ms for a slow key with a heavy frame, 43 ms for an ideal one (the logged median of 44 is a key with a light frame).

The lab (a test machine with a real 4K display at 60 Hz, build `5ac7b4737` plus a lab-only patch, 20 agent panes all streaming, the composer at 100 keys per second for 60 s per arm, B A B A):

| Arm | Layers | Layer pass per frame (median / 95th) | Key presentation (median / 95th) | Share of keys 48 ms or more |
|---|---|---|---|---|
| B (flat layers) round 1 | 157 | 16.3 / 22.2 ms | 119 / 561 ms | 99.8% |
| A (as is) round 1 | 211 | 11.1 / 13.0 ms | 72 / 310 ms | 97.9% |
| B round 2 | 158 | 16.2 / 19.3 ms | 52.5 / 193 ms | 95.0% |
| A round 2 | 211 | 12.0 / 13.2 ms | 79 / 319 ms | 98.5% |

The stop rule needed a third lower in both rounds: not met (round 1 worse, round 2 better, B to B 2.3 times apart). The page's main thread was busy 9.0 to 10.0 s of every 10 s in all arms, so this stress is far heavier than the real session (97% of keys at 48 ms or more, against 9.8%): it is useful for the cost of one frame and for comparing arms, not for absolute key times. The held-key burst did not run, and the home had 20 panes, not 42.

What B did: the 102 layers that A had because of a "trivial 3D transform" (the tiles' `translate3d`) disappeared, and the browser listed "overlaps other composited content" for 62 to 64 layers instead; the layer pass got 35% to 45% slower. The 3D transform on the tiles is therefore not a cost to remove.

Per key in the lab's re-run census: `getBoundingClientRect` from `OneWayFlow.readRows` 8.4 to 14.6, `agent-preview-text` child-list writes 3.6 to 8.8, highlight (shiki) style writes 5.4 to 8.0. At 100 keys per second with about 30 frames per second and 20 panes, 8 to 14 per key is about one read per pane per frame: frame work, not key work; its sampled self time is small when style is clean (9 to 22 ms of 770 ms sampled in the script-heavy tasks of one arm). It matters when the read follows a write in the same frame and forces a layout (up to 37 ms of layout inside one 248 ms key-event task).

## 4. Paths below the floor (Chromium and CEF)

What each could give. The sizes use the measured stages of section 3; whether a switch reaches them is not measured.

| Path | What it does | Cost and risk | Verdict |
|---|---|---|---|
| Less painted and less repainted per frame (the layer pass is 54% of a main frame) | Shortens the page's frame, which every key waits for (measure a and b) | Needs the area owners; the cause is not the layer count, so it needs a trace of what is repainted (paint chunks per pane) | **Do first** (fixes 1 to 3) |
| Chromium vsync and frame-rate switches (`--disable-gpu-vsync`, `--disable-frame-rate-limit`) | Remove the waits for the draw slot and for presentation: up to about 25 of the 28 ms measured after the page's frame | Tearing; the GPU and the page run flat out (power, heat); not a shippable default for everyone. The app already has a diagnostics hatch (`AGENTMUX_CEF_EXTRA_FLAGS`) to A/B any switch without a build | **The one lever with a measured size for measure (b).** Measure once on a testbed host; ship only as an opt-in setting if the operator wants it |
| `desynchronized` (low-latency) canvas for the terminal renderer | Lets a canvas bypass the compositor queue and go more directly to the display where the platform supports it ([Chrome: low-latency rendering with the desynchronized hint](https://developer.chrome.com/blog/desynchronized)) | Tearing by design; the benefit depends on the platform's overlay path; no millisecond figure is published and none was measured here; the terminal's WebGL addon creates its own context, so it needs a patch; does nothing for the composer, which is a DOM text area | Candidate for the terminal only, later, own A/B |
| An input echo drawn before the full render | Not available for DOM text: the browser paints a text area in the page's next frame | Would mean drawing our own caret and text into a canvas above the text area: a parallel text renderer, with accessibility, IME and selection to keep | **Not recommended** |
| The windowless frame rate setting | None: the main window is a native Views window; `windowless_frame_rate` only applies to off-screen rendering | — | Not in play |
| DirectComposition and the swap chain | The presentation path is chosen by the engine and the driver; the app sets no such switch (the only GPU switches are the software fallback and the angle backend) | Not verified which path the display takes | Not in play |

## 5. What a faster display gives

Model. Measure (a): median = half a refresh period + frame work; 95th percentile = one period + frame work, while the frame work fits inside one period (when it does not, the page runs every other frame and the wait doubles, so a faster display gives nothing until the work is cut). Measure (b) adds the pipeline after the page: handler 1 ms, commit to submit about 4 ms, the draw slot wait (0.65 of a period, measured 11.3 ms at 60 Hz), the draw 2.6 ms, and the swap to presentation (0.82 of a period, measured 13.7 ms). The waits are scaled by the period; the draw and commit are fixed.

| Display | Period | (a) today (frame work 13 to 15 ms) | (a) frame work 6 ms | (a) frame work 3 ms | (b) with frame work 6 ms | (b) with 3 ms |
|---|---|---|---|---|---|---|
| 60 Hz | 16.7 ms | 21 to 23 ms (the real log: 23) | 14 ms | 11 ms | about 46 ms | about 43 ms |
| 120 Hz | 8.3 ms | frames overrun: about 20 ms | 10 ms | 7 ms | about 30 ms | about 27 ms |
| 144 Hz | 6.9 ms | about 20 ms | 9 ms | 6.5 ms | about 28 ms | about 25 ms |

(The (b) columns are the model; the measured 60 Hz pipeline is 28 ms and the real log's typical slow key 44 ms.) A 10 ms median is reachable in (a) on 120 Hz or faster with frame work under 6 ms, and in (b) on no consumer display through the normal path.

## 6. Ranked fixes and what fits the beta freeze

All are performance polish and fit the freeze. Each ships only on a measured alternating A/B at the same stress (the standing rule), and any change in the agent pane's scroll and resize code goes through its owner first.

What the follow-up labs (20 streaming panes, 100 keys per second) settled:
- The layer pass is about 12 ms for a 16,000-element page and 0.5 ms with 19 of the 20 panes hidden. It does not change when the other panes' streams are frozen (11.9 ms), so a yield or a slower flush cannot shorten it.
- No single style family is the driver. Nulls: `contain` and `content-visibility` (11.8 ms), `opacity` (14.0), `overflow:hidden` to `clip` on 3,421 elements (10.2, inside the drift), the per-row `transform`: removing the rows' transform with `transform:none` gave 6.4 ms but placing rows and placeholders with `top` instead (1,100 to 1,300 transform nodes gone) left it at 11.8 to 13.0 ms, so that drop was rows piled at the top, not the nodes. The baseline itself drifts about 20% between identical arms on that machine.
- What the layer pass follows is how much content the page carries. So the fix is less DOM per pane, built in code and measured.

The element budget of one pane (20-pane lab, about 770 elements each): a collapsed tool block is 9 to 12 elements and its panel body is already not mounted while collapsed (read in `tool-block-state.ts`; counted in a render of the real component), 23 virtual rows plus the live tail's 12 are mounted, and the window mounts 5 rows or 600 px past the view on each side, whichever is wider, plus up to 80 placeholders within 2,400 px (37 a pane).

| # | Fix | Why | Expected gain | Area owner |
|---|---|---|---|---|
| 1 | Fewer mounted rows per pane: the window's overscan scaled down (600 px to 300 px, 5 rows to 3), the placeholders cover what is beyond | The mounted window is several times the visible rows in a tiled pane; the placeholders are the safety net for a fast scroll or a growing viewport | The layer pass follows content: about one tenth to one quarter fewer elements a pane; unmeasured | Agent pane virtualisation (`agent-pane-layout/types.ts`; owner first) |
| 2 | A smaller placeholder band (2,400 px / 80 to 800 px / 24) | 37 placeholders a pane, each with its own containment and transform | A few percent of the elements; removing their transform alone gave 17% to 18% in both rounds, inside the drift | Agent pane virtualisation (`skeleton-band.ts`) |
| 3 | Anything else the class census names as mounted but not visible: the live tail of 12 rows, the pane's header and chrome (about 100 elements) | Census | Unmeasured | Agent pane, pane chrome |
| 4 | A streaming pane yields a frame after a keydown | Already done in the scheduler (one pane a frame while typing; `stream-scheduler.ts`); the lab shows frozen streams leave the pass unchanged | None for the layer pass; kept for the stream's own work | Agent pane |
| 5 | No forced layout in the typing frame | Layout inside key tasks: 84 to 112 ms of layout self time in the 8 script-heavy tasks of one arm; reads are cheap when style is clean | Tail only | Agent pane |
| 6 | One measurement of vsync-off presentation (existing flag hatch, one arm on a testbed), shipped only as an opt-in | Up to 25 of the 28 ms after the page's frame are refresh waits | Up to about 20 ms off (b) at the price of tearing; unmeasured | Shell and settings |
| 7 | `desynchronized` terminal canvas | The compositor's waits, for the terminal only | Unmeasured | Terminal |
| 8 | 120 Hz or faster display for the person | Section 5 | (a) to 7 to 10 ms once the frame work is cut | The person |

## 7. Decisions

1. Which measure is the target: (a) key to the page's frame (23 ms today; 11 to 14 ms reachable on 60 Hz, 7 to 10 ms on 120 Hz or faster) or (b) key to glass (about 45 ms today; about 43 ms is the floor on 60 Hz)? Recommended: (a) as the app's own target, reported with (b) beside it; say plainly that 10 ms to glass is not possible on a 60 Hz display.
2. Fixes 1 and 2 (less DOM per pane) are built and A/B-ed on a testbed host, one arm each,. Recommended: yes; ship only on a win beyond the 20% drift.
3. Should vsync-off presentation be measured once (fix 6), and offered as an opt-in if it works, knowing it tears? Recommended: yes as one arm, because it is the only lever on the 25 ms of refresh waits; do not make it the default.

---

Agent: Hollis@narko
