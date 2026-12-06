# SPEC: The Omarchy themes for AgentMux (2026-12-04)

**Status:** implemented — the Omarchy themes shipped in PR #9126 (#49218): the 24 palettes are the only themes and Anduril Bluechip is the default. Owner of the spec: Rafe@narko; build: Loap@narko.

**Area:** themes

## Requirement

AgentMux gets a skin that carries the Omarchy desktop's look across the whole app, in Omarchy's current themes: the flat, hard-cornered, monospace look the agent conversation already has, extended to the chrome (title bar, tabs, status bar, panels, Settings, Kanban, Swarm, menus, pickers). Omarchy moves fast, so the skin is generated from Omarchy's own theme files at a pinned commit and is kept current by a check, not by hand. On Linux the person can have AgentMux follow the theme Omarchy has active. The default look does not change: the skin is a choice in Settings > Appearance.

## What was read

Omarchy: `omacom/omarchy` (MIT, "Copyright (c) David Heinemeier Hansson"), branch `quattro`, **commit `2898423976d596c49128a8038b9e8131fa60964e`** (2026-12-04T23:04Z, "Resync the clock when a network connection comes up"). The latest release, v4.5.0 (2026-11-05), is older than the branch, so the branch head is the pin. Every value below is from that commit. AgentMux: current main of this repository.

## 1. What the Omarchy look is

**One shared skin, and a palette per theme.** The skin is the same in all 24 themes; only the colours change.

The shared skin (`default/hypr/looknfeel.lua`, `config/ghostty`, `default/themed/shell.toml.tpl`):
- Corners: `rounding = 0`. Hard corners everywhere.
- Borders: `border_size = 2` on a focused window, drawn in the theme's accent (a two-colour gradient at 45 degrees in the default; the theme's `hyprland.lua` replaces it); the inactive border is a muted grey at about 65% alpha. Controls in the Omarchy shell use a 1px border at 40% alpha with a 4% fill (`[controls]` in `shell.toml.tpl`).
- Depth: `shadow` and `blur` are both off. Nothing floats on a drop shadow; surfaces are flat fills with a hairline.
- Gaps: `gaps_in = 5`, `gaps_out = 10` between windows.
- Type: `JetBrainsMono Nerd Font` for the terminal and as the system monospace; the bar and the group bars use monospace at 12 (size 26 for the bar's height at base 12).
- Density: tight. Bar height 26, group bar 22, 12px type.

The palette per theme lives in `themes/<name>/colors.toml`: 24 required keys, all `#rrggbb` (`mode` is the one non-colour key):

| Group | Keys |
|---|---|
| Mode | `mode` = dark or light |
| Surfaces | `background`, `dark_background`, `darker_background`, `lighter_background` |
| Text | `foreground`, `dark_foreground`, `light_foreground`, `bright_foreground` |
| Emphasis | `accent`, `selection`, `muted` |
| Hues | `red`, `yellow`, `green`, `cyan`, `blue`, `magenta`, and the five `bright_` ones (`bright_red`, `bright_yellow`, `bright_green`, `bright_cyan`, `bright_blue`, `bright_magenta`) |

A theme may add `orange`, `brown` and splash keys; they are ignored here. A theme older than `colors.toml` is converted from its terminal file by Omarchy itself (`omarchy-theme-colors-from-alacritty`), so every theme the person can have active has a `colors.toml` in the active theme folder.

The 24 themes at the pinned commit: 19 dark (anduril-bluechip, catppuccin, ethereal, everforest, gruvbox, hackerman, jade-horse, kanagawa, last-horizon, lumon, matte-black, miasma, nord, retro-82, ristretto, solitude, starship, tokyo-night, vantablack) and 5 light (catppuccin-latte, flexoki-light, lupine, rose-pine, white). Five of them AgentMux already ships under its own palettes (catppuccin, catppuccin-latte, gruvbox, nord, tokyo-night); the skin's versions are Omarchy's values and are separate choices.

## 2. The agent conversation look, extended

**What the agent pane already is, and matches Omarchy's skin:** hard corners (`--radius-sm` to `--radius-xl` are all 0 in `theme.scss`), flat surfaces with a hairline (`--border-color`), a 2px focus ring (`--pane-ring-width`), no shadows on the pane, and the conversation set in the monospace stack at 15px (`--font-agent-size`, `--font-mono`).

**What does not match yet:** the chrome. Title bar, tabs, status bar, menus, Settings and the Kanban set their text in `--font-sans` at 14px, use the shadow scale (`--shadow-md` to `--shadow-modal`) on menus and modals, use a looser rhythm (`--space-*` of 8, 12, 16) and carry no accent border on the focused part. That is the gap the skin closes.

**One token map, not per-component CSS.** AgentMux's themes are already token sets: a theme file (`frontend/app/themes/<name>.scss`, about 65 declarations, plus its contrast tests) overrides the colour tokens, and components read only tokens. The skin is two layers of tokens, selected by two attributes on `:root`, so no component stylesheet changes:

**(a) The shape layer**, one block under `[data-skin="omarchy"]`, the same for every palette:

| Token | Skin value | Why |
|---|---|---|
| `--font-sans`, `--font-mono` | the skin's stack: `"JetBrains Mono NL", "Hack", Consolas, Menlo, monospace`; other themes keep Hack | chrome in monospace, as the agent pane is |
| `--font-sans-size` | 13px (a 12px option) | Omarchy's 12px, one step looser for readability |
| `--shadow-sm` to `--shadow-modal` | `none` | Omarchy's shadows are off; a hairline carries the edge |
| `--space-2` to `--space-4` | 5px, 10px, 14px | Omarchy's 5 and 10 gaps |
| `--pane-ring-width` | 2px (already) | border_size 2 |
| `--border-color` | the foreground at 40% alpha for controls, the accent for the focused edge | `[controls]` and the active border |
| `--radius-*` | 0 (already) | rounding 0 |

**(b) The palette layer**, one block per theme under `[data-theme="omarchy-<name>"]`, derived from `colors.toml`. The mapping below was read off AgentMux's own tokyo-night theme against Omarchy's tokyo-night, where the two agree to within a shade:

| AgentMux token | From Omarchy key |
|---|---|
| `--main-bg-color` (alpha follows `--window-opacity`) | `background` |
| `--panel-bg-color` | `dark_background` at 0.6 alpha |
| `--block-bg-color`, `--block-bg-solid-color` | `darker_background` |
| `--modal-bg-color`, `--menu-bg-color` | `lighter_background` (menu one step brighter) |
| `--menu-edge-color`, `--grey-text-color` | `muted`, `dark_foreground` |
| `--main-text-color` | `bright_foreground` |
| `--secondary-text-color` | `foreground` |
| `--accent-color`, `--accent-color-rgb` | `accent` |
| `--link-color` | `cyan` |
| `--border-color`, `--hover-bg-color`, `--highlight-bg-color`, scrollbar tokens | `accent` at 0.18, 0.07, 0.14, 0.5 alpha; `--highlight` also `selection` |
| `--error-color`, `--warning-color`, `--success-color` | `red`, `yellow`, `green` |
| `--on-error-color` | `background` |
| `--term-black` to `--term-white` and the bright eight | the terminal palette as Omarchy's `*.tpl` terminal templates write it: `background`, the six hues, `foreground`; `muted` and the `bright_` ones above |
| `--term-background`, `--term-foreground` | `background`, `foreground` |
| the Tailwind sync tokens (`--color-*`) | unchanged: they read the tokens above |

A light theme (`mode = "light"`) also sets `data-theme-polarity="light"`, as AgentMux's light themes do now.

**The contrast rule stays.** AgentMux's themes carry tests that every status colour reads at 4.6:1 on its surface (`status-text`, `on-error-text`, `accent-text`, `text-tokens`). Omarchy's palettes were not made for that rule: a few will fail it. The generator therefore moves a colour's lightness (OKLCH, `frontend/app/theme/oklch.ts`) until it reads, for the text-bearing tokens only (`--error-text-color` and its siblings, `--accent-text-color`), and leaves the theme's own colour for fills and borders. Which themes needed this is printed by the generator, so the list is data, not a guess.

## 3. Themes and the Linux follow option

> **Decision after the live review (2026-12-05).** The Omarchy look is the app's only look, not a skin beside AgentMux's own: the other themes are removed, the 24 palettes are the theme list in the order Omarchy gives them, and the first, Anduril Bluechip, is the default and has no name of its own. There is no "Skin" row; the logo menu's Theme submenu and Settings > Appearance list the palettes. A window or setting that names a removed theme shows the default. The rest of this section is what was designed before that decision.

**Which palettes: all 24, generated.** Each is a data row, not code: the cost of the 24th is the same as the first. The picker lists them under an "Omarchy" group beside AgentMux's own, dark and light in separate sub-lists. If the operator prefers a first release of fewer, the order by how widely the palettes are known is tokyo-night, catppuccin, catppuccin-latte, gruvbox, nord, everforest, kanagawa, rose-pine, flexoki-light, matte-black; the rest are Omarchy's own and follow.

**Settings > Appearance.** A new "Skin" row: "AgentMux" (the default, as today) or "Omarchy". Choosing Omarchy sets `data-skin` and lists the 24 palettes as the theme choices. The default for everyone stays the current look; nothing changes until the person picks it.

**On Linux, "Follow Omarchy's theme".** A switch shown only where Omarchy is installed (the file `~/.local/state/omarchy/current/theme.name` exists). Off by default. When on, AgentMux applies whatever theme Omarchy has active and switches when it changes.
- *Where Omarchy keeps it:* `~/.local/state/omarchy/current/theme.name` (the active theme's folder name, written last by `omarchy-theme-set`), `~/.local/state/omarchy/current/theme.generation` (a counter, bumped per switch), and `~/.local/state/omarchy/current/theme/colors.toml` (the active palette, a copy of the theme's, including a user-installed theme from `~/.config/omarchy/themes/`).
- *How to watch it:* `omarchy-theme-set` replaces the whole `current/theme` folder (it removes it and moves the new one in), so a watch on `colors.toml` itself breaks on every switch. srv watches the directory `~/.local/state/omarchy/current/` (the `notify` crate it already uses for files) for a change to `theme.name` or `theme.generation`, waits 300 ms for the folder swap to finish, reads `current/theme/colors.toml` (retrying twice if it is mid-swap), and sends the palette to the windows as an event. A window applies it as a runtime override of the palette-layer tokens, using the same derivation as (b) in the browser, so a user-installed Omarchy theme works without being shipped. A bundled palette with the same name is used when the read fails.
- *What it sets:* skin Omarchy plus the palette of the active theme, in every window that has no theme of its own (the per-window theme still wins, as in `SPEC_PER_WINDOW_THEME_AND_OPACITY_2026_10_12`). Turning the switch off returns to the theme the person had before.
- *Light and dark:* the theme's `mode` sets the polarity.
- *No Omarchy:* the switch is hidden. A person who removes Omarchy with the switch on gets the last palette applied and a line in Settings saying Omarchy is not found.

## 4. Keeping it current, and attribution

**Generator from a pinned commit.** `scripts/gen-omarchy-skin.mjs` reads a vendored snapshot, `schema/omarchy-themes.json` (the 24 palettes and the pinned commit), and writes `frontend/app/themes/omarchy/_generated.scss` and the TypeScript list the picker reads. `--check` fails when the generated files differ from the snapshot, as `gen-rpc-stubs.mjs --check` does. `scripts/update-omarchy-skin.mjs <commit>` refreshes the snapshot from a commit of `omacom/omarchy`, validates every palette (24 keys, `#rrggbb`) and prints the palettes that changed.

**A check that says when upstream moved.** A scheduled workflow, weekly, with the owner line the other scheduled workflows have, compares `quattro`'s `themes/` tree with the pinned snapshot (the tree's hash, one API call). When palettes differ it keeps one standing issue open (updated or closed in place, as `release-watch` does) naming the themes that changed. A person or agent then runs the update script and opens one PR. It never changes AgentMux by itself.

**Attribution (MIT).** Omarchy's licence text and copyright line are kept in the repository's `NOTICE` file and `licenses/` folder (where the other bundled third-party material is recorded) with the pinned commit, and the generated files carry a header with the same. The palettes inside Omarchy's themes follow upstream projects' own licences (Catppuccin, Tokyo Night, Gruvbox, Nord, Rose Pine, Kanagawa, Everforest, Flexoki and others): the build lists each theme's origin in the notice, checked per theme before the first release, and any theme whose origin is not permissively licensed is left out until it is cleared.

## 5. Design previews, for the operator before any PR

Three surfaces in two palettes, taken from a task dev build of this repository with a throwaway theme file holding the shape layer and the palette layer for each, never committed:
1. **The agent pane with its tab bar and status bar** (the conversation look, and the chrome around it, where the change is largest).
2. **Settings > Appearance** (the Skin row and the picker).
3. **The Kanban** (dense surfaces, status colours, the contrast rule at work).

Palettes: **tokyo-night** (dark; the most widely used, and one AgentMux already has under its own values, so the difference is visible) and **rose-pine** (light, the one light theme that also reads unlike our light themes). Each surface is shown in AgentMux's current look beside the skin. The six images are written to a folder named in the task and linked from the task note; they are screenshots for the operator, not part of the PR.

## Not in this spec

- Window management, the Hyprland layout, wallpapers, the Omarchy bar and launcher: AgentMux is an application, not the desktop.
- Omarchy's terminal fonts: the Omarchy skin uses the bundled no-ligatures build, JetBrains Mono NL, the one JetBrains family CI allows (CEF 152 draws repeated punctuation as blank cells with the ligature builds); other themes keep Hack.
- Changing the default look.

## Build (#49218), after approval

1. The generator, the snapshot, the check and the notices.
2. The shape layer and the 24 palettes, with the contrast moves, and the picker.
3. The Settings row, and on Linux the follow switch with the srv watch.
4. The weekly upstream check.
5. Look checks on macOS and Linux per the rule for visual changes, and the follow switch tested on a Linux machine running Omarchy.

Open choices for the operator: all 24 palettes at once or the first ten (section 3); the chrome type at 13px or 12px (section 2); whether the Omarchy skin should apply to the Kanban and Swarm densities now or in a second step (it needs only tokens, so the recommendation is now).
