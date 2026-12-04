# REPORT: the AgentMux app icon, final form (#49133, #49136, #49191)

**Status:** implemented (the icon build in #8975, the single tile in #49191)

Date: 2026-12-03, rewritten 2026-12-04. Author: Loap@narko. The requirement, as it now stands: one icon, the same on every surface: four flat blocks of one thickness on a dark square tile (margin 32, blocks 128 thick, gaps 32, on a 512 unit grid). Earlier forms (blocks edge to edge on a transparent background with a thin outline, a light variant for a light taskbar, a white-outline variant for a dark one, a thinner top bar) were tried and are retired; the sources for them are deleted. The phone icons keep their own colours (pale lavender and navy) and take the same shape.

## 1. Every surface, in its final form

| Surface | Final form | Source |
|---|---|---|
| Windows exe, window and title-bar icon (`agentmux.ico`, and `agentmux-light.ico`, the same picture the host swaps to in light mode) | the tile | `agentmux-tile.svg` |
| Windows taskbar and Start list (`Square44x44Logo.targetsize-N_altform-unplated` and `-lightunplated`) | the tile, the same for a dark taskbar and a light one | `agentmux-tile.svg` |
| MSIX tile and Store logos (`Square71/150/310`, `Square44x44Logo.png`, `Wide310x150`, `StoreLogo`) | the tile (the wide logo centres it) | `agentmux-tile.svg` |
| Tray and notification (`assets/favicon-{71,150,300}x*.png`) | the tile | `agentmux-tile.svg` |
| Linux hicolor 16 to 512, and the frontend's 256 px icon | the tile | `agentmux-tile.svg` |
| Web favicons (`favicon.svg`, `favicon-32.png`, `favicon-32-dark-mode.png`, `favicon.ico`) and `apple-touch-icon-180.png` | the tile; one icon, no colour-scheme switch (the dark-mode PNG is the same file, kept for sites that link it) | `agentmux-tile.svg` |
| macOS app icon (`agentmux-1024.png` into the `.icns`) | the tile on Apple's rounded template (an 824 px rounded square on a 1024 px canvas), the blocks centred at 80 percent of the tile so the rounded corners clear them | `agentmux-tile.svg` |
| macOS menu-bar glyph | the blocks alone, black on transparent, on whole pixels with one thickness (margin 4, bar and right blocks 8 high, gaps 2, columns 13) | hand-placed in the generator |
| The app's own marks (`logo-mark.svg`, the splash `logo.png`, the pre-splash inline SVG, the Browser load badge) | the four blocks alone, no tile | `agentmux-tile.svg` |
| The title-bar menu button | the same shape on a 5 x 5 cell grid (the bar, the right blocks and every gap are one cell): unchanged | `frontend/app/window/logo-menu.tsx` |
| iOS (mobile repo) | opaque rounded tile with the same four blocks (light: navy `#2b3a8a` blocks on lavender `#c9d2f5`; dark: lavender blocks on `#111016`; tinted: a grey-scale image the system tints) | `assets/icon/agentmux-mark.svg` of the mobile repo |
| Android (mobile repo) | adaptive icon: a lavender background layer, a navy foreground inside the safe zone, a monochrome layer for themed icons; the same four blocks | the same |

## 2. Exact specification

- Colours: blocks `#6b82de`, tile `#111016`, flat, no gradient. Phones: lavender `#c9d2f5`, navy `#2b3a8a` (contrast 6.76:1); the dark variant's tile `#111016`; the tinted variant a grey-scale image.
- Canvas 512 units, opaque tile. Blocks (x y width height): bar `32 32 448 128`; tall `32 192 224 288`; right top `288 192 192 128`; right bottom `288 352 192 128`.
- Whole pixels: every edge is a multiple of 32 units, so at 16 px (1 px = 32 units) the bar is 4 px, the right blocks are 4 px, every gap is 1 px, the margin is 1 px, and the columns are 7, 1 and 6 px wide; at 32 px everything doubles, at 48 px triples. The columns cannot be equal on whole pixels: after the margin and the gap the width left, 416 units, is 13 steps of 32 (odd), so the tall block is one step wider than the right column. At 24 px (the Windows taskbar at 100 percent) some edges fall on half pixels, as in every earlier version.
- Gaps: 1 px at 16 px is the thinnest that reads. Two other fits were weighed on the preview sheet (a margin of 48 with blocks of 96 and gaps of 64, which puts every edge on a half pixel at 16 px; and the equal columns 208, 32, 208, whose vertical edges are half pixels at 16 px): the fit above is the one with every edge crisp.
- macOS: the template's curve cuts the corner of a block at the tile's own margin (32 units is 51 px of the 824 px tile, and the curve is 54 px in at 45 degrees), so the blocks span 80 percent of the tile there.
- Android adaptive icon: layers 108 dp; the safe zone is a circle of 66 dp, so the square foreground is at most 66/√2 = 46.7 dp a side, centred; the mask shows the middle 72 dp (circle or squircle). The monochrome layer is one colour (the same shape).

## 3. Still unverified, and how the build checks it

| Rule | Status | How it is checked |
|---|---|---|
| iOS and the App Store refuse an alpha channel; the system rounds the corners | from memory (Apple's page did not load for the fetch) | the mobile PNGs are written opaque, and a test asserts no transparent pixel; an Xcode asset-catalog build or a TestFlight upload shows any refusal |
| macOS shows an icon that is not in the rounded template without a plate | checked: it does not (macOS 26.5.2): the system adds a plate. So macOS keeps the template tile | look check on starpower |
| `StoreLogo.png` and the tile logos may be transparent | the Microsoft page is silent | opaque tile, so not at risk |
| How the black tile reads on a dark Windows taskbar, a browser tab and a Linux dock | not seen on a real screen when written | real-screen checks before merge: Windows (a dark and a light taskbar), macOS Dock, a Linux dock, a 16 px favicon on a dark and a light tab |
| The Android launcher cuts the mark where the 66 dp circle says | read from Android's page, not seen | an emulator or phone screenshot with a circle and a squircle mask |

## 4. History

- 2026-12-03: the operator saw the tile-less and tiled options on busy wallpapers, chose bare blocks with a thin solid outline where a platform allows a transparent icon, and chose style 8 for the phones (#49133, #49136).
- 2026-12-04: the small mark beside the window title read awkwardly because the bar was thinner than the right-hand blocks. The preview sheet put the bar, the two right blocks and every gap on one thickness; the operator chose the thicker look on the black tile and asked for it on every platform (#49191). The bare, outlined and light sources were retired.
