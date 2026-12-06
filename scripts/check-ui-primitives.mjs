// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// check-ui-primitives.mjs — CI ratchet for the line-style component set.
//
// docs/specs/SPEC_UI_LINE_STYLE_COMPONENT_SYSTEM_2026_10_05.md §7
//
// THE RULES. Controls come from frontend/app/element/ui/ and follow its line
// style. The counts below may not go up compared with the base branch (the
// merge-base with origin/main, or $GITHUB_BASE_REF):
//
//   1. buttons      hand-rolled `<button` elements in .tsx outside element/ui/,
//                   per file. A hard zero everywhere, the agent pane included
//                   (#13044): a file passes only through BUTTON_ALLOWLIST below, with a
//                   reason.
//   2. solidFills   SCSS rules on a control (a button, tab, toggle or an
//                   active/primary/confirm/danger state) whose background is a
//                   solid `var(--accent-color|--error-color|--success-color)`
//   3. radius       `border-radius` values other than 0, `var(--radius-*)`,
//                   50%, inherit or none, per file (SPEC_HARD_CORNERS_2026_05_26).
//                   A hard zero everywhere, like rules 1 and 8.
//   4. undefinedVars `var(--x)` where `--x` is declared nowhere in frontend/
//                   (not in SCSS/CSS, not set from TS). Every use silently
//                   takes its fallback: settings.scss's `--panel-bg-alt` was
//                   a fixed grey in every theme.
//
// Five more hold the shared scales (SPEC_MOTION_TIERS_AND_STYLESHEET_DRY_
// 2026_10_15.md §6.6, item 20, and §6.3, item 10), all per file, in SCSS/CSS:
//
//   5. durations    raw times (`120ms`, `0.5s`) in transition and animation
//                   declarations, where a `--duration-*` token belongs. A hard zero
//                   everywhere: DURATIONS_ALLOWLIST names Font Awesome's `0s`
//                   defaults, which are its API and no time. The reduced-motion
//                   times are the unscaled tokens `--motion-reduced-neutral` and
//                   `--motion-reduced-nudge`.
//   6. fontSizes    `font-size` given as a raw px or rem value, not a
//                   `--text-*` or `--glyph-*` token
//                   A hard zero everywhere: FONT_SIZES_ALLOWLIST names the
//                   display sizes of one-off artwork. A size between two steps,
//                   or a glyph shared by several places, is a token in theme.scss.
//   7. fallbacks    `var(--x, …)` where `--x` is set on `:root` itself, outside
//                   any at-rule: the fallback can never apply, and a wrong one
//                   misleads (`var(--radius-sm, 4px)` renders 0)
//   8. zIndex       `z-index` given as a raw number, not a `--z-*` token. A hard zero
//                   everywhere: Z_INDEX_ALLOWLIST names the files that hold xterm's
//                   own numbers. A number that only orders a component's children
//                   is a token in theme.scss's "Inside one component" block.
//   9. focusRings   `:focus-visible` rules that draw their own ring (an
//                   outline or box-shadow) instead of `@include
//                   mixins.focus-ring`. `outline: none` alone doesn't count,
//                   nor does the shared ring: mixin bodies are skipped.
//                   A hard zero everywhere, with no allowlist.
//
// And two for the colour scheme (docs/reports/REPORT_TOOLCHAIN_PANE_THEME_
// INTEGRATION_2026_10_19.md §6), per file; the first in SCSS/CSS outside the theme files:
//
//  10. colours      colour literals (`#ef4444`, `rgba(245, 158, 11, 0.1)`,
//                   `hsl(…)`) where a theme token belongs: a literal is one
//                   colour in all twelve themes, light ones included. Pure
//                   black and white (shadows, scrims) and colours built from
//                   a token (`rgba(var(--x-rgb), 0.2)`, `rgb(from var(…) …)`),
//                   a palette token set on `:root`, and lines under a
//                   `stylelint-disable color-no-hex` don't count. A literal in a
//                   SCSS `$variable` (a map too) or an `@include` argument counts.
//
//                   `node scripts/check-ui-primitives.mjs --list colours` (or `tsColours`)
//                   prints each file's literals with line numbers and a total, and checks nothing.
//
//  11. tsColours    colour literals in .ts/.tsx (an inline `style`, a canvas or SVG
//                   fill, a generated palette), per file, other than pure black and
//                   white. Comments don't count; a line marked `// colour: fixed`
//                   (or the line after a `// colour: fixed` comment) doesn't either:
//                   a brand mark, a user-pickable palette, a fallback for a page
//                   that has no stylesheet. A chrome colour is a `var(--…)` token.
//                   A hard zero everywhere: TS_COLOURS_ALLOWLIST names the
//                   files that hold a palette, a brand mark or a fallback, with a count.
//
// One for the tag and badge family (docs/specs/SPEC_UI_PANEL_PRIMITIVE_2026_10_29.md §9.5), per
// file, in SCSS/CSS outside element/ui/:
//
//  13. tags         a rule whose class name ends in badge, chip, tag, pill or ribbon and that
//                   gives itself a box (a padding, a font-size, and a border-radius or a
//                   background): a tag drawn by hand, where `Tag` belongs. A rule marked
//                   `// tag: fixed` (on its selector line, above it or inside it) doesn't count:
//                   a control that is not a tag but is named like one, a third party's markup.
//                   A hard zero everywhere: a new rule of this kind fails until it uses `Tag`
//                   or carries the marker with its reason.
//
//  14. nativeTitles `title=` on a lowercase JSX element (a button, span, div ...) in .tsx
//                   outside element/ui/, a hard zero everywhere apart from
//                   CONTROL_TITLES_ALLOWLIST (also still compared per file against the base
//                   branch). The browser's own tooltip waits 0.5 to 1 s. A hover label is:
//                     - on text (a cell, a truncated name, a dot): `{...tip(text)}`
//                       (element/tip.ts), an attribute, no wrapper, shown by the shared
//                       tooltip, so table and inline layout stay as they are;
//                     - on a control: `<Tooltip>`, Button / IconButton's tooltip.
//                   Never `tip()` on an element that is itself `disabled` (it gets no pointer
//                   events): disabledTips, a hard zero; put it on a wrapper.
//                   `option`, `optgroup`, `iframe` and an element marked
//                   `data-native-title` don't count. A title on a control (button, a,
//                   input, select, textarea, summary) is also counted as controlTitles
//                   (CONTROL_TITLES_ALLOWLIST), whose entries are the only native titles left.
//
//  15. textFields   a hand-written text `<input>` or `<textarea>` in .tsx outside element/ui/, per
//                   file. A text field is `TextInput`, `TextArea`, `NumberInput` or `FilterInput`
//                   from element/ui/. A checkbox, radio, range, file or colour input does not count,
//                   nor does an element marked `data-raw-text-field="<why>"` (a field the kit cannot
//                   be: an inline editor that takes a label's place, the prompt composer, a hidden
//                   anchor). The mark needs a reason and the field an `aria-label` or `aria-labelledby`
//                   of its own: rawFieldProblems, a hard zero. Selecting text by dragging
//                   past a field's edge is guarded for every field (element/ui/text-drag.ts), so
//                   this rule is about one look and one set of behaviours, not about that guard.
//
//  16. menus        a menu drawn or opened outside the kit's `Menu` (element/ui/Menu.tsx), per file in
//                   .tsx outside element/ui/: `role="menu"`, `<FlyoutMenu`, `<PopoverMenu`, `<MenuButton` and
//                   `showContextMenu(`. The app grew four menu systems; the kit's Menu is the one (anchored,
//                   upward, keyboard-driven), so the count only goes down as each is converted. A hard zero
//                   everywhere: MENUS_ALLOWLIST names the three window-chrome menus left, each with why.
//
//  17. closeControls  a close, dismiss or remove control built outside the kit's `CloseButton`
//                   (element/ui/CloseButton.tsx), per file in .tsx outside element/ui/: an `icon="xmark"` or
//                   `icon="close"`, a `fa-xmark` / `fa-close` class, `makeIconClass("xmark")`, or a `✕`, `✖` or
//                   `&times;` glyph. Every close in the app highlights red on hover from the one shared control, with
//                   an accessible name and a keyboard focus ring; a hand-made one has its own hover, or none. A hard
//                   zero everywhere: CLOSE_CONTROLS_ALLOWLIST names the ✕ that is a status mark, not a control.
//
//  18. discardedClicks  a kit `Button`, `IconButton` or `CloseButton` whose `onClick` throws the promise of its
//                   action away (`onClick={() => void save()}`), per file in .tsx outside element/ui/. The
//                   kit's button locks and shows its spinner only while the handler's promise is pending
//                   (SPEC_BUTTON_PRESSED_AND_PENDING_FEEDBACK_2026_11_20.md), so `() => save()` is the
//                   handler; a `void` hides the promise from it. A quick action that really has nothing to
//                   wait for (open a link, reveal a file, copy) says so with `// quick action` on the line
//                   or the line above, and so does one that waits for a person (a file picker or a confirm).
//
// A count above the base's fails: use the element/ui/ components instead. A
// count below it is reported and passes. There is no checked-in baseline:
// one used to live in scripts/ui-primitives-baseline.json, and since every
// migration PR edited it, each merge put the others into conflict. Comparing
// with the base branch gives the same ratchet with nothing to keep in sync.
//
// Why a script and not stylelint: stylelint isn't run in CI (see
// scripts/check-no-transition-all.sh), and rule 2 needs SCSS nesting resolved.
//
// Usage:
//   node scripts/check-ui-primitives.mjs   # working tree vs the base branch

import { spawnSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { isMain } from "./lib/is-main.mjs";

const REPO_ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const FRONTEND = join(REPO_ROOT, "frontend");
const UI_DIR = "frontend/app/element/ui/";

// ── File walking ────────────────────────────────────────────────────────────

function walk(dir, out = []) {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
        if (entry.name === "node_modules" || entry.name === "dist") continue;
        const full = join(dir, entry.name);
        if (entry.isDirectory()) walk(full, out);
        else out.push(full);
    }
    return out;
}

const rel = (p) => relative(REPO_ROOT, p).split(sep).join("/");
const isTest = (p) => /\.test\.(tsx?|mjs)$/.test(p);

// ── Rule 1: hand-rolled buttons ─────────────────────────────────────────────

/** Menu surfaces that are not the kit's `Menu`: a hand-made role="menu", the older menu components, the JS context menu. */
export function countMenus(source) {
    return (stripScriptComments(source).match(/role="menu"|<(?:FlyoutMenu|PopoverMenu|MenuButton)\b|\bshowContextMenu\(/g) ?? []).length;
}

/** The Font Awesome names a ✕ goes by (the `fa-` classes and the icon names the kit's IconButton takes). */
const CLOSE_ICON_NAMES = "xmark|xmark-large|close|times|circle-xmark|square-xmark|rectangle-xmark|circle-x|square-x|window-close|x";

/**
 * A ✕ drawn as a close, dismiss or remove control: an icon name (as a prop or a data row), a Font Awesome class, a
 * glyph (the ✕ and ✖ anywhere; the × and ⨯ and the entities where they stand alone in a tag or a string, so "×3",
 * a size like "1.5×" and the ✗ that marks a failed state are not it), or a control that only says Close or Dismiss in
 * its label (a CloseButton, which is the kit's, is taken out first), or a plain Button whose only text is Close or
 * Dismiss (use CloseButton with `text`).
 */
export function countCloseControls(source) {
    const code = stripScriptComments(source);
    const marks = new RegExp(
        [
            `\\bicon\\s*[=:]\\s*\\{?\\s*["'](?:${CLOSE_ICON_NAMES})["']`,
            `\\bfa-(?:${CLOSE_ICON_NAMES})(?![-\\w])`,
            `makeIconClass\\(["'](?:${CLOSE_ICON_NAMES})["']`,
            "[✕✖]",
            "&(?:times|#215|#10005|#10006|#x2715|#x2716);",
            "[>\"'`]\\s*[×⨯]\\s*[<\"'`]",
        ].join("|"),
        "g"
    );
    // A label that says Close or Dismiss on anything but the kit's own CloseButton, whose label is its name.
    const labels = [...code.matchAll(/(?:aria-label|label)=(["'])\s*(?:Close|Dismiss)\b[^"']*\1/g)].filter(
        (m) => !code.slice(code.lastIndexOf("<", m.index), m.index).startsWith("<CloseButton")
    );
    // A plain kit Button whose only text is Close or Dismiss: it keeps the default grey hover, not the close red.
    const textButtons = code.match(/<Button\b[^<]*?>\s*(?:Close|Dismiss)\s*<\/Button>/g) ?? [];
    return (code.match(marks) ?? []).length + labels.length + textButtons.length;
}

/** A host stylesheet that sets the hover or press of the kit's close button, which would take the red from it. */
export function closeHoverOverrides(source) {
    return (stripComments(source).match(/\.ui-close[^{}]*:(?:hover|active)[^{}]*\{/g) ?? []).length;
}

const KIT_BUTTONS = new Set(["Button", "IconButton", "CloseButton"]);

/**
 * `source` with its block comments and whole-line `//` comments blanked to spaces: the same offsets and line breaks.
 * A `/*` begins a comment only after a space, a line start or one of `{(;,}>`: not inside a string such as
 * `accept="image/*"`, which would otherwise blank the code up to the next real comment.
 */
function blankComments(source) {
    const blank = (text) => text.replace(/[^\n]/g, " ");
    return source.replace(/(?<![^\s{(;,}>])\/\*[\s\S]*?\*\//g, blank).replace(/^[ \t]*\/\/.*$/gm, blank);
}

/**
 * The kit buttons whose `onClick` is an arrow function that starts with `void` (`() => void save()`, with a block
 * too, and with typed parameters: `(e: MouseEvent) => void save(e)`), so the button never sees the promise. Code in
 * a comment doesn't count (a line comment, a block comment, or a JSX comment). A line that says `quick action` (on it
 * or above) doesn't count.
 */
export function countDiscardedClicks(source) {
    const lines = source.split("\n");
    const code = blankComments(source);
    let n = 0;
    for (const m of code.matchAll(/\bonClick=\{\s*(?:async\s*)?(?:\([^)]*\)(?:\s*:\s*[\w<>[\]|.\s]+?)?|\w+)?\s*=>\s*(?:\{\s*)?void\s/g)) {
        const before = code.slice(Math.max(0, m.index - 600), m.index);
        const tag = [...before.matchAll(/<([A-Za-z][\w.]*)/g)].at(-1)?.[1];
        if (!KIT_BUTTONS.has(tag)) continue;
        const at = code.slice(0, m.index).split("\n").length - 1;
        if (/quick action/.test(lines[at]) || /quick action/.test(lines[at - 1] ?? "")) continue;
        n++;
    }
    return n;
}

export function countButtons(source) {
    return (stripScriptComments(source).match(/<button\b/g) ?? []).length;
}

/**
 * The only hand-rolled `<button>`s allowed: the file,
 * how many, and why the kit's Button / IconButton can't be it. Adding a line
 * here is a design decision for the kit's owner, not a way past the check.
 */
export const BUTTON_ALLOWLIST = {
    "frontend/app/window/window-controls.win32.tsx": {
        max: 3,
        reason: "Windows caption buttons (minimise, maximise, close) draw the OS's own glyphs and hover fills",
    },
    "frontend/app/window/window-controls.darwin.tsx": {
        max: 3,
        reason: "macOS traffic lights are round coloured dots, not a line control",
    },
    "frontend/app/window/logo-menu.tsx": {
        max: 1,
        reason: "the window-chrome menu trigger: the hand-drawn AgentMux mark (a 5x5 grid of rects) that must stay pixel-exact, inside the drag region",
    },
    "frontend/app/element/PaneTabStrip.tsx": {
        max: 1,
        reason: "the tab strip's own add (+) control: drawn glyph, sized to the tab (its close is the kit's CloseButton)",
    },
    "frontend/app/statusbar/StatusBar.tsx": {
        max: 1,
        reason: "the version readout uses the status bar's stat-button recipe (full-height, inset focus ring)",
    },
    "frontend/app/statusbar/SystemStats.tsx": {
        max: 2,
        reason: "the CPU and Disk readouts use the status bar's stat-button recipe (full-height, inset focus ring)",
    },
    "frontend/app/statusbar/TokenUsageIndicator.tsx": {
        max: 1,
        reason: "the token readout uses the status bar's stat-button recipe (full-height, inset focus ring)",
    },
    "frontend/app/element/markdown-media.tsx": {
        max: 1,
        reason: "the round play overlay on a video poster is a solid accent disc over the picture; the kit never fills",
    },
};

/** The z-index numbers that are not ours to re-token: xterm.js's own layers. Every other z-index is a `--z-*` token. */
export const Z_INDEX_ALLOWLIST = {
    "frontend/app/view/term/xterm.css": {
        max: 8,
        reason: "xterm.js's own stylesheet: its layers run from -5 to 10 inside the terminal and are not ours to re-token",
    },
    "frontend/app/view/term/term.scss": {
        max: 2,
        reason: "lifts xterm's scrollbar above xterm's own link layer (2) and helpers (5), so it names xterm's numbers",
    },
};

/** Raw times in `transition` / `animation` that are not a state transition on the shared duration scale. */
export const DURATIONS_ALLOWLIST = {
    "frontend/app/app.scss": {
        max: 2,
        reason: "Font Awesome's 0s delay defaults, which are its API and no time",
    },
};

/** `font-size` values that are glyph or display sizes, or sit between two `--text-*` steps. */
export const FONT_SIZES_ALLOWLIST = {
    "frontend/app/block/block.scss": {
        max: 2,
        reason: "the frame icon button's 45px glyph and the 60px block number in the mask: display sizes of one-off artwork",
    },
    "frontend/app/element/zoomindicator.scss": {
        max: 1,
        reason: "the 48px zoom readout, a display size above the scale",
    },
    "frontend/app/mixins.scss": {
        max: 2,
        reason: "the frame close icon's 25px glyph, and the extra-small avatar's 7px initials, scaled with the avatar (18px * 20/50)",
    },
    "frontend/app/view/browser/browser-view.scss": {
        max: 1,
        reason: "the 48px empty-state icon glyph",
    },
    "frontend/app/view/editor/editor-view.scss": {
        max: 1,
        reason: "the 32px error panel icon glyph",
    },
    "frontend/app/view/agent/styles/_attachments.scss": {
        max: 2,
        reason: "the lightbox icon (64 px) and a 5 px miniature of the file's text in its tile: display sizes, not running text",
    },
};

/** A native `title=` on a control (button, a, input, select, textarea, summary) that has no kit component to take it. */
export const CONTROL_TITLES_ALLOWLIST = {
    "frontend/app/statusbar/InstancePanel.tsx": {
        max: 1,
        reason: "the opacity range slider: a bare input with a title and an aria-label; a Tooltip wrapper would break its row",
    },
    "frontend/app/view/editor/editor-save-as-input.tsx": {
        max: 1,
        reason: "the Save As path input in a tab: its title is the only hint for Enter and Esc, and a wrapper would break the tab's layout",
    },
    "frontend/app/view/editor/viewers/pdf/pdf-viewer.tsx": {
        max: 2,
        reason: "the page and find inputs in the PDF toolbar: their titles carry the shortcut, and a wrapper would break the toolbar's flex row",
    },
    "frontend/app/view/swarm/swarm-view.tsx": {
        max: 2,
        reason: "the row and section select checkboxes: a bare checkbox whose title says why it can't be selected",
    },
    "frontend/app/window/logo-menu.tsx": {
        max: 1,
        reason: "the window-chrome menu trigger, on the button allowlist",
    },
    "frontend/app/window/window-controls.darwin.tsx": {
        max: 3,
        reason: "the macOS traffic lights, on the button allowlist",
    },
    "frontend/app/window/window-controls.win32.tsx": {
        max: 3,
        reason: "the Windows caption buttons, on the button allowlist",
    },
};

/** Colour literals in .ts/.tsx that are a palette a user picks from, a brand mark, a fixed dev-tool or terminal scheme, or a fallback with no stylesheet. */
export const TS_COLOURS_ALLOWLIST = {
    "frontend/app/view/term/termutil.ts": {
        max: 24,
        reason: "the terminal's own colour schemes: the user's terminal theme, not the app's chrome",
    },
    "frontend/app/devtools/agent-pane-perf-section.tsx": {
        max: 19,
        reason: "a dev-only panel with its own fixed dark palette, legible over any theme",
    },
    "frontend/app/devtools/diag-panel.tsx": {
        max: 17,
        reason: "a dev-only panel with its own fixed dark palette, legible over any theme",
    },
    "frontend/perf/hud.tsx": {
        max: 10,
        reason: "the dev performance HUD, with its own fixed dark palette, legible over any theme",
    },
    "frontend/app/element/ProviderLogo.tsx": {
        max: 12,
        reason: "brand marks (Slack and others) drawn in their own colours",
    },
    "frontend/app/block/widget-bridge.ts": {
        max: 9,
        reason: "fallbacks for the widget CSS variables when the theme sets none (a widget's frame has no stylesheet)",
    },
    "frontend/app/init/error-display.ts": {
        max: 7,
        reason: "the fatal error page, painted before any stylesheet or theme has loaded",
    },
    "frontend/app/view/remotes/remotes-sections.ts": {
        max: 6,
        reason: "the palette a user picks a remote's colour from",
    },
    "frontend/app/view/drone/block-registry.ts": {
        max: 5,
        reason: "each Drone block kind's identity colour",
    },
    "frontend/app/view/accounts/muxbus-sign-in-choices.tsx": {
        max: 4,
        reason: "Google's own four-colour mark, drawn in its brand colours",
    },
    "frontend/app/store/command-registry.ts": {
        max: 3,
        reason: "command-palette icon colours: the Anthropic brand colour and two fixed ambers",
    },
    "frontend/app/view/term/termsticker.tsx": {
        max: 2,
        reason: "the paw sticker's own colours on one pane (an easter egg)",
    },
    "frontend/app/view/term/term.tsx": {
        max: 2,
        reason: "xterm's search decoration colours, drawn over the terminal's own scheme",
    },
    "frontend/app/view/settings/sections/appearance-section.tsx": {
        max: 1,
        reason: "a placeholder example string (#1a1a1a), not a colour the app draws",
    },
    "frontend/app/block/blockframe.tsx": {
        max: 1,
        reason: "the default header wash for a non-agent pane, held at the lightness of the tinted header (see its comment)",
    },
};

/**
 * The only menus left outside the kit's `Menu`: the file, how many, and why. All three are window chrome that opens by the
 * drag region and must draw above a native browser pane; the kit Menu has not been tried in a running window for either (the
 * checks are one batch on a machine that can run `task dev`). Flip an entry off when that check passes and the menu moves.
 */
export const MENUS_ALLOWLIST = {
    "frontend/app/window/logo-menu.tsx": {
        max: 1,
        reason: "the window-chrome menu opened from the AgentMux logo inside the drag region: it must take clicks there and draw above a native browser pane, unverified for the kit Menu",
    },
    "frontend/app/window/titlebar-context-menu.tsx": {
        max: 1,
        reason: "the right-click menu on the title bar's drag region: it must not be clipped by the drag region, take clicks and draw above a native browser pane, unverified for the kit Menu",
    },
    "frontend/app/window/action-widgets.tsx": {
        max: 1,
        reason: "the widget bar's More dropdown beside the drag region: it needs PopoverMenu's sections and keep-open rows and must draw above a native browser pane, unverified for the kit Menu",
    },
};

/**
 * The only ✕ left in a .tsx outside the kit, and why it is not a close control: a mark that shows a state, which
 * nobody can click.
 */
export const CLOSE_CONTROLS_ALLOWLIST = {
    "frontend/app/statusbar/UpdateStatus.tsx": {
        max: 1,
        reason: "the ✕ that marks a failed update in the status bar: a state glyph, not a control",
    },
    "frontend/app/view/settings/sections/recording-section.tsx": {
        max: 1,
        reason: "the icon that marks a recorder binary as not found: a state mark in a status line, not a control",
    },
    "frontend/app/modals/conntypeahead-items.ts": {
        max: 1,
        reason: "the icon beside the Disconnect row of the connection list: a row's picture, not a control",
    },
    "frontend/app/element/quicktips-state.ts": {
        max: 1,
        reason: "the icon beside the Close pane tip: a row's picture, not a control",
    },
    "frontend/app/store/command-registry.ts": {
        max: 3,
        reason: "the icons beside the palette rows Close Window, Close Tab and Close Pane: a row's picture, not a control",
    },
    "frontend/app/view/term/termViewModel.ts": {
        max: 1,
        reason: "the shell's exit-code mark, an icon button with no action (noAction): a state mark, nobody can click it",
    },
    "frontend/app/view/agent/defaults/cli-catalog.ts": {
        max: 1,
        reason: "the glyph that is a provider's logo in the catalog, not a control",
    },
    "frontend/app/view/browser/browser-reload-button.ts": {
        max: 1,
        reason: "the glyph of the reload button's stop state (Stop loading): it stops a load, it closes nothing",
    },
    "frontend/app/window/window-controls.darwin.tsx": {
        max: 1,
        reason: "the macOS traffic-light Close: the OS's own control, red at rest; its look is the platform's",
    },
    "frontend/app/window/window-controls.win32.tsx": {
        max: 1,
        reason: "the caption Close: the OS-style control, already red on hover through --window-close-hover-bg",
    },
};

/** Per rule: the hard-zero allowlist (file → { max, reason }). Anything not allowlisted must be 0. */
export const HARD_ZERO = { buttons: BUTTON_ALLOWLIST, radius: {}, zIndex: Z_INDEX_ALLOWLIST, durations: DURATIONS_ALLOWLIST, fontSizes: FONT_SIZES_ALLOWLIST, focusRings: {}, controlTitles: CONTROL_TITLES_ALLOWLIST, nativeTitles: CONTROL_TITLES_ALLOWLIST, disabledTips: {}, rawFieldProblems: {}, tsColours: TS_COLOURS_ALLOWLIST, menus: MENUS_ALLOWLIST, closeControls: CLOSE_CONTROLS_ALLOWLIST, tags: {} };

/**
 * Lines for every count the hard zero refuses in `counts` (file → n) for rule `key`: any file
 * that isn't allowlisted, or has more than it is allowed, and any
 * allowlist entry whose file has none left (remove it).
 */
export function zeroViolations(key, counts, allowlist) {
    const out = [];
    for (const [file, n] of Object.entries(counts).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))) {
        const allowed = allowlist[file]?.max ?? 0;
        if (n > allowed) out.push(`${key}: ${file} has ${n}, allowed ${allowed}`);
    }
    for (const file of Object.keys(allowlist).sort()) {
        if (!counts[file]) out.push(`${key}: ${file} has none; remove it from the ${key} allowlist`);
    }
    return out;
}

/** Rule 1's hard zero: hand-rolled buttons. */
export const buttonViolations = (buttons, allowlist = BUTTON_ALLOWLIST) => zeroViolations("buttons", buttons, allowlist);

/** Every hard-zero rule's violations for `current` (the collected counts). */
export function hardZeroViolations(current, hard = HARD_ZERO) {
    return Object.entries(hard).flatMap(([key, allowlist]) => zeroViolations(key, current[key] ?? {}, allowlist));
}

// ── SCSS walking (rules 2 and 3) ────────────────────────────────────────────

/** Remove comments, keeping line breaks and string contents intact. */
export function stripComments(scss) {
    let out = "";
    let i = 0;
    let quote = null;
    while (i < scss.length) {
        const c = scss[i];
        const next = scss[i + 1];
        if (quote) {
            out += c;
            if (c === "\\") {
                out += next ?? "";
                i += 2;
                continue;
            }
            if (c === quote) quote = null;
            i++;
        } else if (c === '"' || c === "'") {
            quote = c;
            out += c;
            i++;
        } else if (c === "/" && next === "*") {
            const end = scss.indexOf("*/", i + 2);
            const stop = end === -1 ? scss.length : end + 2;
            out += scss.slice(i, stop).replace(/[^\n]/g, "");
            i = stop;
        } else if (c === "/" && next === "/" && scss[i - 1] !== ":") {
            // `//` comment; `:` guard keeps `url(https://…)`.
            while (i < scss.length && scss[i] !== "\n") i++;
        } else {
            out += c;
            i++;
        }
    }
    return out;
}

/** Resolve a nested selector against its parent, SCSS-style (`&` or descendant). */
export function resolveSelector(parent, child) {
    const children = child.split(",").map((s) => s.trim()).filter(Boolean);
    if (!parent) return children.join(", ");
    const parents = parent.split(",").map((s) => s.trim());
    const out = [];
    for (const p of parents) {
        for (const c of children) out.push(c.includes("&") ? c.replace(/&/g, p) : `${p} ${c}`);
    }
    return out.join(", ");
}

/**
 * Every declaration in a stylesheet, with the resolved selector it sits
 * under. At-rules (@media, @container, @include with a block) don't add to
 * the selector; @mixin and @function bodies are skipped, since their
 * selectors only mean something where they are included. Checks that don't
 * look at the selector (the scale ratchets) pass `{ includeMixins: true }`,
 * so a raw value written inside a mixin counts too. `scssStatements: true` also returns a top-level or
 * nested `$var: value` (the value may be a map) and an `@include name(args)` call, as property `$var` or
 * `@include`, with the whole argument list as its value: where a colour literal can hide outside a rule.
 */
export function declarations(scss, { includeMixins = false, scssStatements = false } = {}) {
    const text = stripComments(scss);
    const stack = []; // { selector, skip, conditional }
    const out = [];
    let buf = "";
    let line = 1;
    let bufLine = 1;
    let interpolation = 0; // depth inside `#{…}`, which is not a block
    for (const c of text) {
        if (c === "\n") line++;
        if (c === "{" && buf.endsWith("#")) {
            interpolation++;
            buf += c;
        } else if (c === "}" && interpolation > 0) {
            interpolation--;
            buf += c;
        } else if (c === "{") {
            const head = buf.trim();
            const parent = stack.length ? stack[stack.length - 1] : { selector: "", skip: false, conditional: false };
            const skip = parent.skip || (!includeMixins && /^@(mixin|function)\b/.test(head));
            // `@include name(#abc) { … }`: the arguments are a statement of their own, ahead of the block.
            if (scssStatements && !parent.skip && /^@include\b/.test(head)) {
                out.push({ selector: parent.selector, property: "@include", value: head, line: bufLine, conditional: parent.conditional });
            }
            const selector = head.startsWith("@") ? parent.selector : resolveSelector(parent.selector, head);
            // Inside @media, @include, @if and the like; @layer always applies.
            const conditional = parent.conditional || (head.startsWith("@") && !/^@layer\b/.test(head));
            stack.push({ selector, skip, conditional });
            buf = "";
            bufLine = line;
        } else if (c === "}") {
            flush();
            stack.pop();
            buf = "";
            bufLine = line;
        } else if (c === ";") {
            flush();
            buf = "";
            bufLine = line;
        } else {
            if (!buf.trim()) bufLine = line;
            buf += c;
        }
    }
    return out;

    function flush() {
        const decl = buf.trim();
        const top = stack[stack.length - 1] ?? (scssStatements ? { selector: "", skip: false, conditional: false } : undefined);
        if (!top || top.skip) return;
        if (scssStatements && /^@include\b/.test(decl)) {
            out.push({ selector: top.selector, property: "@include", value: decl, line: bufLine, conditional: top.conditional });
            return;
        }
        const m = (scssStatements ? /^(\$?[a-z0-9_-]+)\s*:\s*([\s\S]+)$/i : /^([a-z0-9-]+)\s*:\s*([\s\S]+)$/i).exec(decl);
        if (!m) return;
        out.push({
            selector: top.selector,
            property: m[1].toLowerCase(),
            value: m[2].trim(),
            line: bufLine,
            conditional: top.conditional,
        });
    }
}

// The token alone, or with a fallback: `var(--error-color, #f38ba8)`.
const SOLID_FILL = /^var\(--(accent|error|success)-color(\s*,[^)]*)?\)\s*(!important)?$/;
const CONTROL_SELECTOR =
    /(btn|button|tab|toggle)\b|is-active|is-selected|--active\b|--on\b|--primary\b|--confirm\b|--destructive\b|--danger\b|\.solid\b|\.primary\b/i;

/** True when every selector in the list targets a pseudo-element (an underline, a marker), not the control. */
const onlyPseudoElements = (selector) => selector.split(",").every((s) => /::?(after|before)\s*$/.test(s.trim()));

export function solidFills(scss) {
    return declarations(scss)
        .filter((d) => (d.property === "background" || d.property === "background-color") && SOLID_FILL.test(d.value))
        .filter((d) => CONTROL_SELECTOR.test(d.selector) && !onlyPseudoElements(d.selector))
        .map((d) => d.selector.replace(/\s+/g, " "));
}

const RADIUS_OK = /^(0|0px|50%|inherit|none|initial|unset|var\(--radius-[a-z]+\))$/;

export function badRadii(scss) {
    return declarations(scss)
        .filter((d) => /^border(-(top|bottom)-(left|right))?-radius$/.test(d.property))
        .filter((d) => {
            const value = d.value.replace(/\s*!important$/, "");
            return !value.split(/\s+/).every((part) => RADIUS_OK.test(part));
        });
}

// ── Rule 4: undefined custom properties ─────────────────────────────────────

export function definedVars(source, kind) {
    const names = new Set();
    if (kind === "style") {
        for (const m of source.matchAll(/(--[\w-]+)\s*:/g)) names.add(m[1]);
    } else {
        // Set from script: style keys, setProperty calls, string constants.
        for (const m of source.matchAll(/["'`](--[\w-]+)["'`]/g)) names.add(m[1]);
    }
    return names;
}

/**
 * Drop block comments and whole-line `//` comments from TS/TSX. Not
 * quote-aware on purpose: an apostrophe in JSX text would throw a
 * quote-tracking stripper off, and a doc comment that mentions
 * `var(--x, …)` must not count as a use.
 */
export function stripScriptComments(source) {
    return source.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^[ \t]*\/\/.*$/gm, "");
}

export function usedVars(source) {
    const names = new Set();
    // Not a name built in a template literal, `var(--conn-icon-color-${n})`.
    for (const m of source.matchAll(/var\(\s*(--[\w-]+)(?![\w-]|\$\{)/g)) names.add(m[1]);
    return names;
}

// ── Rules 5-8: the shared scales ────────────────────────────────────────────

// An optional sign, for a negative delay (`-120ms`); the look-behind still
// rejects a time inside a name such as `tab-1s`.
const RAW_TIME = /(?<![\w.-])-?\d*\.?\d+m?s\b/g;
const unimportant = (value) => value.replace(/\s*!important$/, "");

export function rawDurations(scss) {
    return declarations(scss, { includeMixins: true })
        .filter((d) => /^(transition|animation)(-duration|-delay)?$/.test(d.property))
        .reduce((n, d) => n + (d.value.match(RAW_TIME) ?? []).length, 0);
}

export function rawFontSizes(scss) {
    return declarations(scss, { includeMixins: true }).filter((d) => d.property === "font-size" && /^\d*\.?\d+(px|rem)$/.test(unimportant(d.value)));
}

// Functions are the ones that take literal channels; `rgb(from var(--x) …)` and
// `rgba(var(--x-rgb), 0.2)` are built from a token and are skipped.
const COLOUR_LITERAL =
    /#[0-9a-f]{3,8}\b|\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch|color)\((?!\s*(?:var\(|from\b))[^)]*\)/gi;

const NAMED_COLOURS = (
    "aliceblue antiquewhite aqua aquamarine azure beige bisque blanchedalmond blue blueviolet brown burlywood cadetblue " +
    "chartreuse chocolate coral cornflowerblue cornsilk crimson cyan darkblue darkcyan darkgoldenrod darkgray darkgreen " +
    "darkgrey darkkhaki darkmagenta darkolivegreen darkorange darkorchid darkred darksalmon darkseagreen darkslateblue " +
    "darkslategray darkslategrey darkturquoise darkviolet deeppink deepskyblue dimgray dimgrey dodgerblue firebrick " +
    "floralwhite forestgreen fuchsia gainsboro ghostwhite gold goldenrod gray green greenyellow grey honeydew hotpink " +
    "indianred indigo ivory khaki lavender lavenderblush lawngreen lemonchiffon lightblue lightcoral lightcyan " +
    "lightgoldenrodyellow lightgray lightgreen lightgrey lightpink lightsalmon lightseagreen lightskyblue lightslategray " +
    "lightslategrey lightsteelblue lightyellow lime limegreen linen magenta maroon mediumaquamarine mediumblue " +
    "mediumorchid mediumpurple mediumseagreen mediumslateblue mediumspringgreen mediumturquoise mediumvioletred " +
    "midnightblue mintcream mistyrose moccasin navajowhite navy oldlace olive olivedrab orange orangered orchid " +
    "palegoldenrod palegreen paleturquoise palevioletred papayawhip peachpuff peru pink plum powderblue purple " +
    "rebeccapurple red rosybrown royalblue saddlebrown salmon sandybrown seagreen seashell sienna silver skyblue " +
    "slateblue slategray slategrey snow springgreen steelblue tan teal thistle tomato turquoise violet wheat " +
    "whitesmoke yellow yellowgreen"
).split(" ");
const NAMED_COLOUR = new RegExp(`(?<![\\w-])(?:${NAMED_COLOURS.join("|")})(?![\\w-])`, "gi");
// Properties whose value can be a colour. Others (`font-family: tan`, a `grid-area` name) are not looked at.
const COLOUR_PROPERTY =
    /^(?:--.+|color|fill|stroke|caret-color|accent-color|scrollbar-color|background(?:-color|-image)?|border(?:-(?:top|right|bottom|left))?(?:-color)?|outline(?:-color)?|text-decoration(?:-color)?|column-rule(?:-color)?|box-shadow|text-shadow)$/;

/** The named colours in a value, leaving out names inside `var(…)`, `url(…)` and strings. */
function namedColours(property, value) {
    if (!COLOUR_PROPERTY.test(property)) return [];
    const bare = value.replace(/var\([^)]*\)|url\([^)]*\)|"[^"]*"|'[^']*'/g, " ");
    return bare.match(NAMED_COLOUR) ?? [];
}

/** Pure black or white, with or without alpha: a shadow or a scrim, the same on every theme. */
function isNeutral(literal) {
    if (literal.startsWith("#")) return /^#(?:0{3,8}|f{3}|f{6}|f{8})$/i.test(literal) || /^#(?:000|fff|000000|ffffff)[0-9a-f]{1,2}$/i.test(literal);
    const [r, g, b] = (literal.match(/\d*\.?\d+%?/g) ?? []).slice(0, 3);
    return (r === "0" && g === "0" && b === "0") || (r === "255" && g === "255" && b === "255");
}

/**
 * Lines a stylesheet has marked as meant to be a fixed colour, the way stylelint
 * is already told: `stylelint-disable color-no-hex` … `stylelint-enable` around
 * a block (vendor swatches, the macOS traffic lights), or `-disable-line` /
 * `-disable-next-line` on one.
 */
function allowedColourLines(scss) {
    const allowed = new Set();
    let open = false;
    scss.split("\n").forEach((text, i) => {
        const n = i + 1;
        if (/stylelint-enable.*color-no-hex/.test(text)) open = false;
        if (open) allowed.add(n);
        if (/stylelint-disable-line.*color-no-hex/.test(text)) allowed.add(n);
        if (/stylelint-disable-next-line.*color-no-hex/.test(text)) allowed.add(n + 1);
        if (/stylelint-disable(?!-).*color-no-hex/.test(text)) {
            open = true;
            allowed.add(n);
        }
    });
    return allowed;
}

/**
 * Colour literals in a stylesheet's declarations, SCSS `$variables` (maps too) and `@include`
 * arguments, other than pure black and white, a palette token defined on `:root` (that is where a colour is set),
 * and the lines marked fixed above.
 */
export function colourLiterals(scss) {
    const allowed = allowedColourLines(scss);
    return declarations(scss, { includeMixins: true, scssStatements: true })
        .filter((d) => !allowed.has(d.line) && !(d.property.startsWith("--") && d.selector.includes(":root")))
        .flatMap((d) =>
            [...(d.value.match(COLOUR_LITERAL) ?? []).filter((literal) => !isNeutral(literal)), ...namedColours(d.property, d.value)].map(
                (literal) => ({ selector: d.selector, property: d.property, literal, line: d.line })
            )
        );
}

// A hex colour (3, 6 or 8 digits: not an issue number like `#1057`, which has 4) or a colour
// function whose channels are literal numbers (`rgba(${r}, ${g}, 0)` and `rgb(from var(--x) r g b)`
// are built from something else), in a script's code.
const TS_COLOUR = /(?<![\w&/#-])#(?:[0-9a-f]{8}|[0-9a-f]{6}|[0-9a-f]{3})\b(?![\w-])|\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch)\((?=\s*[\d.])[^)$]*\)/gi;

const NATIVE_TITLE_OK = new Set(["option", "optgroup", "iframe"]);

/** Elements a user operates: a title here is a hover label on a control, where `IconButton`'s tooltip belongs. */
const INTERACTIVE = new Set(["button", "a", "input", "select", "textarea", "summary"]);

/** How many native titles are on a control (see INTERACTIVE) rather than on text. */
export function controlTitleCount(source) {
    return nativeTitleElements(source).filter((t) => INTERACTIVE.has(t.name)).length;
}

/** Skip a quoted string or template literal starting at `i` (the opening quote); returns the index after it. */
function skipString(code, i) {
    const quote = code[i];
    for (let j = i + 1; j < code.length; j++) {
        if (code[j] === "\\") j++;
        else if (code[j] === quote) return j + 1;
    }
    return code.length;
}

/**
 * `title=` attributes on lowercase JSX elements in a .tsx file: the line of each. A small scanner,
 * not a parser: it finds a tag opening (`<div`, not a generic `Array<string>`), walks its attributes
 * with `{}` nesting and strings, and notes a top-level `title` followed by `=`. Elements named in
 * NATIVE_TITLE_OK and those carrying `data-native-title` are left out.
 */
export function nativeTitleAttributes(source) {
    return nativeTitleElements(source).map((t) => t.line);
}

/** The elements that carry a native title, in order: `{ line, name }` (see `nativeTitleAttributes`). */
export function nativeTitleElements(source) {
    const out = [];
    for (const tag of jsxTags(source)) {
        if (tag.native || NATIVE_TITLE_OK.has(tag.name)) continue;
        for (const at of tag.titles) out.push({ line: lineOf(tag.code, at), name: tag.name });
    }
    return out;
}

/**
 * The lowercase JSX elements in a .tsx file that give themselves a hover label with `tip()`
 * (`{...tip(...)}`, or a literal `data-hover-tip`) and are `disabled` too: `{ line, name }`. A disabled
 * control gets no pointer events, so the label never shows; it belongs on a wrapper
 * (`span.ui-tooltip-anchor`) or in the kit's Button / IconButton tooltip.
 */
export function tipsOnDisabledElements(source) {
    return jsxTags(source)
        .filter((tag) => tag.tip && tag.disabled)
        .map((tag) => ({ line: lineOf(tag.code, tag.at), name: tag.name }));
}

const lineOf = (code, at) => code.slice(0, at).split("\n").length;

/**
 * Every lowercase JSX element in a .tsx file: `{ name, at, code, titles, native, tip, disabled }`.
 * A small scanner, not a parser: it finds a tag opening (`<div`, not a generic `Array<string>`),
 * walks its attributes with `{}` nesting and strings, and notes the offsets of top-level `title`
 * attributes, a `data-native-title`, a `disabled`, and a tip (`{...tip(`, `data-hover-tip`).
 */
function jsxTags(source) {
    const code = stripScriptComments(source);
    const out = [];
    for (let i = 0; i < code.length; i++) {
        if (code[i] !== "<" || !/[a-z]/.test(code[i + 1] ?? "") || /[\w)\]]/.test(code[i - 1] ?? " ")) continue;
        const name = /^[a-z][\w.-]*/.exec(code.slice(i + 1))[0];
        let j = i + 1 + name.length;
        let depth = 0;
        const tag = { name, at: i, code, titles: [], native: false, tip: false, disabled: false };
        for (; j < code.length; j++) {
            const c = code[j];
            if (c === '"' || c === "'" || c === "`") j = skipString(code, j) - 1;
            else if (c === "{") {
                if (depth === 0 && /^\{\s*\.\.\.\s*tip\(/.test(code.slice(j, j + 16))) tag.tip = true;
                depth++;
            } else if (c === "}") depth--;
            else if (c === ">" && depth === 0) break;
            else if (depth === 0 && /\s/.test(code[j - 1] ?? "") && /[a-zA-Z]/.test(c)) {
                const attr = /^[\w:-]+/.exec(code.slice(j))[0];
                if (attr === "title" && /^\s*=/.test(code.slice(j + attr.length))) tag.titles.push(j);
                if (attr === "data-native-title") tag.native = true;
                if (attr === "data-hover-tip") tag.tip = true;
                if (attr === "disabled") tag.disabled = true;
                j += attr.length - 1;
            }
        }
        out.push(tag);
        i = j;
    }
    return out;
}

/**
 * The type of an input whose `type={...}` is an expression: "expression" (counted as text) unless it is a
 * condition and then only strings that are not text types (`q.multi ? "checkbox" : "radio"`); any other
 * branch, such as a call, can be text.
 */
function expressionType(code, at) {
    const open = code.indexOf("{", at);
    let depth = 0;
    let end = open;
    for (; end < code.length; end++) {
        const c = code[end];
        if (c === '"' || c === "'" || c === "`") end = skipString(code, end) - 1;
        else if (c === "{") depth++;
        else if (c === "}" && --depth === 0) break;
    }
    const body = code.slice(open + 1, end);
    const branches = /(?<!\?)\?(?![?.])/.exec(body);
    if (!branches) return "expression";
    const answers = body.slice(branches.index + 1);
    const literals = [...answers.matchAll(/"([^"]*)"|'([^']*)'/g)].map((m) => (m[1] ?? m[2]).toLowerCase());
    const onlyLiterals = /^[\s?:]*$/.test(answers.replace(/"[^"]*"|'[^']*'/g, ""));
    return onlyLiterals && literals.length > 0 && literals.every((t) => !TEXT_INPUT_TYPES.has(t)) ? literals[0] : "expression";
}

const TEXT_INPUT_TYPES = new Set(["", "text", "search", "email", "url", "tel", "password", "number"]);

/**
 * The text fields in a .tsx file (each `<textarea` and each `<input` whose type is text-like: none, or a
 * literal in TEXT_INPUT_TYPES; a type given by an expression counts, as it can be text), as
 * `{ line, marked, reason, named }`: whether it carries `data-raw-text-field`, whether that has a reason
 * (a non-empty string), and whether it has an accessible name of its own (`aria-label` or
 * `aria-labelledby`, a string or an expression). The same small scanner as nativeTitleAttributes.
 */
function textFieldTags(source) {
    const code = stripScriptComments(source);
    const out = [];
    for (let i = 0; i < code.length; i++) {
        if (code[i] !== "<" || !/[a-z]/.test(code[i + 1] ?? "") || /[\w)\]]/.test(code[i - 1] ?? " ")) continue;
        const name = /^[a-z][\w.-]*/.exec(code.slice(i + 1))[0];
        let j = i + 1 + name.length;
        if (name !== "input" && name !== "textarea") {
            i = j - 1;
            continue;
        }
        let depth = 0;
        let type = "";
        const field = { marked: false, reason: false, named: false };
        for (; j < code.length; j++) {
            const c = code[j];
            if (c === '"' || c === "'" || c === "`") j = skipString(code, j) - 1;
            else if (c === "{") depth++;
            else if (c === "}") depth--;
            else if (c === ">" && depth === 0) break;
            else if (depth === 0 && /\s/.test(code[j - 1] ?? "") && /[a-zA-Z]/.test(c)) {
                const attr = /^[\w:-]+/.exec(code.slice(j))[0];
                if (attr === "type") {
                    const literal = /^type\s*=\s*(?:"([^"]*)"|'([^']*)'|\{\s*(?:"([^"]*)"|'([^']*)')\s*\})/.exec(code.slice(j));
                    type = literal ? (literal[1] ?? literal[2] ?? literal[3] ?? literal[4] ?? "") : expressionType(code, j);
                }
                if (attr === "data-raw-text-field") {
                    field.marked = true;
                    field.reason = /^[\w:-]+\s*=\s*(?:"[^"]*[^"\s][^"]*"|'[^']*[^'\s][^']*'|\{\s*(?:"[^"]*[^"\s][^"]*"|'[^']*[^'\s][^']*')\s*\})/.test(code.slice(j));
                }
                if (attr === "aria-label" || attr === "aria-labelledby") field.named = /^[\w:-]+\s*=\s*(?:"[^"]*[^"\s][^"]*"|'[^']*[^'\s][^']*'|\{)/.test(code.slice(j));
                j += attr.length - 1;
            }
        }
        const text = name === "textarea" || type === "expression" || TEXT_INPUT_TYPES.has(type.toLowerCase());
        if (text) out.push({ line: lineOf(code, i), ...field });
        i = j;
    }
    return out;
}

/** The line of each hand-written text field in a .tsx file, apart from one marked `data-raw-text-field`. */
export const rawTextFields = (source) => textFieldTags(source).filter((f) => !f.marked).map((f) => f.line);

/**
 * The fields marked `data-raw-text-field` that don't say why (a non-empty string) or have no accessible name
 * of their own (`aria-label` or `aria-labelledby`): a raw field is a field the kit cannot be, not one nobody
 * labelled. Lines.
 */
export const rawFieldProblems = (source) => textFieldTags(source).filter((f) => f.marked && !(f.reason && f.named)).map((f) => f.line);

/**
 * Colour literals in a script's code, other than pure black and white, comments, and lines the
 * script marks `colour: fixed` (on the line, or on a comment line just above it).
 */
export function tsColourLiterals(source) {
    // Comments blanked, line numbers kept, so the markers below still point at the right line.
    const code = source.replace(/\/\*[\s\S]*?\*\//g, (m) => m.replace(/[^\n]/g, "")).replace(/^[ \t]*\/\/.*$/gm, "");
    const marked = new Set();
    source.split("\n").forEach((text, i) => {
        if (!/colour:\s*fixed/.test(text)) return;
        marked.add(i + 1);
        if (/^\s*(\/\/|\*|\/\*)/.test(text)) marked.add(i + 2);
    });
    const out = [];
    code.split("\n").forEach((text, i) => {
        if (marked.has(i + 1)) return;
        for (const literal of text.replace(/\s\/\/\s.*$/, "").match(TS_COLOUR) ?? []) if (!isNeutral(literal)) out.push({ line: i + 1, literal });
    });
    return out;
}

export function rawZIndexes(scss) {
    return declarations(scss, { includeMixins: true }).filter((d) => d.property === "z-index" && /^-?\d+$/.test(unimportant(d.value)));
}

/** `:focus-visible` rules (by resolved selector) that set an outline or box-shadow of their own. */
export function handFocusRings(scss) {
    const ring = (d) =>
        (d.property.startsWith("outline") || d.property === "box-shadow") && !/^(none|0)$/.test(unimportant(d.value));
    const rules = declarations(scss).filter((d) => d.selector.includes(":focus-visible") && ring(d));
    return [...new Set(rules.map((d) => d.selector))];
}

const TAG_CLASS = /\.[\w-]*(?:badge|chip|tag|pill|ribbon)$/i;

/**
 * Rules (by resolved selector) that draw a tag by hand: the class ends in badge, chip, tag, pill
 * or ribbon, and the rule declares a padding, a font-size and a border-radius or a background.
 * A declaration anywhere in the file for the same selector counts toward it. A `// tag: fixed`
 * comment from three lines above a rule's first declaration to its last excuses it.
 */
export function handRolledTags(scss) {
    const byRule = new Map();
    for (const d of declarations(scss)) {
        if (!d.selector.split(",").some((sel) => TAG_CLASS.test(sel.trim()))) continue;
        const rule = byRule.get(d.selector) ?? { props: new Set(), first: d.line, last: d.line };
        rule.props.add(d.property.replace(/-(top|right|bottom|left|inline|block)(-(start|end))?$/, "").replace(/^background-.*/, "background"));
        rule.first = Math.min(rule.first, d.line);
        rule.last = Math.max(rule.last, d.line);
        byRule.set(d.selector, rule);
    }
    const marks = [];
    scss.split("\n").forEach((text, i) => {
        if (/tag:\s*fixed/.test(text)) marks.push(i + 1);
    });
    return [...byRule]
        .filter(([, r]) => r.props.has("padding") && r.props.has("font-size") && (r.props.has("border-radius") || r.props.has("background")))
        .filter(([, r]) => !marks.some((m) => m >= r.first - 3 && m <= r.last))
        .map(([selector]) => selector);
}

/** Custom properties set on `:root` itself (alone or in a list), outside any at-rule: defined in every element. */
export function rootTokens(scss) {
    const onRoot = (selector) => selector.split(",").some((s) => s.trim() === ":root");
    return declarations(scss)
        .filter((d) => onRoot(d.selector) && !d.conditional && d.property.startsWith("--"))
        .map((d) => d.property);
}

/** `var(--x, …)` uses whose `--x` is one of `tokens`, so the fallback never applies. */
export function deadFallbacks(scss, tokens) {
    let n = 0;
    for (const m of stripComments(scss).matchAll(/var\(\s*(--[\w-]+)\s*,/g)) if (tokens.has(m[1])) n++;
    return n;
}

// ── Collect ─────────────────────────────────────────────────────────────────

const THEME_FILE = /^frontend\/(tailwindsetup\.css|app\/(theme\.scss|themes\/))/;

export function collect(files) {
    const buttons = {};
    const fills = new Set();
    const radius = {};
    const defined = new Set();
    const used = new Set();
    const durations = {};
    const fontSizes = {};
    const zIndex = {};
    const focusRings = {};
    const colours = {};
    const tsColours = {};
    const tags = {};
    const nativeTitles = {};
    const textFields = {};
    const controlTitles = {};
    const disabledTips = {};
    const rawFieldProblemCounts = {};
    const menus = {};
    const closeControls = {};
    const discardedClicks = {};
    const styles = [];

    for (const { path, source } of files) {
        const isStyle = /\.(s?css)$/.test(path);
        const isScript = /\.(tsx?)$/.test(path);
        if (!isStyle && !isScript) continue;
        if (isTest(path)) continue;

        for (const name of definedVars(source, isStyle ? "style" : "script")) defined.add(name);
        for (const name of usedVars(isStyle ? stripComments(source) : stripScriptComments(source))) used.add(name);

        if (isScript && !path.endsWith(".d.ts")) countInto(tsColours, path, tsColourLiterals(source).length);
        if (path.endsWith(".tsx") && !path.startsWith(UI_DIR)) {
            const n = countButtons(source);
            if (n > 0) buttons[path] = n;
            countInto(nativeTitles, path, nativeTitleAttributes(source).length);
            countInto(textFields, path, rawTextFields(source).length);
            countInto(controlTitles, path, controlTitleCount(source));
            countInto(disabledTips, path, tipsOnDisabledElements(source).length);
            countInto(rawFieldProblemCounts, path, rawFieldProblems(source).length);
            countInto(menus, path, countMenus(source));
            countInto(discardedClicks, path, countDiscardedClicks(source));
        }
        // The close controls: any script outside the kit (a .ts data row too), and a host stylesheet's hover on the kit's button.
        if (isScript && !path.endsWith(".d.ts") && !path.startsWith(UI_DIR)) countInto(closeControls, path, countCloseControls(source));
        if (isStyle && !path.startsWith(UI_DIR)) countInto(closeControls, path, closeHoverOverrides(source));
        if (isStyle) {
            for (const selector of solidFills(source)) fills.add(`${path} :: ${selector}`);
            const n = badRadii(source).length;
            if (n > 0) radius[path] = n;
            styles.push({ path, source });
            countInto(durations, path, rawDurations(source));
            countInto(fontSizes, path, rawFontSizes(source).length);
            countInto(zIndex, path, rawZIndexes(source).length);
            countInto(focusRings, path, handFocusRings(source).length);
            // The theme files are where colours are defined.
            if (!THEME_FILE.test(path)) countInto(colours, path, colourLiterals(source).length);
            if (!path.startsWith(UI_DIR)) countInto(tags, path, handRolledTags(source).length);
        }
    }

    const tokens = new Set(styles.flatMap(({ source }) => rootTokens(source)));
    const fallbacks = {};
    for (const { path, source } of styles) countInto(fallbacks, path, deadFallbacks(source, tokens));

    // `--tw-*` are Tailwind's; `--fa-*` are Font Awesome's optional hooks
    // (public/fontawesome/), always read with FA's own fallback; `--shiki-*`
    // are set inline on each highlighted run by Shiki, the `-font-style` and
    // `-font-weight` ones only when the theme styles that token.
    const undefinedVars = [...used].filter((name) => !defined.has(name) && !/^--(tw|fa|shiki)-/.test(name));
    return {
        buttons: sortObject(buttons),
        solidFills: [...fills].sort(),
        radius: sortObject(radius),
        undefinedVars: undefinedVars.sort(),
        durations: sortObject(durations),
        fontSizes: sortObject(fontSizes),
        fallbacks: sortObject(fallbacks),
        zIndex: sortObject(zIndex),
        focusRings: sortObject(focusRings),
        colours: sortObject(colours),
        tsColours: sortObject(tsColours),
        tags: sortObject(tags),
        nativeTitles: sortObject(nativeTitles),
        textFields: sortObject(textFields),
        controlTitles: sortObject(controlTitles),
        disabledTips: sortObject(disabledTips),
        rawFieldProblems: sortObject(rawFieldProblemCounts),
        menus: sortObject(menus),
        closeControls: sortObject(closeControls),
        discardedClicks: sortObject(discardedClicks),
    };
}

function countInto(counts, path, n) {
    if (n > 0) counts[path] = n;
}

function sortObject(obj) {
    return Object.fromEntries(Object.entries(obj).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)));
}

// ── The per-file list of colour literals (`--list`) ─────────────────────────

const LIST_KINDS = { colours: "colour literals in stylesheets, outside the theme files", tsColours: "colour literals in .ts/.tsx" };

/**
 * Each file's colour literals, for the `--list` report: `colours` (stylesheets, other than the theme files) or
 * `tsColours` (scripts). Most literals first, then by path; a file with none is left out.
 */
export function colourList(files, kind) {
    const rows = [];
    for (const { path, source } of files) {
        if (isTest(path)) continue;
        let found = [];
        if (kind === "colours" && /\.s?css$/.test(path) && !THEME_FILE.test(path)) found = colourLiterals(source);
        else if (kind === "tsColours" && /\.tsx?$/.test(path) && !path.endsWith(".d.ts")) found = tsColourLiterals(source);
        if (found.length > 0) rows.push({ path, literals: found.map(({ line, literal }) => ({ line, literal })) });
    }
    return rows.sort((a, b) => b.literals.length - a.literals.length || (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
}

/** The `--list` report as text: a line per file with its count, the literals under it with their line numbers, then the total. */
export function formatColourList(rows, kind) {
    const total = rows.reduce((n, r) => n + r.literals.length, 0);
    const lines = [];
    for (const { path, literals } of rows) {
        lines.push(`${String(literals.length).padStart(5)}  ${path}`);
        for (const { line, literal } of literals) lines.push(`         L${line}  ${literal}`);
    }
    lines.push(`${total} ${LIST_KINDS[kind]}, in ${rows.length} files`);
    return lines.join("\n");
}

// ── Compare ─────────────────────────────────────────────────────────────────

const PER_FILE = ["buttons", "radius", "durations", "fontSizes", "fallbacks", "zIndex", "focusRings", "colours", "tsColours", "tags", "nativeTitles", "textFields", "controlTitles", "menus", "closeControls", "discardedClicks"];

/**
 * `baseline` with each renamed file's counts moved to its new path, so a file moved or renamed since the base is
 * compared with what it had, not with nothing (a rename would otherwise read as new hand-rolled UI).
 * `renames` is `[[oldPath, newPath], ...]`.
 */
export function followRenames(baseline, renames) {
    const out = structuredClone(baseline);
    for (const [from, to] of renames) {
        for (const key of PER_FILE) {
            const counts = out[key];
            if (counts && from in counts) {
                counts[to] = (counts[to] ?? 0) + counts[from];
                delete counts[from];
            }
        }
    }
    return out;
}

/** The files renamed between `base` and the working tree, as `[[oldPath, newPath], ...]` (paths from the repo root). */
function renamesSince(base) {
    const res = git(["diff", "--name-status", "-M", "--diff-filter=R", base]);
    if (res.status !== 0) return [];
    return String(res.stdout)
        .split("\n")
        .filter((l) => l.startsWith("R"))
        .map((l) => l.split("\t").slice(1, 3));
}

/** How `current` differs from `baseline` (the base branch), as human-readable lines. */
export function compare(current, baseline) {
    const grew = [];
    const shrank = [];

    for (const key of PER_FILE) {
        const files = new Set([...Object.keys(current[key] ?? {}), ...Object.keys(baseline[key] ?? {})]);
        for (const file of [...files].sort()) {
            const now = current[key]?.[file] ?? 0;
            const was = baseline[key]?.[file] ?? 0;
            if (now > was) grew.push(`${key}: ${file} has ${now}, base ${was}`);
            else if (now < was) shrank.push(`${key}: ${file} has ${now}, base ${was}`);
        }
    }
    for (const key of ["solidFills", "undefinedVars"]) {
        const was = new Set(baseline[key] ?? []);
        const now = new Set(current[key]);
        for (const item of now) if (!was.has(item)) grew.push(`${key}: new ${item}`);
        for (const item of was) if (!now.has(item)) shrank.push(`${key}: gone ${item}`);
    }
    return { grew, shrank };
}

// ── The base branch ─────────────────────────────────────────────────────────

function git(args, input) {
    return spawnSync("git", args, { cwd: REPO_ROOT, input, maxBuffer: 1 << 30 });
}

/** The commit to compare against, or null when it can't be resolved (shallow clone, no remote). */
function baseCommit() {
    const branch = process.env.GITHUB_BASE_REF || "main";
    const rev = (ref) => {
        const r = git(["rev-parse", "--verify", "--quiet", ref]);
        return r.status === 0 ? r.stdout.toString().trim() : null;
    };
    // Set by ci-pr.yml on a push: the commit the branch pointed to before it.
    const before = process.env.UI_RATCHET_BEFORE?.trim();
    const pushedFrom = before && !/^0+$/.test(before) ? rev(`${before}^{commit}`) : null;
    for (const ref of [`origin/${branch}`, branch]) {
        const mb = git(["merge-base", "HEAD", ref]);
        if (mb.status === 0) return pickBase(mb.stdout.toString().trim(), rev("HEAD"), pushedFrom ?? rev("HEAD^"));
    }
    return null;
}

/**
 * The commit to compare against, given the merge-base with the base branch.
 * On a pull request that is where the branch left main. On a push to main
 * itself the merge-base is HEAD, which would compare the tree with itself and
 * never fail, so `previous` is used instead: the push event's `before` commit,
 * which covers every commit in the push, or failing that HEAD's first parent.
 */
export function pickBase(mergeBase, head, previous) {
    if (mergeBase !== head) return mergeBase;
    return previous;
}

/** Parse `git cat-file --batch` output into the contents of each blob, in order. */
export function parseCatFileBatch(buf) {
    const out = [];
    let i = 0;
    while (i < buf.length) {
        const nl = buf.indexOf(10, i);
        const header = buf.subarray(i, nl).toString();
        i = nl + 1;
        const m = /^\S+ (\S+) (\d+)$/.exec(header);
        if (!m) {
            out.push(null); // "<name> missing"
            continue;
        }
        const size = Number(m[2]);
        out.push(buf.subarray(i, i + size).toString("utf8"));
        i += size + 1; // contents, then a newline
    }
    return out;
}

/** The frontend's style and script files as they are at `ref`. */
function filesAtRef(ref) {
    const list = git(["ls-tree", "-r", "--name-only", ref, "--", "frontend"]);
    const paths = list.stdout
        .toString()
        .split("\n")
        .filter((p) => /\.(s?css|tsx?)$/.test(p));
    const batch = git(["cat-file", "--batch"], paths.map((p) => `${ref}:${p}`).join("\n") + "\n");
    const contents = parseCatFileBatch(batch.stdout);
    return paths.map((path, i) => ({ path, source: contents[i] ?? "" }));
}

// ── Main ────────────────────────────────────────────────────────────────────

if (isMain(import.meta.url)) {
    const listAt = process.argv.indexOf("--list");
    if (listAt !== -1) {
        // A read-only report on the working tree: no base branch needed.
        const kind = process.argv[listAt + 1];
        if (!Object.hasOwn(LIST_KINDS, kind)) {
            console.error(`usage: check-ui-primitives.mjs --list <${Object.keys(LIST_KINDS).join("|")}>`);
            process.exit(2);
        }
        const files = walk(FRONTEND).map((p) => ({ path: rel(p), source: readFileSync(p, "utf8") }));
        console.log(formatColourList(colourList(files, kind), kind));
        process.exit(0);
    }
    const base = baseCommit();
    if (!base) {
        console.log("check-ui-primitives: cannot resolve the base branch (shallow clone?) — skipping.");
        process.exit(0);
    }
    const current = collect(walk(FRONTEND).map((p) => ({ path: rel(p), source: readFileSync(p, "utf8") })));
    const before = followRenames(collect(filesAtRef(base)), renamesSince(base));
    const { grew, shrank } = compare(current, before);
    grew.unshift(...hardZeroViolations(current));

    if (grew.length > 0) {
        console.log("ERROR: new UI that bypasses the line-style component set");
        console.log("(docs/specs/SPEC_UI_LINE_STYLE_COMPONENT_SYSTEM_2026_10_05.md):");
        console.log();
        for (const line of grew) console.log(`  ${line}`);
        console.log();
        console.log("Use Button / IconButton / Tabs / SegmentedControl / Field / inputs from");
        console.log("frontend/app/element/ui/, a line instead of a solid fill, a --radius-* token,");
        console.log("only custom properties that are defined, --duration-*, --text-* and --z-* tokens");
        console.log("instead of raw values, no fallback on a token :root always sets, and");
        console.log("`@include mixins.focus-ring` for a focus ring, and theme tokens (--error-color,");
        console.log("--success-bg, --tint-2, …) instead of a colour literal, and Tag / TagList /");
        console.log("FilterChip instead of a hand-drawn badge, chip, pill or ribbon, <Menu> instead of a new menu, and <Tooltip> (or an");
        console.log("IconButton tooltip) instead of a native title= hover label (or {...tip(text)} from element/tip.ts on text, never on a disabled element), and TextInput / TextArea /");
        console.log("NumberInput / FilterInput instead of a hand-written text <input> or <textarea>, and");
        console.log("onClick={() => save()} (no `void`) on a Button that starts a slow action, so it locks and shows its spinner.");
        process.exit(1);
    }
    const total = (o) => Object.values(o).reduce((a, b) => a + b, 0);
    console.log(
        `OK: no new hand-rolled controls vs ${base.slice(0, 9)}. Now ${total(current.buttons)} hand-rolled buttons, ` +
            `${current.solidFills.length} solid fills, ${total(current.radius)} off-token radii, ` +
            `${current.undefinedVars.length} undefined variables, ${total(current.durations)} raw durations, ` +
            `${total(current.fontSizes)} raw px font sizes, ${total(current.fallbacks)} fallbacks on always-defined ` +
            `tokens, ${total(current.zIndex)} raw z-indexes, ${total(current.focusRings)} hand-written focus rings, ` +
            `${total(current.colours)} colour literals in styles, ${total(current.tsColours)} in scripts, ` +
            `${total(current.tags)} hand-drawn tags, ` +
            `${total(current.nativeTitles)} native title= labels, ${total(current.textFields)} hand-written text fields, ` +
            `${total(current.menus)} menus outside the kit's Menu, ${total(current.closeControls)} close controls outside CloseButton, ` +
            `${total(current.discardedClicks)} button actions that throw their promise away.`
    );
    if (shrank.length > 0) {
        console.log(`Down from the base branch (${shrank.length}):`);
        for (const line of shrank) console.log(`  ${line}`);
    }
}
