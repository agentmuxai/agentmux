# The AgentMux app icon

One flat source, `agentmux-tile.svg`: a dark square tile (`#111016`) and four flat blocks of one colour (`#6b82de`) and one thickness, no gradients, on a 512 unit canvas. It is the icon on every surface: there is no bare, outlined or light version.

| Part | Units | At 16 px |
|---|---|---|
| Margin | 32 | 1 px |
| Bar, and the two right-hand blocks | 128 thick | 4 px |
| Every gap | 32 | 1 px |
| Columns (tall block, gap, right blocks) | 224, 32, 192 wide | 7, 1, 6 px |

Every edge is a multiple of 32 units, so it lands on a whole pixel at 16, 32, 48 ... px (1 px = 32 units at 16 px). The columns cannot be equal: after the margin and the gap, the 416 units left are an odd number (13) of 32 unit steps, so the tall block is one step wider than the right column. Keep every edge on that grid when you change the source. The SVGs (the source, `logo-mark.svg`, the web favicon, the inline pre-splash mark and the title-bar glyph) set no `shape-rendering`: a crisp-edges setting snaps each edge to a pixel on its own, so at a fractional scale (browser zoom on a 125 percent display) the gaps come out 2 px or 3 px and change with the zoom, while the default antialiasing keeps all of them even (measured at 90 to 150 percent zoom: gaps within 0.02 px of the true width, against 2 and 3 px). The PNGs and the `.ico` are drawn by the generator on whole pixels at their own sizes. The decision and the exact numbers are in `docs/specs/REPORT_APP_ICON_FINAL_2026_12_03.md`.

## Regenerating

```
node scripts/gen-app-icons.mjs           # write every raster
node scripts/gen-app-icons.mjs --check   # fail if a committed file isn't what the SVG draws
```

No image tools needed: the script reads the rectangles from the SVG and draws them itself, so it writes the same bytes on every machine. A test (`scripts/gen-app-icons.test.mjs`) fails when a committed icon is out of date.

## What it writes

- Linux: `assets/linux/icons/hicolor/<size>/apps/agentmux.png` (16 to 512), and `assets/linux/icons/hicolor/scalable/apps/agentmux.svg` for launchers that draw the icon large (`scripts/install-linux-desktop.sh` installs both).
- Windows: `crates/cef/resources/win/agentmux.ico` (16, 24, 32, 48, 64, 256), used by the exe, the launcher, srv and mcp. `agentmux-light.ico` is the same picture: the host embeds it as resource 2 and swaps the window icon to it while Windows is in light mode (`crates/cef/src/client/window_icon.rs`), a swap that stays so the host needs no change.
- The frontend's `frontend/app/asset/agentmux-icon.png` (256), and the tray and notification PNGs `assets/favicon-{71,150,300}x*.png`.
- MSIX (`packaging/msix/assets/`): the Store and tile logos (`StoreLogo`, `Square44x44Logo`, `Square71/150/310`, `Wide310x150`) and the taskbar sets (`Square44x44Logo.targetsize-N_altform-unplated` and `..._altform-lightunplated`): all the same tile.
- macOS: `assets/macos/agentmux-1024.png`: the tile on Apple's rounded template (an 824 px rounded square, corner radius 185, on a 1024 px canvas), the blocks centred at 80 percent of it so the rounded corners clear them. A bare icon was tried and not shipped: macOS 26 puts its own light-grey plate under an icon that fills its canvas. `scripts/package-macos.sh` builds `AgentMux.icns` from it. `crates/launcher/resources/menubar-template.png` is the blocks alone, black on transparent (macOS colours a template image from its alpha), hand-placed on whole pixels with the same one-thickness shape.
- The mark the app draws for itself, the four blocks alone with no tile: `frontend/app/asset/logo-mark.svg` (the loading spinner, the empty-pane logo, the empty tab), `crates/launcher/resources/logo.png` (the native splash; 256 x 256 RGBA, the size `build.rs` reads), and, by hand, the inline SVG in `index.html`'s `#startup-loading` (a test keeps it equal to `logo-mark.svg`). The title-bar menu button draws the same shape on a 5 x 5 cell grid (`frontend/app/window/logo-menu.tsx`), where the bar, the gaps and the right blocks are already one cell each.
- The web set, `assets/icon/web/` (for the landing and docs sites, which live in other repos): `favicon.svg`, `favicon-32.png` and `favicon-32-dark-mode.png` (the same file: kept so a site that links the second keeps working), `apple-touch-icon-180.png` (opaque: iOS puts transparent pixels on black), `favicon.ico`. Use them as:

```html
<link rel="icon" href="/favicon.svg" type="image/svg+xml">
<link rel="icon" href="/favicon.ico" sizes="48x48">  <!-- Safari and others without SVG favicons -->
<link rel="apple-touch-icon" href="/apple-touch-icon-180.png">
```

The mobile icons live in the agentmux-mobile repository and take this shape (see the report).

## Record

- 2026-11-03, Agent1@narko: the operator picked variant 1 (mono, dark tile) as the app icon everywhere and variant 5 (mono, light, with an edge) only where a platform switches on the theme by itself. Sources and every raster landed in #6358.
- 2026-11-04, Agent1@narko: the app's own marks (pre-splash, native splash, loading spinner, empty-pane logo, empty tab) draw the four blocks instead of the old brain.
- 2026-11-05, Clamk@narko: the operator asked for the new mark wherever the old brain still showed.
- 2026-12-03, Loap@narko: the operator asked to drop the black tile and stretch the blocks to the edges with a thin outline (#49133); the mobile icons followed in #49136.
- 2026-12-04, Loap@narko: the operator asked for the top bar as thick as the right-hand blocks (#49191), chose the thicker look on the dark tile, and asked for it on every platform. The tile is back everywhere, the bare, outlined and light sources are gone, and the report states this as the final form.
