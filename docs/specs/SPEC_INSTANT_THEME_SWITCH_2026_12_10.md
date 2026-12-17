# SPEC: A theme click paints the window at once; the rest of the theme work follows

**Status:** active — Phase A (the click path and its perf line) in PR #10009; Phase B's scoped first frame (§4.8) in PR #10018; §4.4 (cached palette table) and §4.5 (visibility-gated deferral) delivered in PR #10319; §4.8 revisited (single style recalc, idle Sysinfo redraw) with the spec's bar met in the idle-control lab (see §10: first themed frame 69/80 ms median/p95, settle 98/119 ms, burst 81/128 ms).
**Author:** Tovi@narko (2026-12-10).
**Scope:** `frontend/app/window/logo-menu-state.ts`, `frontend/app/store/window-appearance.ts`, `frontend/app/app.tsx` (`AppSettingsUpdater`), `frontend/app/backdrop/{ansi,usePaneBackdrop,scope}.ts`, `frontend/app/block/sandboxed-widget-host.tsx` + `widget-bridge.ts` (`bridgeTheme`), `frontend/app/view/term/termtheme.ts` + `termutil.ts`, `frontend/app/view/editor/editor-codemirror.ts`, `frontend/app/view/sysinfo/sysinfo-{plot,heatmap}.tsx`, `frontend/app/view/agent/watermark/use-watermark.ts`, and the theme consumers of `isLightThemeActive()`/`appliedWindowTheme()`. No theme colours, no theme list, no settings schema.

Words. **Before-paint work** runs in the click's own task or in the frame the click lands in. **After-paint work** is queued with the existing `afterPaint` (`frontend/perf/instant-path.ts`) and starts once that frame is drawn. **Paint** is the first frame in which the person can see the new colours.

## 1. The ask

Changing the theme from the logo menu should change the visible window at once. The other costs of a theme change (hidden panes, other window tabs, other windows, offscreen editors and terminals, saving and syncing) should happen after the person already got the response, so the click feels instant. This spec is that design.

## 2. What happens today

### 2.1 The path

| # | Step | Where |
|---|---|---|
| 1 | The Theme submenu's row is clicked; `keepOpen` keeps the menu open, so the next row can be clicked at once. `onClick` → `fireAndForget(() => setCurrentWindowTheme(id))` — it does not await. | `logo-menu-state.ts` `buildThemeItems` |
| 2 | `setCurrentWindowTheme` writes the **window object's** `window:theme` meta through `ObjectService.UpdateObjectMeta` — one RPC to srv. Nothing changes on screen in the click's task. | `window-appearance.ts` |
| 3 | srv: reducer → SQLite write → publish to subscribers → reply carrying the updated window row. | `crates/srv/src/server/service/object_methods.rs` `update_object_meta_patch` |
| 4 | The reply's `updates` are applied in the fetch continuation (`flushPendingMuxUpdates`, then `updateMuxObjects`), in one batch; the event-stream copy of the same update is deduplicated against it. | `frontend/app/store/mos.ts` `callBackendService` |
| 5 | The `muxWindow()` memo changes, `currentWindowTheme()` returns the new id, and `AppSettingsUpdater`'s effect writes `data-theme`, `data-skin` and (on a light/dark flip) `data-theme-polarity` on `<html>`. | `app.tsx` |
| 6 | The same effect calls `markWindowThemeApplied(theme)`. **That call is what makes every JS theme consumer re-run synchronously in the update's flush**: `isLightThemeActive()` reads `currentWindowTheme()`, and `appliedWindowTheme()` is read by terminals, backdrops, tab paints, headers, canvases and the watermark. All window tabs are mounted and, with `window:keepinactivetabslaidout` (the default), kept laid out and hidden with `visibility/opacity` — so the root var change also restyles every hidden tab's subtree. | `app.tsx`, `workspace.tsx`, `window-tab-visibility.ts` |
| 7 | The first `getComputedStyle(document.documentElement)` in that flush forces the document's style and layout right there: `themeAnsi()` → `readAnsi` for backdrop panes, and `computeTheme` → `tryDeriveTermThemeFromCss` for each mounted terminal. The widget host's own observer does the same per widget through `bridgeTheme` (a probe element and a computed-style read for each of ~14 tokens). | `backdrop/ansi.ts`, `view/term/termutil.ts`, `block/sandboxed-widget-host.tsx`, `widget-bridge.ts` |
| 8 | Editors reconfigure CodeMirror and mermaid diagrams re-render when `data-theme-polarity` flips (two MutationObservers), for every mounted editor and diagram. | `view/editor/editor-codemirror.ts` `watchPolarity`, `element/theme-polarity.ts` + `element/markdown-mermaid.tsx` |
| 9 | The new colours paint. Nothing was persisted before this point except the window meta write in step 2 (that write is what triggered all of it). | |

### 2.2 The cost, from a measured run

No line measures a theme click today: the `[perf]` set has `slow-interaction`, `long-frame`, `long-task`, `slow-mux-update-slice`, `slow-ws-handler`, `ipc` and the palette/control click-to-paint lines, and none of them is emitted on this path. The pieces below are from a run through the logo menu's Theme list on a real window (one window-meta update per click; opacity would not restyle the document, a theme change does):

| Piece | Value in that run |
|---|---|
| Input delay before the click handler | 0 to 771 ms (`slow-interaction pointerdown … input delay 771ms`) |
| The handler itself | ~1 ms (one fire-and-forget RPC) |
| `object.UpdateObjectMeta` as the **page** saw it | 15 ms on a quiet page; 1044 and 1405 ms while the page was busy (srv is not slow; the page is blocked) |
| The batch that applies the update | **462 and 472 ms** (`slow-mux-update-slice n=1 kinds=window:1`) |
| The update handler around it | 834 and 1196 ms (`slow-ws-handler kind=event:waveobj:update`) |
| Forced layout inside the update's callback | **444 to 840 ms** (`long-frame … FrameRequestCallback … (forced layout 444ms)`, then 840, 612, 543, 458 ms on later clicks) |
| Longest single tasks | 530 to 1134 ms, several per click |
| Tab/box work | The theme flush shows as `render` in the frames and as re-rendered tab paints (no separate line) |

So one click today is a single 0.5–1.1 s task between the update arriving and the new colours being painted, plus the input delay above; busy, a click is 1.5–2.5 s from press to themed screen. The composition is: an RPC round trip that paints nothing, then a JS flush that re-renders every theme consumer (~0.46 s), then a forced full-document style+layout (~0.44–0.84 s) because the first palette read lands inside that flush. The browser's own restyle and paint of the framed result is the small part that remains.

The exact click-to-paint number is **not measured**; section 6 adds the one line that measures it, and the acceptance numbers below are for that line.

## 3. The rule and the bar

The existing rule: a click is answered in the next frame; if the work behind it is slow, the answer is the destination in a loading state and the work finishes behind it. A theme change needs no loading state: the answer *is* the whole visible window in the new colours.

- **Before paint (our own work): 16 ms or less** in the click's task — a signal write, two or three attribute writes, and a queued callback. No RPC, no DOM read, no component work.
- **Click to first themed frame: 100 ms or less at the median, 150 ms or less at the p95**, on a real window, from the new line (§6). This is the app's existing instant-path budget (`INSTANT_FIRST_PAINT_MS`), not a new one; it allows for the page being busy when the press lands.
- **No forced layout in the click's task or the first themed frame.** A `getBoundingClientRect`/`getComputedStyle`/`offsetWidth` there fails acceptance, because on this document it is the 0.4–0.8 s cost above.
- **Visible surfaces are themed within one frame** (the window chrome and the displayed tab's content); JS-drawn surfaces in view (terminal text, canvas, backdrop tint) within two. Nothing visible shows a mixed theme after one frame.
- **Everything off screen is themed before its first paint**, on show; nothing off screen may make the click wait.

## 4. Design

### 4.1 One apply function, two phases

`window-appearance.ts` gains the one place a theme is chosen and an explicit two-phase apply:

```
themeChoice: signal<string | undefined>     // what the person just picked; wins over the meta until its echo
currentWindowTheme() = themeChoice() ?? themeFor(muxWindow()?.meta, settingsAtom())
applyTheme(id)  // phase A now, phase B in afterPaint() with a generation guard
```

- `currentWindowTheme()` stays the reactive answer and becomes optimistic: the menu's checkmark flips in the click's task, `setCurrentWindowTheme` keeps its name for other callers, and the settings row reads the same value.
- `appliedWindowTheme` (the id on `<html>`) stays the CSS-truth signal; `markWindowThemeApplied` moves to phase B, and a new **`settledWindowTheme`** is what all JS theme consumers read. Nothing outside the apply path reads `appliedWindowTheme` for re-render.
- `AppSettingsUpdater`'s effect keeps writing the attributes but gains the generation check: a theme is applied only if it is still the current choice when its frame comes.

### 4.2 Phase A — the CSS theme, in the click's task

`applyTheme(id)` does exactly this and returns:

1. `setThemeChoice(id)` — the checkmark and any plain reader update.
2. Write the attributes only when they change: `data-theme` (the id), `data-theme-polarity` (set for a light theme, removed otherwise), `data-skin="omarchy"` once. Two or three `setAttribute`/`removeAttribute` calls, no reads.
3. Queue phase B: `gen = ++themeGen; afterPaint(() => settleIfCurrent(gen))`.

The frame after the click is then the browser's own restyle and paint of the visible window in the new CSS. No JS in that frame. The menu is open across the click; it must not re-place itself or measure the page because of the theme (see §5).

The settings path (`Settings → Appearance → Theme`, which writes the channel default through `setconfig`) runs the same `applyTheme` from the settings reaction, so both entry points share one pipeline; its `setconfig` write order is unchanged and is out of scope here.

### 4.3 Phase B — settle the JS theme after the first painted frame

`settleIfCurrent(gen)` runs after the themed frame, one task:

1. If `gen` is not the current generation (another click, a revert), return — nothing else runs for a superseded theme.
2. `markWindowThemeSettled(theme)`; the JS consumers re-run (this is the 462 ms flush, moved out of the paint path).
3. The visible pass: the surfaces in the displayed tab that are drawn from JS (visible terminals, visible backdrop panes, visible canvas/watermark, tab paints and header tints) read the settled theme.
4. Send the persist write (§4.6), then hand the rest to the idle queue (§4.5).

The terminal palette and the backdrop palette are read once here, from the token table in §4.4, and shared by every consumer (the existing `themeAnsi` cache shape, minus its document observer).

### 4.4 The palette without a forced style read

Three places today read the active palette with `getComputedStyle(document.documentElement)`: `backdrop/ansi.ts` `readAnsi` (one read for all backdrop panes), `termutil.ts` `tryDeriveTermThemeFromCss` (one read per mounted terminal), and `widget-bridge.ts` `bridgeTheme` (a probe element and a read per token, per widget, on every `<html>` attribute change).

Give them one source: the `[data-theme="id"]` rule's declarations, read once per theme from the loaded stylesheet and cached (`CSSStyleRule.style.getPropertyValue`), keyed by theme id; the 24 theme rules are in the app's own bundled CSS, so no network and no layout. A token a theme does not set falls back to the `:root` base rule; `#rgb`/`rgba()` handling stays as `plainHex` has it. If CSSOM proves awkward in tests, extend the existing `scripts/gen-omarchy-skin.mjs` to emit the same tokens into `omarchy-themes.ts` (it already generates that file) and make the table the truth. Either way the rule is: **no `getComputedStyle`, no probe element, no layout read in the theme path**, and a widget's theme is sent from the cached table, once per theme change, only to widgets that are on screen.

The four document `MutationObserver`s that watch `<html>` for a theme change (`ansi.ts`, `sandboxed-widget-host.tsx` `followTheme`, `editor-codemirror.ts` `watchPolarity`, `element/theme-polarity.ts`) are replaced by the settled signal. Editors and mermaid diagrams keep their current behaviour of painting again only when the **polarity** flips; they subscribe to `settledWindowTheme` and compare light/dark, and one that is not on screen does it on show.

### 4.5 The deferral order, and the visibility gate

After phase B's visible pass, the idle queue runs one step per task, each checking the generation:

1. **Offscreen panes of the displayed tab** (pane tabs not in front, minimised panes, panes behind a maximised one) that draw their theme from JS.
2. **Other window tabs of this window** — their JS surfaces only; their CSS was already restyled by the root change in phase A's frame, or by the hoist in §4.8.
3. **Other windows** — each window runs its own phase A/B when the change reaches it. A window that is not on screen applies phase A (attribute only; it paints nothing) and moves phase B to its next focus/`visibilitychange`, so it never re-renders while backgrounded.
4. **Editors, diagrams, terminals and widgets not on screen** — visibility-gated: they do not subscribe to the settled theme while hidden, and re-theme synchronously when `usePaneTabVisibility` (`frontend/app/block/pane-tab-visibility.ts`) flips to `"active"`, which happens in the show's own task, before its first paint. A surface shown before its idle step therefore themes on show, not stale.

One accessor serves all four: `themeForSurface(visibility)` returns the settled theme when the surface is `"active"`, and the last theme it applied otherwise. A hidden surface holds no subscription to the settled signal, so phase B's flush does not touch it at all — that is how "other tabs later" is real, not just ordered.

### 4.6 Persistence and sync

- One write per settled choice, not per click: a click schedules it in phase B; a click before the write goes out cancels and reschedules; a write in flight is allowed to finish and the last choice is written after it. A short trailing window (say 150 ms) also collapses a burst. Measured on srv, the write is a fraction of a millisecond plus the socket, so it is safe to send from phase B and not from the idle queue — it must not be starved by offscreen work that may never run.
- **No snap-back.** The local choice wins over the meta until an echo carrying that same theme arrives; an echo for an older click is ignored. A failed write keeps the theme on screen, retries with a bounded back-off, and then shows the existing "not saved" notice; the next successful echo clears the choice.
- The reply and any "saved" state are idle work; a crash between the painted frame and the write loses the last choice (the app reopens on the previous theme). Stated as a decision, not a surprise.

### 4.7 Rapid clicking

The generation counter is the whole mechanism: the last click's phase A has already written the attributes, so the last theme is what is on screen; every queued phase B and idle step for an earlier generation returns at its first check. The menu stays open and its checkmark follows `themeChoice`, so clicking through 24 themes costs 24 attribute writes, one settle, one write and one idle run — never 24 of anything.

### 4.8 One style recalc per change (scoped first frame revisited)

The scoped first frame (PR #10018) wrote the theme attributes on the on-screen elements in phase A and hoisted
them to `<html>` in phase B. That made the displayed DOM restyle twice: the second lab's trace (§10) showed a
136 ms `UpdateLayoutTree` after the click's scoped write, a painted frame at ~+155 ms, and then a second
`UpdateLayoutTree` (~145 ms) inside the phase-B after-paint callback when the theme moved to `<html>`.

The attributes are now written once, on `<html>`, in phase A's task (the click), and phase B changes no theme
attribute: the browser coalesces the single attribute swap into one style recalc before the first themed frame.
All laid-out tabs restyle in that one recalc rather than the displayed tab restyling in phase A and the whole
document again in phase B; with N tabs the styled elements are displayed once + hidden once (vs displayed twice
+ hidden once), and window tabs shown mid-click are already themed. The `data-theme-scope` markers stay for the
layout and mounted overlays but carry no theme attributes of their own.

Heavy canvas work that is not needed for the visible settle — the uPlot Sysinfo chart rebuild (43 ms in the
trace) — runs at idle time (`frontend/perf/idle.ts`: `requestIdleCallback` with a 200 ms timeout, falling back to
a task), not inside `markWindowThemeSettled`. Other non-visible work in the settle callback (the persistence
write, widget theme messages) was already after the frame or a task.

What drove the remaining first-recalc cost: the theme variables were CSS custom properties declared on the root
— 478 on `:root` (`theme.scss`), the palette tokens on `[data-theme="…"]` (`themes/omarchy/_generated.scss`)
and the shape tokens on `:root[data-skin="omarchy"]` (`_skin.scss`). No universal selector was involved; the
whole displayed subtree recalculated because custom properties inherit, so changing `data-theme` changed an
inherited computed value on every descendant even where no rule used one of them.

The theme-dependent tokens are now scoped to their consumers. At startup (before the first render, and before any
startup card) `frontend/app/themes/theme-token-scope.ts` reads the document's own stylesheets, registers every
theme-dependent token as non-inherited (`CSS.registerProperty({ syntax: "*", inherits: false })`) and builds one
prepended stylesheet (`#am-theme-token-scope`) from the rules that read them: each consuming selector gets the
tokens its declarations use, so a palette change only invalidates the elements whose own rules consume the
tokens. The pure planning half (`theme-scope-model.ts`) resolves every token's value per theme while leaving
runtime variables such as `--window-opacity` symbolic, and preserves local token scopes — a pane's backdrop
scope, the inverse-toast surfaces and PDF.js's own `--highlight-bg-color` — by giving them inherited `--lx-*`
shadows and reading `var(--lx-<token>, <theme value>)`. Inline `var()` styles and SVG `fill`/`stroke` attributes
get a matching attribute rule; keyframes link their tokens to the selector that animates them; CodeMirror's
runtime style module is picked up by a stylesheet observer when it is injected (its extension is cached per
polarity). Backdrop scopes mirror their inline tokens as `--lx-*` (`mirrorScopeVars`), the app's `window:bgcolor`
override mirrors `--main-bg-color` on the body, and `Web Animations` pulse keyframes read the accent from the
theme table. The root declarations stay, so the JS token table, root computed-style reads and raw-SCSS layout
tests keep their values. Phase A swaps the stylesheet text for the chosen theme in the same task as the
attributes; the component SCSS is unchanged. `theme-scope.layout.test.ts` pins computed-style equality against
the inherited baseline in a real browser across a dark, a light and a second dark theme, a backdrop pane with an
inverse toast, an inline style, an SVG attribute, pseudo-elements, local tokens, keyframes, the opacity variable
and the body override.

### 4.9 Edge cases

- **A custom theme.** None exists today: the theme list is the 24 bundled Omarchy palettes and the setting enum is fixed. If a runtime-defined theme is added, it is one more `[data-theme]` rule plus its token table; `applyTheme` takes its id like any other and no component changes. The design assumes nothing that a custom theme would break.
- **A theme with pane backdrops.** A pane with a backdrop derives its inline surface and ink tokens in JS (`usePaneBackdrop` → `scopeVars`, `themeAnsi`). Visible backdrop panes are in phase B's visible pass (cheap: the palette table plus colour maths); dormant ones are in idle step 1, and a shown one re-derives on show before it paints. Backdrops suppressed by `high-contrast`/forced colours read the settled theme, so a suppression flip lands in the same one-frame allowance.
- **Chrome zoom.** The theme path writes no zoom and reads no layout; the menu's placement is not re-run by a theme change, and the scoped attributes inherit through the zoomed DOM. Check at 80, 100, 125 and 150 %.
- **OS light/dark.** There is no OS-follow mode today (no `prefers-color-scheme` in the frontend). If one is added, the OS change maps to the same `applyTheme`, with no input delay to worry about; a window not on screen applies phase B on its next show. The spec requires only that it not bypass the pipeline.
- **Window transparency/opacity.** On the same `AppSettingsUpdater` effect but a different signal (`--window-opacity`); it is not part of the theme path and keeps its current behaviour.
- **High contrast.** `BACKDROP_SUPPRESSED_THEME` reads the settled theme; a flip into it is a theme change like any other.

## 5. What becomes cheaper outright

1. **One attribute swap on the root** (already the CSS mechanism) and only when the value changes; `data-skin` is written once, not on every theme.
2. **No `getComputedStyle` and no probe element** in the theme path (§4.4): the palette is a cached table, read once per theme, shared by terminals, backdrops and widgets. This removes the forced full-document layout that is 0.44–0.84 s today.
3. **No JS re-render before the paint**: `markWindowThemeApplied` moves after the frame, so the 462 ms flush leaves the click path. Components that only need CSS need no JS at all.
4. **Hidden surfaces are not re-rendered**: a visibility-gated accessor means a dormant terminal/editor/widget does not subscribe to the settled theme, so N hidden panes cost nothing at the click.
5. **Widgets are told the theme once per change, from the cached table, only when on screen** — not through 14 forced reads per widget per attribute mutation.
6. **No persistence in the click's task**: the RPC is sent after the frame, once per settled choice; the reply is idle work.
7. **No menu relayout on a theme change**: the open menu re-renders its checkmark only; nothing in the theme path reads or writes placement.
8. **Editors and mermaid diagrams still repaint only on a light/dark flip** (existing behaviour, kept), and only when on screen.
9. **No per-component theme work in the click's frame at all** — the frame is attribute writes and the browser's paint.

Do not reach for `content-visibility`/`display:none` on hidden tabs to make the restyle cheaper: the window tab switch deliberately keeps inactive tabs laid out (`workspace.tsx`, `window-tab-visibility.ts`), and flipping that mechanism reintroduces the 500–600 ms tab-switch cost that work removed.

## 6. Acceptance and how it is measured

New line, same shape as the control and palette lines, logged by `startInstant`/`afterPaint` and kept in the ring for the HUD:

```
[perf] theme click-to-paint theme=<id> ms=<n> input-delay-ms=<n> apply-ms=<n> settle-ms=<n> settle-task-ms=<n> forced-layout-ms=<n> panes=<n>
```

(`apply-ms` is phase A, `settle-ms` from the press to phase B finishing, `settle-task-ms` the flush itself, `forced-layout-ms` from `PerformanceObserver`/LoAF if present, `panes` the displayed tab's mounted panes.)

Acceptance, on a real window (agents stopped), one or two decisive runs, a lab card to AgentY before the run:

- `ms` ≤ 100 at the median and ≤ 150 at the p95 over 20 clicks spread across the 24 themes (a mix of dark→dark, dark→light, light→dark), with `forced-layout-ms` 0 in the click's task and the first themed frame.
- The displayed tab's terminals show the new palette by the second frame; backdrop panes by the second; no visible mixed theme after one frame.
- All JS surfaces of the displayed tab are settled within 100 ms of the paint; a dormant pane that is then shown shows the new theme in its first frame.
- Rapid clicks through all 24 themes: the last theme is on screen and persisted; one `object.UpdateObjectMeta`; no queued work from superseded themes runs; no growth in observers/timers.
- A forced persistence failure leaves the theme on screen and shows the existing notice.
- The same checks with chrome zoom at 80, 100, 125 and 150 %, with a pane that has a backdrop, and with a light theme.
- Judgement is the person's: they click through the list and say it is instant; the numbers are before and after on the same copy.

Record before/after in this spec's "Result" section when the build lands; today's number is §2.2's composition, not a measured click-to-paint.

## 7. Tests and guards

- **vitest** (`frontend/app/store/window-appearance.*.test.ts`, `frontend/app/window/logo-menu.test.tsx` and new ones next to the change): the choice wins over an older echo; a superseded settle does not run; one write per burst; a failure keeps the choice and retries; `applyTheme` writes only changed attributes; the click path contains no RPC/await. A fake clock for `afterPaint` (as `instant-path.test.ts` does) for the order: visible pass, then write, then idle steps.
- **Visibility gating**: a dormant terminal does not read the palette on settle and does on show; a widget off screen is not sent the theme.
- **Palette table**: every bundled theme's table equals its `[data-theme]` block (the existing `theme-test-utils.ts` already parses the compiled CSS); every token the JS reads exists in every theme.
- **`scripts/check-instant-path.mjs`**: add `frontend/app/store/window-appearance.ts` and `frontend/app/window/logo-menu-state.ts` to `FILES`, so a layout read, await, RPC or `fireAndForget` added before `afterPaint` fails the check.
- **Existing suites stay green**: `backdrop/ansi.test.ts`, `backdrop/usePaneBackdrop.test.ts`, `element/theme-polarity`, `element/markdown-mermaid.test.tsx`, `tab/tab.test.tsx`, `sysinfo-plot.render.test.tsx`, `editor-*`, `pane-chrome-hooks`, `blockframe.*`.
- **Frontend checks**: `npx tsc --noEmit -p tsconfig.citypecheck.json` and `npx vitest run` on the touched files, from the repo root.
- **Visual**: a visible change, so before merge a macOS and a Linux look check (the platform testers), and a Windows check; the checklist is the themes above plus a backdrop pane, the logo menu open across a theme change, and the four zoom steps.

## 8. Risks

- The optimistic choice can disagree with another writer of the same window's theme (another window or an agent). The last write wins as today; the local choice is dropped when a matching echo arrives or a newer click replaces it, so the disagreement is never shown as a revert.
- The scoped-first option (§4.8) is a second full restyle after the response; if that is felt as a stutter the follow-up is per-tab staged hoisting (an idle step per hidden tab, then the root), which must keep "themed before first paint" for a tab shown mid-hoist.
- Reading tokens from CSSOM depends on the rule being reachable; a runtime custom theme's rule must be in a same-origin sheet. The generated-table alternative avoids it and should be preferred if the build hits that.
- A deferral bug shows as a stale surface, not a slow click. The show paths that must re-theme synchronously are: window tab switch, pane tab switch, pin layer, magnify restore, window focus; each is covered by a test.
- Moving `markWindowThemeApplied` after the paint changes when `appliedWindowTheme()` readers see a theme; every reader is either on the settled signal or is a plain read of the document attribute, and the audit in the build lists them.
- Browser panes (CEF) do not change their page's colours with the app theme and gain nothing here; only their DOM frame follows the theme. No work is added for them.

## 9. Out of scope

Theme colours and the theme list; the settings schema; window opacity; the settings pane's write path (`setconfig`) beyond routing it through `applyTheme`; and any change to the window tab switch, pane tab switch or the kept-laid-out tab policy.

## 10. Result

Measured on a Linux testbed dev build, one window, 4 tabs and 32 panes (16 transcript agents, 4 terminals, an Agent, a CPU and a Swarm pane; 3 agents streaming), 20 theme clicks plus a 24-click burst. Absolute times are inflated by the dev build and the streaming agents; read before against after.

| | Before Phase A | Phase A only |
|---|---|---|
| Press → the theme is on screen (the swap) | 777 ms | **41 ms** |
| Press → the second animation frame after the swap (the painted frame) | 913 ms median, 2276 p95 | 921 ms median, 1872 p95 |
| Swap → the painted frame | 139 ms | 870 ms |
| Forced style and layout in the click's frame | 0 | 0 |
| Burst of 24 clicks | 35.7 s, 11 swaps seen, ended on the right theme | 42.3 s, 24 swaps seen, ended on the right theme |

The click switch is instant after Phase A, but the frame that shows it still waits on the restyle of every laid-out tab (the browser restyles all four tabs' subtrees at the root attribute change). That is the case §4.8 exists for, so Phase B's first piece is the scoped first frame: Phase A writes the attributes on the window header, the displayed tab's container, the status bar and the window background, and Phase B hoists them to `<html>` after the painted frame. The palette table (§4.4) and the visibility-gated deferral (§4.5) remain the next pieces, and the measurement is repeated after each.

The burst's persistence could not be read from the settings (a window's own theme is stored in the window object's meta, which the settings reader does not show); the store's own restart tests save and restore that meta, and the frontend tests cover the last click of a burst being the one written.

### After §4.4 and §4.5 (second lab)

Run on a testbed dev build, one window with one tab holding 3 streaming agent panes (about 330 transcript lines each), an editor, a Kanban pane with a teal backdrop and an unapproved widget placeholder; 20 single theme clicks (10 polarity flips and 10 same-polarity changes, alternating) and a 24-click burst at 40 ms spacing, CDP-driven. Before is main `bc9fa021b`; after is that main with PR #10319 (`88584f182b`). One run per arm, after arm first; times are inflated by the dev build and the streaming agents.

| | Before | After |
|---|---|---|
| Click → paint, all 20 (median / p95) | 589 / 1597 ms | 503 / 1418 ms |
| Click → paint, flips (median / p95) | 612 / 1597 ms | 501 / 1405 ms |
| Click → paint, same polarity (median / p95) | 483 / 642 ms | 531 / 1418 ms |
| Press → `data-theme` swap, flip (median) | 510 ms | 426 ms |
| Swap → paint, flip (median / p95) | 114 / 300 ms | 96 / 247 ms |
| Forced layout in the click and first themed frame | 0 ms | 0 ms |
| DOM mutations per flip click (median) | 4496 | 1236 |
| Burst of 24 clicks (median / p95) | 512 / 771 ms | 516 / 738 ms |

The bar (median ≤ 100 ms, p95 ≤ 150 ms) is not met in either arm: both are about 5× over because 400–500 ms sits between `pointerdown` and the synchronous `data-theme` write in both arms, while input-event delay is about 6 ms. That is not theme work and is attributed to the main thread being busy with the three streaming agents; a no-streaming control was not run. What the PR changes is visible in the theme path: the paint half of a flip drops (median −18 ms, p95 −53 ms), forced layout stays 0, and DOM mutations per flip click fall 73% (4496 → 1236) as code blocks stop re-rendering on a flip; same-polarity mutations stay flat (840 → 923). The widget pane could not be exercised because a sandboxed widget needs a person's approval through the host approvals API (the pane stayed an unapproved placeholder), so the widget-bridge theme sync is covered by its tests and the look checks but not by this lab.

### After the follow-up: single style recalc and idle Sysinfo redraw

Same testbed dev build, dev home and panes, agents idle (no streaming), CDP clicks: 20 single clicks (10 polarity flips, 10 same-polarity) and a 24-click burst, one flip trace. Before is the previous no-streaming control (branch `88584f182b`); after is main `bc9fa021b` + PR #10319 (`d6927e1e9b`) + the follow-up single-recalc/idle-chart commit `3cb9177b43`. The bar (§3, §6) is met in this control setup.

| | Before (control) | After follow-up |
|---|---|---|
| First themed frame, all 20 (median / p95) | 373 / 732 ms | **69 / 80 ms** |
| First themed frame, flips (median / p95) | — | 68 / 80 ms |
| First themed frame, same polarity (median / p95) | — | 71 / 78 ms |
| Burst of 24 clicks (median / p95) | 381 / 452 ms | **81 / 128 ms** |
| Time to settle, all 20 (median / p95) | — | 98 / 119 ms (burst 96 / 128 ms) |
| Press → `data-theme` write (median) | 300–318 ms | 4 ms |
| Forced layout | 0 ms | 0 ms |
| Mutations per click (median) | 388 | 119 |

First themed frame is press to the frame two animation frames after the `data-theme` write; time to settle is press until `settledWindowTheme` equals the new theme and the JS surfaces are settled (0 clicks unsettled). One flip trace: pointerdown → write 6 ms; the click task is 66 ms with one `UpdateLayoutTree` of 59 ms (before: 136 ms then 145 ms across two tasks); first Paint at +71 ms; the after-paint callback is 5 ms; the uPlot `_commit` runs 4 ms in a `FireIdleCallback` (`frontend/perf/idle.ts`, `requestIdleCallback` timeout) at +213 ms; a tail of ~10 `UpdateLayoutTree` tasks (8–27 ms each, +81 to +239 ms) and a `transitionend` at +262 ms look like existing CSS colour transitions, and are after the first themed frame and after JS settle. Layouts per click rose 10 → 18 and recalcs fell 21 → 18.

Caveats: this is the idle control, not the streaming case (streaming added ~25–30% in the previous control); one trace; dev unminified build; the first-frame time is two animation frames after the write, not a compositor timestamp (the trace's first Paint at +71 ms agrees); the widget pane was still an unapproved placeholder.
