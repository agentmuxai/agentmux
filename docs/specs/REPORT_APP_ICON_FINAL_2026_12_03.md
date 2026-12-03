# REPORT: the AgentMux app icon, final decisions (#49133, #49136)

**Status:** implemented (the icon build in #8975)

Date: 2026-12-03. Author: Loap@narko. Built on origin/main `0b41a45061`. The requirements, as decided: drop the black tile and put the blocks on a transparent background stretched to the edges; give them a thin solid outline (the plain solid-outline variants of the preview sheet); keep macOS on its current rounded template tile (the bare outlined mark was the first choice and was dropped after the look check, below); use the pale-lavender style (style 8) for the phone icons, which was checked on phone-screen mock-ups.

## 1. Every surface, in its final form

| Surface | Final form | Source |
|---|---|---|
| Windows exe, window and title-bar icon (`agentmux.ico`, `agentmux-light.ico`) | outlined bare blocks (dark mark with a white outline; light mark with the dark outline in the light ico) | `agentmux-dark-taskbar.svg`, `agentmux-light.svg` |
| Windows taskbar and Start list (`Square44x44Logo.targetsize-N_altform-unplated` / `-lightunplated`) | outlined bare blocks: dark mark with a white outline for a dark taskbar, light mark with the dark outline for a light one | `agentmux-dark-taskbar.svg`, `agentmux-light.svg` |
| Tray and notification (`assets/favicon-{71,150,300}x*.png`) | outlined bare blocks, dark mark | `agentmux-dark.svg` |
| Linux hicolor 16 to 512, and the frontend's 256 px icon | outlined bare blocks, dark mark | `agentmux-dark.svg` |
| Web favicons (`favicon.svg`, `favicon-32.png`, `favicon-32-dark-mode.png`, `favicon.ico`) | outlined bare blocks, one icon (the dark-mode PNG is the same file, kept for sites that link it); no colour-scheme switch in the SVG | `agentmux-dark.svg` |
| macOS app icon (`agentmux-1024.png` into the `.icns`) | unchanged: the dark rounded template tile with the blocks inside it. The bare mark was tried and dropped after a look check (macOS 26 puts its own light-grey plate under it, shrinks the blocks to about 60% of it, and at Dock size the outline blurs into the plate) | `agentmux-tile.svg` |
| MSIX tile and Store logos (`Square71/150/310`, `Square44x44Logo.png`, `Wide310x150`, `StoreLogo`) | tile kept (opaque dark square, blocks inset) | `agentmux-tile.svg` |
| `apple-touch-icon-180.png` | tile kept (opaque: iOS puts transparent pixels on black) | `agentmux-tile.svg` |
| macOS menu-bar glyph | unchanged | hand-placed in the generator |
| The app's own marks (`logo-mark.svg`, the splash `logo.png`, the Browser load badge) | unchanged: the tile icon's blocks alone | `agentmux-tile.svg` |
| iOS (mobile repo, task #49136) | style 8: opaque rounded tile, navy `#2b3a8a` blocks on pale lavender `#c9d2f5`; dark variant: `#111016` tile with lavender blocks; tinted variant: a grey-scale image the system tints | not built here |
| Android (mobile repo, task #49136) | style 8: adaptive icon with a lavender background layer, a navy foreground inside the safe zone, and a monochrome layer for themed icons | not built here |

## 2. Final previews (only the chosen versions; rows are six generated wallpapers: beach and sky, night city, colour pattern, light bloom, dark bloom, a purple-to-orange gradient)

Drawn from the files the generator wrote (the mobile cells from the style-8 specification, the mobile icons do not exist yet). Wallpapers are drawn by a script from formulas: nothing to license; "bloom" and the gradient are look-alikes of the Windows 11 and macOS defaults. They are renderings, not screenshots of a real screen: the build is checked on real screens before merge (section 4).

`final1-windows.png` (desktop shortcut, and acrylic taskbar with the dark or light mark chosen by the wallpaper), `final2-macos-dock.png`, `final3-linux.png` (dock, desktop), `final4-favicon-tabs.png` (a 16 px favicon on a dark and a light tab, real size and 4x), `final5-ios.png` (light, dark, tinted), `final6-android.png` (circle, squircle, themed).

## 3. Exact specifications

- Colours: dark mark `#6b82de`, light mark `#4b5fcf`, outline `#111016` (white `#ffffff` on the dark-taskbar icon: the dark outline vanished on a dark Windows taskbar in the look check), all flat, no gradient. Mobile style 8: lavender `#c9d2f5`, navy `#2b3a8a` (contrast 6.76:1); dark variant tile `#111016`; tinted variant a grey-scale image.
- Canvas: transparent, 512 units square. Each block is an outer rectangle in the outline colour with the mark colour inside it, inset 12 units on every side (2.34 percent of the canvas). The outline is inside the block, so the blocks keep their full-bleed outer edges and the gaps stay transparent.
- Blocks (outer rectangles, x y width height): bar `0 0 512 96`; tall `0 160 224 352`; right top `288 160 224 128`; right bottom `288 384 224 128`.
- Whole pixels: every outer edge is a multiple of 32 units, so it lands on a whole pixel at 16, 32 and 48 px (1 unit of 32 = 1 px at 16 px). At 24 px (the Windows taskbar at 100 percent) some edges fall on half pixels, as in the old icon.

| Size | outline (px) | bar | tall | right top | right bottom |
|---|---|---|---|---|---|
| 16 | 0.375 | 0,0 to 16,3 | 0,5 to 7,16 | 9,5 to 16,9 | 9,12 to 16,16 |
| 24 | 0.56 | 0,0 to 24,4.5 | 0,7.5 to 10.5,24 | 13.5,7.5 to 24,13.5 | 13.5,18 to 24,24 |
| 32 | 0.75 | 0,0 to 32,6 | 0,10 to 14,32 | 18,10 to 32,18 | 18,24 to 32,32 |
| 48 | 1.125 | 0,0 to 48,9 | 0,15 to 21,48 | 27,15 to 48,27 | 27,36 to 48,48 |

  The gaps are 2 px wide between the columns at 16 px (4 at 32, 6 at 48), 2 px between the bar and the blocks, and 3 px between the two right blocks. The exact proportion of the old icon (gaps of 2.67 px at 16) is impossible on whole pixels, so the horizontal gap stays 2 px and the bar is 3 px.
- Contrast with no tile (WCAG ratio; the outline is dark, so the colour edge is what the ratio measures): dark mark 4.56 on a dark Windows taskbar, 3.58 on white, 3.38 on a dark browser tab; light mark 4.93 on a light taskbar.
- Android adaptive icon: layers 108 dp; the safe zone is a circle of 66 dp, so the square foreground is at most 66/√2 = 46.7 dp a side (43 percent of the layer), centred; the mask shows the middle 72 dp (circle or squircle). Background layer lavender, foreground navy, monochrome layer one colour (the same shape).
- The favicon SVG has no `shape-rendering="crispEdges"` (the outline is not on whole pixels) and no `prefers-color-scheme` switch.

## 4. Still unverified, and how the build checks it

| Rule | Status | How it is checked |
|---|---|---|
| iOS and the App Store refuse an alpha channel; the system rounds the corners | from memory (Apple's page did not load for the fetch) | the mobile PNGs are written opaque (no alpha channel), and an Xcode asset-catalog build or a TestFlight upload shows any refusal; a test asserts no transparent pixel |
| macOS shows an icon that is not in the rounded template without a plate | **checked: it does not** (macOS 26.5.2, the icon as the system draws it): the system adds a plate. So macOS keeps the template tile; a macOS 26 Icon Composer `.icon` is a possible later task | look check by Masty on starpower |
| `StoreLogo.png` and the tile logos may be transparent | the Microsoft page is silent | kept as an opaque tile, so not at risk |
| How a real Windows 11 taskbar, a browser tab and a Linux dock show the outlined mark | not seen on a real screen | real-screen screenshots before merge: Windows 11 taskbar and desktop, a browser tab, a Linux dock (Maricon) |
| The Android launcher cuts the mark where the 66 dp circle says | read from Android's page, not seen | an emulator screenshot with a circle and a squircle mask when #49136 is built |

## 5. History (one line)

On 2026-12-03 the operator saw the tile-less and tiled options on busy wallpapers (including a soft shadow and a thin outline), chose the solid thin outline and bare blocks everywhere the platform allows a transparent icon, and chose style 8 for the phones.
