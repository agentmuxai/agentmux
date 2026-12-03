# The AgentMux app icon

Four flat sources, each a few square rectangles on a 512 unit canvas, no gradients:

| File | Use |
|---|---|
| `agentmux-dark.svg` | The default: four blocks edge to edge on a transparent background, each with a solid dark outline, blocks in one blue-violet. Wherever only one icon is possible (Linux, the portable exe, the tray, the favicons, the macOS app icon) this is the one. |
| `agentmux-dark-taskbar.svg` | The dark icon with a white outline instead of the dark one, for a dark Windows taskbar and title bar, where a dark outline vanishes: the Windows exe and window icon (`agentmux.ico`) and the dark taskbar set (`unplated`). |
| `agentmux-light.svg` | The same shape in a deeper blue-violet, for a light taskbar (Windows picks it when the taskbar is light). |
| `agentmux-tile.svg` | The tiled icon: a dark square tile with the four blocks inset. Kept where a platform needs an opaque icon (the MSIX tile and Store logos, the apple-touch icon) and as the source of the marks the app draws for itself. |

The three bare sources have no tile. Each block is an outer rectangle in the outline colour (`#111016`) with the mark colour inside it, inset 12 units, so the outline is a ring inside the block: the blocks keep their full-bleed outer edges and the gaps between them stay transparent. The outer edges sit on a 16 px grid: on a 512 unit canvas every outer edge is a multiple of 32 units, so it lands on a whole pixel at 16, 32, 48 ... px (at 24 px some edges fall on half pixels). At 16 px: bar 16 x 3, tall block 7 x 11, right blocks 7 x 4, gaps 2 px, and 3 px between the two right blocks. Keep it that way when you change them. The decision and the exact numbers are in `docs/specs/REPORT_APP_ICON_FINAL_2026_12_03.md`.

## Regenerating

```
node scripts/gen-app-icons.mjs           # write every raster
node scripts/gen-app-icons.mjs --check   # fail if a committed file isn't what the SVGs draw
```

No image tools needed: the script reads the rectangles from the SVGs and draws them itself, so it writes the same bytes on every machine. A test (`scripts/gen-app-icons.test.mjs`) fails when a committed icon is out of date.

## What it writes

- Linux: `assets/linux/icons/hicolor/<size>/apps/agentmux.png` (16 to 512), the dark icon.
- Windows: `crates/cef/resources/win/agentmux.ico` (16, 24, 32, 48, 64, 256), the dark icon with the white outline, used by the exe, the launcher, srv and mcp.
- Windows, the light one: `crates/cef/resources/win/agentmux-light.ico` (same sizes), embedded in the host as resource 2 beside the dark one (resource 1). The window and taskbar icon follow the Windows theme: dark while Windows is dark, this one while it is light, switching live (`crates/cef/src/client/window_icon.rs`). The exe's own icon, in Explorer, stays the dark one.
- The frontend's `frontend/app/asset/agentmux-icon.png` (256), and the tray and notification PNGs `assets/favicon-{71,150,300}x*.png`.
- MSIX (`packaging/msix/assets/`): `Square44x44Logo.targetsize-N_altform-unplated.png` (dark mark, white outline) and `..._altform-lightunplated.png` (light mark) for the taskbar, both bare; Windows picks the light-taskbar one when the taskbar is light. The Store and tile logos (`StoreLogo`, `Square44x44Logo`, `Square71/150/310`, `Wide310x150`) keep the opaque tile (drawn from `agentmux-tile.svg`).
- macOS: `assets/macos/agentmux-1024.png`, unchanged: the blocks on the dark rounded template tile (from `agentmux-tile.svg`). A bare icon was tried and not shipped: macOS 26 puts its own light-grey plate under an icon that fills its canvas and shrinks the blocks to 60% of it (look check, #49133). `scripts/package-macos.sh` builds `AgentMux.icns` from it. `crates/launcher/resources/menubar-template.png` is the blocks alone, black on transparent (macOS colours a template image from its alpha); it is hand-placed and unchanged.
- The mark the app draws for itself, the four tiled-icon blocks alone with no tile: `frontend/app/asset/logo-mark.svg` (the loading spinner, the empty-pane logo, the empty tab), `crates/launcher/resources/logo.png` (the native splash on Windows, macOS and Linux; 256 x 256 RGBA, the size `build.rs` reads), and, by hand, the inline SVG in `index.html`'s `#startup-loading` (a test keeps it equal to `logo-mark.svg`).
- The web set, `assets/icon/web/` (for the landing and docs sites, which live in other repos): `favicon.svg` (the dark icon, one icon with no colour-scheme switch: the blue-violet and the dark outline read on a dark tab strip and a light one), `favicon-32.png` and `favicon-32-dark-mode.png` (the same file: kept so a site that links the second keeps working), `apple-touch-icon-180.png` (the opaque tile: iOS puts transparent pixels on black), `favicon.ico`. Use them as:

```html
<link rel="icon" href="/favicon.svg" type="image/svg+xml">
<link rel="icon" href="/favicon.ico" sizes="48x48">  <!-- Safari and others without SVG favicons -->
<link rel="apple-touch-icon" href="/apple-touch-icon-180.png">
```

## Record

- 2026-11-03, Agent1@narko: the operator picked variant 1 (mono, dark tile) as the app icon everywhere and variant 5 (mono, light, with an edge) only where a platform switches on the theme by itself (the SVG favicon, the Store's light-taskbar assets). Sources and every raster landed in #6358.
- 2026-11-04, Agent1@narko: the app's own marks (pre-splash, native splash, loading spinner, empty-pane logo, empty tab) draw the four blocks instead of the old brain.
- 2026-11-05, Clamk@narko: the operator asked for the new mark wherever the old brain still showed. The README opens with it (`<picture>`: the dark icon on dark themes, the light one on light) and the alpha warning follows directly below; the splash image is `crates/launcher/resources/logo.png`.
- 2026-12-03, Loap@narko: the operator asked to drop the black tile and put the blocks on a transparent background stretched to the edges, chose a thin solid outline, and chose the bare outlined mark for macOS too (#49133). The tile stays for the MSIX Store and tile logos and the apple-touch icon; the mobile icons (a separate repository) follow in #49136.
