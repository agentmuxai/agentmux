Pixel probe for the Browser pane's size tag: steps for a host run
=================================================================

Spec: `docs/specs/SPEC_PANE_ATTACHED_PANEL_SIZE_TAG_2026_12_05.md`, sections 9.3 and 10 (phase 0). Task #49237.

The question: when a Browser pane is dragged larger and smaller with a splitter, is the page's new area painted
(H1), does the tag's box lag the pane (H2), is it the wrong size at 125% and 150% (H3), or is it something else (H5).
The probe counts the frames where it is wrong. Two runs, each at 100% and 150% display scale:

- run 1: branch `jory/size-tag-probe` (current `origin/main` plus the probe only);
- run 2: branch `jory/size-tag-probe-hole` (this branch plus the earlier hole attempt, frontend only).

The script was written without a live window to try it on, so expect to fix a selector or an ffmpeg option on the
first go. A fix to the script is fine; say what you changed.

Setup (each run)
----------------
1. Build and start your own dev instance from the commit (`task dev TITLE=probe-<label>`, with its own CDP port, for
   example `AGENTMUX_CDP_PORT=9331`). Its window must be the only AgentMux window on that port, visible, not
   minimised, and nothing over it while the run takes about 10 seconds. One tab, two panes side by side.
2. Set the display scale (100%, then 150%) and start the dev instance after the change.
3. Open a Browser pane (any page) next to a second pane. `node scripts/size-tag-probe/probe.mjs --cdp 9331 --list` prints each pane's block id and rect: note the Browser pane's.
4. `node scripts/size-tag-probe/probe.mjs --cdp 9331 --block <id> --label main-100 --out <dir>` prints a page URL
   (`http://127.0.0.1:<port>/`) and waits up to two minutes. Go to that URL in that Browser pane
   (its page must be the red one, the rest of the tab a second pane); the run starts 1.5 seconds after the page
   is first requested.
5. The run: green tag, one fast splitter drag out and back (synthetic DevTools input; no real mouse or keyboard),
   an ffmpeg capture of the window's client area at 60 fps, then one JSON line.

Needs `ffmpeg` on the PATH (or `FFMPEG=<path>`), and Node with the repo's `ws` package (run from the repo root).

The result line
---------------
`frames`, `missingTag` (frames with no green box at all), `holeFrames` and `worstHole` (frames with pixels inside the
page's box that are neither red nor green: a band or a stale area), `shortFrames` (frames where the red page is smaller
than the pane's own rect: the new area is not painted; rough, one frame either way). Per-frame numbers are in
`<out>/<label>.json`.

Reading it
----------
On `main` the page is short of the pane's rect for exactly the frames the tag shows (the 32 px strip, and the page held
at its starting size while the pane grows), so `shortFrames` on main is the strip's frames by design: run 1 is the
baseline, not a finding (run 1 on Area54: 712 short frames of 999, 712 tag frames). What matters is run 2 against it:

- H1 (stale region while the pane grows): `shortFrames` well above what the hold alone explains, or `holeFrames` above
  a few, in run 2; the per-frame file shows when.
- H2 (the hole lags the pane): `holeFrames` above 1 in run 2, a band of the pane's background beside the tag, or
  `missingTag` frames inside the drag.
- H3 (wrong size at a scale): run 2 clean at 100% and not at 150%.
- Clean run 2 at 100% and 150% (`holeFrames` 0, `missingTag` only outside the drag, `shortFrames` not above run 1's):
  the hole is sound, and the change is the tag's rect alone.

Add `--shot` to a run to save one picture of the window at the far end of the drag (`<out>/<label>-peak.png`). Run 1 needs no 150% run. Stop at the first run 2 that shows H1 or H2 in frames, at a clean null, at 30 minutes of run
time, or if C: falls under 20 GB free. Send Jory one message with the result lines.

The grow-and-pause run (task #49294, the host re-clip): use `--grow --pause 1500 --shot`. The splitter moves the way that
makes the Browser pane bigger, the pointer stops at the far end for 1.5 s with the button still down (the page catches
up while it rests), and `<label>-peak.png` is taken then. A clear result is the red page filling the pane's whole new
area, with the tag's hole in the corner; a stale one is a band of the pane's background where the page has not grown to.
