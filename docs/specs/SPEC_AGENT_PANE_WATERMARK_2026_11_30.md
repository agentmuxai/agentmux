# Spec: Agent pane watermark: the agent's name, faint, in its own colour

**Status:** active — approved by the operator ("green light on water mark", no change to section 8). Spec task #48873; the build is #48874. Author: Jory@narko, 2026-11-30. Built by Agent1@narko; section 10 lists where the build differs from the plan.
**Read against:** `origin/main` at `792125b7`.

## 1. The requirement

With several agent panes on screen, a person must be able to tell whose pane is whose from across the room, without reading a header. Each agent pane draws its agent's name, large and very faint, repeated as a background, in that agent's own colour. It must never compete with the conversation, and it must not make typing or scrolling any slower: a feature that adds frame cost does not ship.

## 2. What is there today

- An agent pane is one `.agent-view` element (`view/agent/agent-view.scss`) with one opaque background, `var(--main-bg-color)`. It does not scroll: the transcript scrolls inside it. So a background on `.agent-view` stays put while messages move over it, and costs nothing per message.
- The agent's name is `agentName` in the block meta; its colour comes from `blockRoleColor(meta, isLight, "identity")` (`block/pane-identity.ts`), already normalised so it reads on every theme. A pane with no colour of its own gets no identity colour.
- Most message and tool cards inside the transcript are transparent or tinted; a few surfaces (composer strip, decision panel, attachments, picker) are opaque and will simply cover the tile, which is right.

## 3. Options

| | What it is | For | Against |
|---|---|---|---|
| **A. Tile (recommended)** | The name repeated on a tilted grid, about 45 degrees off the horizontal, brick-offset, over the whole pane | Visible at any scroll position and at any pane size, reads as wallpaper, no spot to cover | The most ink on the page, so the quietest tone is needed |
| B. One corner name | One large name in a corner of `.agent-view` | Quietest | A small pane or a card over the corner hides it; nothing to see in the middle |
| C. Tile plus a corner name | A, with the corner a step stronger | Identification even when the tile is faint | Two things to tune; the corner reads as a label, not as wallpaper |

Choice: **A**, with the tone set so the tile is identifying and not more. B and C stay as a later tweak if A proves too faint on a small pane. (Unlike the brief's reading, B does not vanish as the transcript scrolls, since the pane root does not scroll; it is hidden by opaque cards, which is a smaller problem.)

## 4. Design

**One layer, no DOM.** The watermark is a second `background-image` on `.agent-view`: an SVG tile as a `data:` URL held in one CSS custom property, `--agent-watermark`, set once on the pane root. No element, no text node and no pseudo-element is added; no layout is affected; nothing animates. The element keeps its opaque `--main-bg-color` underneath.

**The tile.** An SVG about 360 by 240 CSS px containing the name rotated about -30 degrees, twice (the second copy offset by half a tile) so the repeat reads as a brick pattern with no visible seam. Font: a bold system sans stack (an SVG used as an image cannot load the app's web fonts, so the glyphs come from the OS; the macOS and Linux look checks cover that). Size is set from the name's length so the longest name fills about 90% of the tile width; a name over 16 characters is cut with an ellipsis. The text is the agent's display name only, with no host part (`Naki-2` stays, `Naki-2@host` shows `Naki-2`). It is escaped for XML, and an unusual name (right-to-left, emoji, a quote or an ampersand) must render as text, never as markup.

**Colour and tone.** Fill is the identity colour; opacity is a fixed alpha per level: **subtle 5%, strong 10%** over the pane surface. That alpha is then checked, not trusted: a test composites the tile over the surface for every palette slot under every theme (light, dark, and the pane backdrops of `SPEC_PANE_BACKGROUND_THEMES_2026_11_15.md` once they ship) and requires the resulting step in lightness from the surface to stay inside a band (target: visible at a glance, but body text keeps 7:1 over the tile). A colour that falls outside the band has its alpha nudged, never its hue. A pane with no colour of its own uses the muted text colour, so the name still shows. Agents that share a colour are told apart by the name, which is the point of putting it there.

**Where it applies.** Agent panes only (not browser, editor or terminal panes), docked, floating or torn off, local or container agent: all are the same `.agent-view`, so they follow with no extra code. A pane in a hidden tab, or one that has gone dormant, drops the variable with the existing dormancy hooks and puts it back when shown. Under `forced-colors: active` the watermark is off.

**The setting.** `agent:watermark`: `off`, `subtle` or `strong`. Default **`subtle`** (the point of the feature is that it is there without being asked; `off` is one setting away and the first thing to say to anyone recording a demo). Set in Settings > Appearance and by command palette entries (`Agent watermark: off | subtle | strong`). It is a new key in `wconfig/types.rs` and the frontend settings types, with the usual schema; a live change repaints open panes without a reload.

**Screenshots and recordings** show what the screen shows, so the watermark appears in them. That is expected; the setting is the control. (An option to hide it only from agent-taken screenshots is not proposed: it would make a screenshot differ from the screen.)

## 5. The cost, and how it is measured

Expected: the tile is decoded once per distinct name, colour and theme (about 360 x 240 x 4 bytes, 340 KB, shared by every pane of the same agent) and drawn by the GPU as a repeating image on a root that does not scroll, so scrolling does not re-raster it. That is a prediction, not a measurement. The build proves it before it merges, with the same method for each of the three levels:

1. **Build.** One host build of the branch, with the watermark switchable live (the setting), so every arm runs on the same build and the same panes.
2. **Load.** The scripted busy scene of `SPEC_AGENT_PANE_STREAM_FRAME_BUDGET_2026_10_13.md`: 12 scripted agents streaming over 4 tabs, 6 panes visible, plus one pane scrolled through a long transcript and one typing into the composer at 20 keys a second.
3. **Arms.** `off`, `subtle`, `strong`, alternating in the order off, subtle, strong, strong, subtle, off, five runs of 60 seconds per arm, so drift in the machine falls on all of them equally.
4. **Numbers per arm.** Median, 95th and 99th percentile frame time (`perf/frame-sample.ts`) and count of long frames; key-to-paint median and 99th percentile (`perf/typing-probe.ts`, `[perf] typing key-to-paint`); paint and raster time from one Chrome trace per arm (the layer's raster and the pane's paint); renderer and GPU memory at the end; and the scroll frame time of the long transcript.
5. **Gate.** The build ships only if `subtle` and `strong` sit within the spread between runs of `off` on every number, and the typing 99th percentile stays under the 32 ms budget. A result outside that spread is reported with the numbers and the feature stays off by default, or does not ship, as the operator decides.
6. **Where.** A testbed host (Area54 or gamerlove), not narko, so it needs no pre-approval; it uses no real mouse or keyboard. If it must run on narko, it waits for the operator's yes through AgentY, as the lab rule says.

## 6. Tests

- Tile builder: one tile per name/colour/theme; escaping (`<`, `&`, quotes, RTL, emoji); long-name cut; the SVG has no script and no external reference.
- Contrast band: every palette slot, light and dark, subtle and strong, over the surface; and the no-colour fallback.
- No DOM added: the number of elements in a rendered agent pane is the same with the watermark on and off.
- The setting: `off` removes the layer; a change takes effect in open panes; the default is `subtle`.
- A pane in a hidden tab or dormant drops the variable and gets it back; `forced-colors` has none.
- Floating and torn-off agent panes, a container agent and a pane with no colour all show it (render tests against the same component).

## 7. Look checks the build needs (macOS and Linux, before merge)

Each host builds the branch from current main and reports pass or fail with screenshots, on a dark and a light theme, at 100% and 200% display scale and at chrome zoom 80% and 150%: (1) the name's font (the OS's own sans: San Francisco, DejaVu or Cantarell) is bold and not clipped in the tile; (2) at `subtle` the tile identifies from about two metres and never makes code, a diff or a table hard to read; (3) three panes of three agents, side by side, tell apart; (4) a long name (`Naki-2`, a 16-character name, one with an accent or CJK letters); (5) a retina screen shows no seam between tiles; (6) floating and torn-off panes. On Linux also: a name in a script the system's fonts lack falls back to a box or blank, not to markup.

## 8. For the operator to decide

1. **Style:** A (recommended), B or C.
2. **Default:** `subtle` (recommended) or `off`.
3. **What the text is:** the agent's name only (recommended), or name plus host.
4. **Other panes:** agent panes only now (recommended); browser, editor and terminal panes later, if wanted.
5. **Levels:** 5% and 10% as the first values, to be tuned live with the operator, as with the status bar icons.

## 9. Out of scope

Animated or per-message watermarks; image or logo watermarks; a different tile per theme beyond the colour; watermarks in the Swarm or window tabs.

## 10. As built (changes from the plan above)

- **The setting is not a field of `SettingsType`.** `agent:watermark` is declared in `schema/settings.json`, `settings-template.jsonc` and `frontend/types/srv-types.d.ts`, with its default (`subtle`) in the schema, the template and the Settings control, as `agent:view` is; srv reads settings keys it has no typed field for from the schema, so no Rust change was needed.
- **The band is measured as contrast, not lightness.** The step is the WCAG contrast ratio of an inked pixel to the surface, less one: subtle must land in 0.055 to 0.12 and strong in 0.13 to 0.26 on every palette slot of every theme (`watermark-tone.test.ts`). A plain OKLCH lightness step overstated what shows on near-black surfaces (the High Contrast theme).
- **Text contrast over the tile is held at AA and at a share of the theme's own, not at 7:1 everywhere.** A tile adds to the pane's background, so it takes some contrast from the text: subtle keeps at least 88% of the surface's own text contrast and strong 78%, and neither goes under 4.5:1. Solarized Light's text is 7.18:1 on its surface to begin with, and its strong tile brings that to 5.8 to 6.3.
- **Opacity is chosen against the surface the theme draws.** `--main-bg-color` is read when the theme is applied; the base opacities 5% and 10% are nudged, by bisection within a factor of 4 either way, only when a colour's step falls outside its band. A colour is never changed.
- **The tile is sized from the name, not fixed at 360 by 240.** The plan's tile put the second name on almost the same line as the first, so a long name ran into the next copy of itself (found by the macOS look check). The tile is now the smallest, in steps of 10 px, in which no copy of the name touches another (`tileGeometry`: copies must be farther apart along the rotated line than the name's length plus 1.6 font sizes, or farther across it than 2.1 font sizes), and it carries every copy that touches it, so a name crossing the tile's edge comes in from the next tile and no seam shows. `.agent-view` paints it at the SVG's own size (`background-size: auto`). Each name has a `textLength` (only its letter spacing is adjusted, never its glyphs: a wide character counts a full em, an emoji a little more, a combining mark none), so it runs the length the geometry was worked out for whatever font the OS gives it.
- **Palette commands** `Agent watermark: Off | Subtle | Strong` write the same setting and are offered with no agent pane focused.
- **The cost run (section 5)** is run by Jory on Area54 on the pushed commit, the three arms switched live through the setting; its numbers are in the PR before it merges.

Agent: Jory@narko
