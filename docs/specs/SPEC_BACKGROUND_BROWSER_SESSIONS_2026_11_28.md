# Spec: Background browser sessions: an agent drives a browser with no visible pane, with full-page and canvas access and the same approvals

**Date:** 2026-11-28
**Author:** Loap@narko
**Type:** Spec (task #48771; the build is #48772 and starts after the operator approves this)
**Status:** active — approved 2026-11-29; built in the steps of section 7. Step 2, first part, in PR #8522: `Browser open` with `visible: false` opens the pane as a floating window placed above every display (the window keeps its size; the host does not pull it into a work area), recorded in the opener registry as a background session; at most 2 per agent and 6 per machine, under the open rate limit; `Browser list` and `Browser show` (moves it into the work area on the right, its page stays live); the strip in the agent's pane names each background session by its page, with a Show button. Windows and macOS only so far (checked live on each: the page loads and draws while the window is parked, and Show brings it into view): a Linux window manager (checked on openbox, which moved the window onto a screen) may not keep a window above every display, so `visible: false` is refused there with a reason until another way to keep it hidden is built. `Browser hide` (a floating browser pane the agent opened goes back above every display and counts against the caps again) and the Audit rows for a session's open, show and hide (the agent, the pane and the site) follow in the next PR. Closing rules are built: a session closes when its agent is stopped (before the Stop docks the agent's floating panes), when the agent's transcript has not been written for an hour (checked every minute), and when the app restarts (the ones the last run left close shortly after srv starts); each close writes an Audit row naming the agent, the site and the reason. What an agent does in a session (navigate, back, click, fill, select, check, key, upload, hand-off and the rest the pane's Log records) writes an Audit row naming the agent, the step, how it went (allowed, approved, declined, refused) and the site, never a typed value, a label or a refusal's reason. A committing click, a hand-off or any other question to the person in a session shows the session first (the card is the pane's own banner, where the person can see it, rather than a second card in the agent's pane), and a click whose session cannot be shown is refused at once with the reason instead of waiting unseen. `UI` `screenshot` takes `full_page` or a `region` (x, y, width, height in the page's CSS pixels) for a browser pane's own page: the page beyond the viewport in one image (the viewport's own width, cut at 8000 CSS pixels tall, and the answer says so), taken with the viewport made as tall as the page for the length of the capture, so the secret fields are found, and blacked out, in the layout that is captured (checked live on a long page, scrolled and not, with a field below the fold and one fixed to the viewport's bottom); the view and the scroll are put back afterwards; refused while the pane is zoomed. `Browser` `scroll` (`dy` and `dx` in CSS pixels, or a `ref` to bring into view) turns the wheel over the middle of the page, so a page that loads more as it scrolls does, and answers with where the page is and how much lies above and below (checked live on a background session). Not yet built: a canvas by handle (with `scale`), canvas click and drag.
**Requested by:** the operator (2026-11-27): can agents use browsers without a browser pane, today in code and as a feature; AgentMux should know what it supports and what is actually possible, including the whole canvas, without a visible browser pane.
**Area:** browser panes
**Related:** `SPEC_STREAMED_BROWSER_PANE_DEMO_2026_11_15.md`, `SPEC_SIGN_IN_BROWSER_PERSON_DRIVEN_SCREEN_MODE_2026_11_22.md`, `SPEC_AGENT_BROWSER_CONTROL_2026_04_17.md`, `SPEC_BROWSER_PANE_HIBERNATION_2026_10_20.md`, `SPEC_AGENT_OWN_BROWSER_PROFILE_2026_11_04.md`, `SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22.md`, `SPEC_BROWSER_PANE_ALLOWED_ORIGINS_2026_10_09.md`.

How to read the marks. **Verified** means a survey read the line in the code at `origin/main` (2026-11-28) and a file is named. **Inferred** means it follows from code or from what Chromium documents, and nothing ran. **Measured** means a recorded spike or report gives the number (named). **Not looked at** means nobody read it. Nothing in this spec was measured for a background session, because none exists.

## 1. Where things are today

- **Every `Browser` session is a pane.** `Browser open` creates a browser block; every action finds the page through a block: a live popup window, a live browser pane, or a block that exists in some window's page (`crates/cef/src/browser_api/resolver.rs:81-125`); anything else answers `UNKNOWN_BLOCK_ID` (`:155-160`). Verified. No code path creates a session without a block.
- **A pane need not be seen.** A pane in a hidden tab, a floating pane, and a hibernated pane (woken first, `browser_hibernation.rs` `ensure_awake`, 30 s wait) all take actions. Whether a hidden-tab or off-screen pane renders pixels for a screenshot is **inferred**, not run: the capture route has no visibility test (`crates/cef/src/browser_api/routes.rs:334-496`).
- **Hibernation** (`frontend/app/view/browser/hibernation.ts`, 30 s tick, default 30 min hidden) sleeps a pane's renderer and keeps the pane. It is decided by the window, so it does not apply to anything without a window. Verified for the policy; the last part inferred.
- **No CEF windowless (off-screen) mode is switched on.** `windowless_frame_rate: 60` is set in two places (`crates/cef/src/app/mod.rs:1235`, `crates/cef/src/browser_pane/creation_views.rs:226`) but no windowless setting or render handler exists in `crates`. `SPEC_AGENT_BROWSER_CONTROL_2026_04_17.md` §Option B described it for z-order and did not choose it. Verified absent; inert field inferred.
- **A headless Chromium exists in srv for the streamed browser pane** (`crates/srv/src/server/streamed_browser/`): `--headless=new`, `--remote-debugging-pipe`, one process per srv started on the first pane and stopped 60 s after the last, at most 4 panes, one profile for the whole srv, opt-in by `AGENTMUX_STREAMED_BROWSER` (`chromium.rs:15-95`, `mod.rs:52`). It streams JPEG frames to a person's web UI and has its own input protocol; the `Browser` tool does not use it. Verified.
- **A second streamed mode, screen mode** (Xvfb, a window manager and Chrome, Linux only: `streamed_browser/screen/session.rs:104-142`), is for a person signing in. Its spec (R1) forbids any automation attach, so an agent cannot drive it. Spec text verified; the Chrome argument list was not read, so R1 in code is **not looked at**.
- **The hosted browser build (#48025)** is not in the repository (nothing in `docs/` or `crates/` names it). **Not looked at.**
- **There is no list of an agent's browser panes** and no `Browser list` action (`crates/mcp/src/tool_schemas.rs:61`; `app_api/agent_io.rs:235` lists agent panes only). Verified.
- **Corrections to how the approval and the Log are described in the request.** A committing click's approval card is a banner in the *browser pane* (`BrowserAttentionBanner`, `frontend/app/view/browser/browser-view.tsx:266-270`, state in block meta `browser:attention`), not in the agent's pane; the pane is locked while it waits, and the wait is 10 minutes (`browser_click_approval.rs:31`). The per-pane action Log is in the browser pane's header (`browser_actions.rs`, an in-memory ring of 200, the newest 50 mirrored to `browser:actions`). Verified. A banner nobody renders would wait out the 10 minutes unseen (**inferred**: `browser_attention::raise` needs no window).
- **The Audit has almost no browser rows.** Only downloads (`browser_dialog.rs:174-192`) and standing-permission allows (`browser_permission.rs:136-150`) write one; clicks, navigations and fills write none (grep). The Audit ring is 100 entries, in memory with a file. Verified.
- **Caps today:** none on the number of CEF browser panes per agent or per machine (not found); 4 floating panes per agent (`MAX_FLOATERS`); 8 incognito jars; 4 streamed panes per srv. Verified.

## 2. What an agent can do, per capability

Columns: today with a pane; today with no pane; what this spec makes possible with no pane. "Via" names the tool that carries it.

| Capability | Today, with a pane | Today, no pane | With a background session (this spec) |
|---|---|---|---|
| Read the page: snapshot, find | Yes (accessibility tree, refs; `find` returns at most 20; `act.rs:772-873`). There is no `text` action. Verified | Impossible: no block | Same calls, same limits (step 1) |
| Click and fill by handle | Yes (`routes.rs:610-628`, `Input.insertText`); a committing click waits for approval. Verified | Impossible | Same, approvals in the agent's pane (step 2) |
| Screenshot of what is drawn | Yes, through `UI screenshot` of the pane: `Page.captureScreenshot` from the surface, clipped to the pane frame, PNG or JPEG, no scale option (`ui_handlers.rs:252-340`, `routes.rs:334-496`). Hidden-tab behaviour inferred | Impossible | `UI screenshot` of the session; whether a never-shown session draws is the first thing the spike answers (§3) |
| Whole page beyond the viewport | **No.** No full-page capture anywhere on this path (grep). Chromium offers it (`Page.captureScreenshot` with `captureBeyondViewport`, inferred) | Impossible | `full_page` on the screenshot (step 3) |
| A canvas's pixels (as drawn) | Only inside a screenshot. No script read (`toDataURL`, `getImageData`: none in `crates`) | Impossible | A canvas-only capture (step 3, §5) |
| A canvas's data at full resolution | **No.** | Impossible | A clipped capture scaled to the canvas's own width and height, with no script run in the page (inferred from Chromium's clip and scale; step 3) |
| Click or drag inside a canvas | **Refused** at a point with no handle: "nothing at that point can be clicked or filled by reference (plain text, a picture or a canvas): hand the step to the person with handoff" (`locate.rs:214`). A single-point click exists (`click_at`, `act.rs:496-503`, left button); there is no drag. Verified | Impossible | A point click and a drag, each behind an approval card that shows the point (step 4) |
| Scroll, wheel | Not exposed (`mouseWheel` appears only in the streamed browser's protocol). Verified | Impossible | Scroll by page or by element, not an approval (step 3) |
| Sign-in, codes, captcha, payment | Hand-off and `signin` (`browser_tool.rs`, `browser_signin.rs`); the value never returns | Impossible | Every hand-off reveals the page first (§4) |
| Approvals | Committing click (a submit, or a name such as Send, Pay, Delete, Confirm; payment always asks, even with a grant) waits; file inputs refused; standing grants and time-limited bypass (`act.rs:508-514`, `browser_bypass.rs:593`, `browser_standing.rs`) | Impossible | Same rules and grants, plus the canvas rule (§4) |
| Scripts in the page, Enter and Space | Refused on a pane the agent opened (`ui_handlers.rs:564-574`, `browser_press.rs:76-99`); Space and Enter allowed only under a grant | Impossible | Unchanged (§4) |
| `allowed_origins`, profiles | Enforced in srv and in frames (`browser_allowlist.rs`, `frames.rs:464-507`, `browser_identity.rs`) | Impossible | Unchanged |

What Chromium allows that the tool does not expose (inferred from Chromium's documented protocol; the code uses `Runtime.evaluate`, `Input.dispatchMouseEvent` for click only, `Input.dispatchKeyEvent`, `Input.insertText`, `Accessibility.*`, `DOM.getNodeForLocation`, `DOMSnapshot.captureSnapshot`, `Page.captureScreenshot`, `Emulation.setDeviceMetricsOverride` for zoom only, and `Fetch.*` for downloads): full-page capture, a clip with a scale (full-resolution capture of a region), a wheel event, a drag as press, move and release, and printing to PDF. The last is not proposed here.

## 3. Mechanism

Three ways to run a page with no pane a person sees. They differ in what they cost to build and what they share with the agent's panes.

**C. A hidden window that holds an ordinary browser block (recommended first).** The session is a normal browser block placed in a window that is never shown (the app already keeps pooled windows, `ui_tasks/pool.rs`, and floats and promotes panes with the placement work of #48508). Every existing `Browser` action then works unchanged, because the resolver already finds a block in some window's page (Path 2). It uses the agent's own CEF profile, so sign-ins carry between its panes and its sessions; hibernation, allowed_origins and approvals apply as they do. "Show" is a placement: float it or dock it. The unknown, and the reason for a spike before the build: whether Chromium draws and captures pixels for a window that was never shown (`Page.captureScreenshot` from the surface, timers, rendering throttled when hidden). **Not run.** If it does not, the window is created shown but off the work area, or mechanism A is used.

**A. CEF windowless (off-screen) rendering inside the app.** A browser with no window, drawn to a buffer. Same engine and profile as C, and it renders when hidden by design. Costs: no windowless mode is switched on today, so this adds a render handler, a creation path with no block in a window, and a new session handle in the resolver (a third path next to the block and popup paths). Larger than C. **Not looked at**: which CEF calls the pinned `cef-rs` exposes for it.

**B. A headless Chromium process per agent (the streamed demo's route).** Exists in srv today for the web demo: no window needed, works on a machine with no desktop, and the only candidate for AgentMux Web and a headless srv. Costs: a separate engine, so the agent's CEF profile cannot be shared while the app has it open (a profile folder is held by one browser at a time; **inferred**), a profile of its own per agent, a Linux-only start path today, a new action transport (`--remote-debugging-pipe` exists; the `Browser` tool does not speak it), and re-implementing snapshot, refs, approvals and the click rules against a second engine.

What each costs in memory and start time. **Measured** (Linux container spike, one host, labelled indicative in the report, `REPORT_STREAMED_BROWSER_SPIKE_RESULTS_2026_11_02.md`): about 567 MB for one streamed pane, 686 MB for six, so roughly 24 MB per extra pane on a shared Chromium. **Measured** (hibernation spike): about 550 MB freed for seven desktop pages, a wake takes 0.35 to 2.3 s (`REPORT_BROWSER_PANE_HIBERNATION_SPIKE_2026_10_20.md`), which puts a CEF page near 80 MB. **Not measured:** the cost and start time of a background session by C, A or B, and the start time of the headless Chromium.

Caps (recommendation, not measured): 2 background sessions per agent and 6 per machine, counted with the agent's floating limit as separate counters. A third open is refused with the reason and a pointer to `Browser list`. Hibernation applies to a session as it does to a hidden pane (C and A).

Container agents and AgentMux Web: a container agent's profile rules already hold (never Personal, `browser_identity.rs:221-229`); how its calls reach the host browser was not traced (**not looked at**). AgentMux Web and a headless srv have no window at all, so only B can serve them; that is a later phase and a separate choice (§7).

## 4. Trust and consent (requirements)

1. **The person always sees that a session exists.** The agent's own pane shows the sessions it holds: a strip with one row per session (title, site, "background", how long it has been open), a link to its Log, and a **Show** button. Today's per-pane markers (the "driven by" strip, the Log in the browser pane's header) are not enough when there is no pane; this adds the agent-pane surface. Visible change.
2. **Show turns a session into a pane the person sees**, by the placement of #48508 (dock beside the agent, or float with a size and a spot). `Browser hide` puts a pane back into the background.
3. **A committing click** (a submit, Send, Pay, Delete, Confirm, and the existing payment rule) **waits for an approval card, in the agent's pane** for a background session, with the same 10-minute wait, the same "Always" and standing-grant behaviour, and payment asking even under a grant. With no window to render the card, the click is refused at once with the reason, never left to wait unseen.
4. **Any click or drag in a canvas waits for an approval card** that shows the screenshot with the point (or the start and end of the drag) marked, unless the person granted auto-approve for that site. A grant for ordinary committing clicks does not cover a canvas.
5. **Sign-in, code, captcha and payment hand-offs reveal the page first**: `handoff` on a background session does Show, then waits for the person as today.
6. **Page scripts stay refused** (no `eval`, no `toDataURL` run in the page), and **Enter and Space stay refused** except under the grant that exists today. A guarded read (§5) is how canvas data is read instead.
7. **`allowed_origins`, the profile rules and the own-profile default are unchanged.** A background session opens in the agent's own profile or incognito, never Personal for a container agent.
8. **Nothing a background session does is invisible in the Audit.** The session's opens, navigations, fills, clicks, canvas clicks and drags, and Show and hide each write an Audit row naming the agent and the site (never a typed value). This adds the writers that do not exist today (§1) for background sessions; whether panes get the same rows is a separate decision (§7, choice 6).
9. **A session closes itself** when the agent's turn ends and it is idle for an hour, when the agent is stopped, and when the app restarts (a session is not restored; a pane the person Shows is a pane and is restored as one).

## 5. Canvas

**What an agent can read.** (a) A screenshot at the page's resolution, as today. (b) A region of the page by a clip. (c) A canvas by handle (the snapshot lists a canvas as a node with a handle and its drawn size): a capture of that element's rectangle at the canvas's own pixel size, so a canvas drawn at 2000 by 1000 inside a 500 by 250 box comes back at 2000 by 1000. This goes through the same capture call as a screenshot (`Page.captureScreenshot` with a clip and a scale, **inferred** from the protocol, to be shown in the spike); no script runs in the page and no `toDataURL` is called. It carries what the page drew, including content from other origins, and passes through the secret-box scan that every screenshot passes through (`routes.rs:489-495`: refused when it cannot be checked). (d) A whole page by `full_page`.

**What an agent can do.** A click at a point inside a canvas and a drag (press, move steps, release) from one point to another, each behind the approval card of §4. The existing refusal text stays for a point outside any canvas.

**What stays refused, and why.** Page scripts, including a script that reads or draws a canvas, because the trust model is that the agent acts through the handles the person's card can describe; keys Enter and Space without a grant, as today; a canvas action with no approval path (no card can be shown); and a hand-off step (a captcha drawn in a canvas, a payment form) which goes to the person.

## 6. Interface

Smallest change to the `Browser` tool and `UI`:

- `Browser open` gains `visible` (boolean, default true). `visible: false` opens a background session. The answer carries the same `pane` handle as today and `background: true`; every existing action takes that handle.
- `Browser show` (`pane`, plus the placement arguments of `Pane open`/#48508) and `Browser hide` (`pane`).
- `Browser list`: the sessions and panes the caller holds: `pane`, `url`, `title`, `background`, `hibernated`, `profile`.
- `UI screenshot` of a pane or session gains `full_page` (boolean), `region` (`x`, `y`, `width`, `height` in CSS pixels), `scale` (device pixels per CSS pixel) and `canvas` (a handle from the snapshot). On a visible pane today's behaviour is unchanged.
- `Browser scroll` (`pane`, `to` a handle or `by` pixels), `Browser click` with `x` and `y` for a point, and `Browser drag` (`from`, `to`) for step 4.
- Tool text: the `Browser` description states that `visible: false` opens a session the person is told about in the agent's pane, that a committing or canvas click waits for the person's card there, that a hand-off shows the page, and that scripts stay refused. The MuxAPI wording names the new answers (`background`, the cap refusal).

## 7. Build steps and the operator's choices

Each step ships alone and is a PR with tests.

1. **Spike (a day, not shipped):** does a block in a never-shown window draw and capture (C)? Output: the answer, the memory per session, the start time. Decides C or A.
2. **Read-only background sessions:** `visible: false`, `list`, `show`, `hide`, snapshot, find, `UI screenshot` of a session, the agent-pane strip, the cap, closing rules, Audit rows. Tests: session counting and cap, the resolver for a hidden-window block, close on stop, the strip (jsdom), Audit rows. Look check: the strip and Show (macOS and Linux).
3. **Actions with approvals:** click, fill, press, navigate; the approval card in the agent's pane; the refusal when no card can be shown; hand-offs reveal. Tests: a committing click waits and is settled from the agent's pane, a hand-off shows the page, payment asks under a grant. Look check: the card.
4. **Full page and canvas read:** `full_page`, `region`, `scale`, `canvas`, scroll. Tests: capture arguments, the secret-box scan on the larger image, size limits. Look check: none (no pixels of AgentMux change); the images are checked by the tester.
5. **Canvas click and drag** with the point-marked card. Tests: the card marks the point, a refused grant, the drag steps. Look check: the card.
6. **(Later)** a window-less host path (B) for AgentMux Web and a headless srv.

Choices for the operator, each with a recommendation:

1. **Mechanism.** Recommend the spike first, then C if it draws and captures when never shown, else A; B only later and only for hosts with no window.
2. **Caps.** Recommend 2 per agent and 6 per machine, to be tuned from the spike's memory number.
3. **Canvas clicks in the first build.** Recommend no: steps 2 to 4 first (read and ordinary actions), canvas click and drag in step 5.
4. **Container agents.** Recommend yes, in the container agent's own profile or incognito only, never Personal, with the same caps; how its call reaches the host browser must be traced first.
5. **Where the card shows.** Recommend the agent's pane, with a refusal when no window can show it; the alternative (also showing the session as a pane) removes the point of the feature.
6. **Audit rows for ordinary panes too.** Recommend yes as a separate small change, since panes write none today.
7. **A session's default placement on Show.** Recommend docked beside the agent, and floating only when the agent passes the placement arguments.

## 8. Not covered

Printing to PDF, network interception, downloads by a background session (it keeps today's download approval, not re-specified here), recording video, and a mobile client's view of a session.
