// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment node

/**
 * The check of F8 (docs/specs/SPEC_DEEP_LINK_FOCUS_2026_11_30.md): a field that focuses itself when something opens
 * goes through the helpers that ask a link's claim on the pane's focus (`focusOnOpen`, `focusWhenRendered`, and so
 * every `autofocus`; `claimFocusOnMount`; a view's `giveFocus`, which the focus manager asks after the claim). It counts,
 * per file, the raw `.focus(` calls inside a mount, effect, frame or microtask callback, which skip the claim: a count
 * may come down, never go up, and a file with fewer lowers its number here. The facility's own files are not counted.
 */

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { describe, expect, it } from "vitest";

/** The facility, and the helpers that ask it. */
const FACILITY = ["app/deeplinks/link-focus.ts", "app/deeplinks/place-mark.ts", "app/store/focusManager.ts"];

/** Raw on-open `.focus(` calls today, by file (most are menus, modals and inline inputs a click opens). */
const TODAY: Record<string, number> = {
    "app/components/context-menu.tsx": 1,
    "app/element/modal-caret.ts": 2,
    "app/element/ModalLayer.tsx": 1,
    "app/element/PaneTabRenameInput.tsx": 1,
    "app/element/ui/CardGrid.tsx": 2,
    "app/element/ui/ConfirmPanel.tsx": 1,
    "app/element/ui/Menu.tsx": 1,
    "app/element/ui/MenuTrigger.tsx": 1,
    "app/element/ui/open-menu-at.tsx": 1,
    "app/errors/CopyErrorButton.tsx": 1,
    "app/host/js-context-menu.ts": 1,
    "app/modals/command-palette.tsx": 1,
    "app/statusbar/InstancePanelSections.tsx": 1,
    "app/statusbar/OpenWindowRow.tsx": 1,
    "app/statusbar/token-breakdown-parts.tsx": 2,
    "app/view/agent/components/AgentCard.tsx": 1,
    "app/view/agent/components/InAppLoginPanelState.ts": 1,
    "app/view/agent/components/input-history-search-state.ts": 1,
    "app/view/agent/components/NamePrompt.tsx": 1,
    "app/view/agent/messages/MessagesPanel.tsx": 2,
    "app/view/browser/browser-nav-shortcuts.ts": 1,
    "app/view/drone/drone-view.tsx": 1,
    "app/view/editor/editor-save-as-input.tsx": 1,
    "app/view/editor/editor-tab-name-input.tsx": 1,
    "app/view/editor/file-tree-inline-input.tsx": 1,
    "app/view/editor/viewers/hex/hex-find-state.ts": 1,
    "app/view/editor/viewers/large/large-find-state.ts": 1,
    "app/view/editor/viewers/pdf/pdf-viewer-load.ts": 1,
    "app/view/files/files-rows.tsx": 1,
    "app/view/files/files-view-state.ts": 2,
    "app/view/settings/sections/keyboard-capture-field.ts": 1,
    "app/view/settings/sections/keyboard-section.tsx": 2,
    "app/view/settings/sections/keyboard-transfer.tsx": 1,
    "app/view/ssh-approval/SshApprovalWindow.tsx": 1,
    "app/view/swarm/swarm-instance.tsx": 1,
};

const OPENERS = /\b(onMount|createEffect|createRenderEffect|requestAnimationFrame|queueMicrotask)\s*\(/g;

const FRONTEND = join(__dirname, "..", "..");

function walk(dir: string, out: string[] = []): string[] {
    for (const name of readdirSync(dir)) {
        const path = join(dir, name);
        if (statSync(path).isDirectory()) {
            if (name !== "node_modules") walk(path, out);
        } else if (/\.tsx?$/.test(name) && !/\.test\.|\.d\.ts$/.test(name)) {
            out.push(path);
        }
    }
    return out;
}

/** The `.focus(` calls inside the callbacks of `source`'s mounts, effects, frames and microtasks; comments are not code. */
function onOpenFocusCalls(source: string): number {
    const code = source.replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|[^:])\/\/.*$/gm, "$1");
    const seen = new Set<number>();
    for (const m of code.matchAll(OPENERS)) {
        const from = (m.index ?? 0) + m[0].length;
        let at = from;
        for (let depth = 1; at < code.length && depth > 0; at++) {
            if (code[at] === "(") depth++;
            else if (code[at] === ")") depth--;
        }
        for (const f of code.slice(from, at).matchAll(/\.focus\(/g)) seen.add(from + (f.index ?? 0));
    }
    return seen.size;
}

describe("a field focuses itself on open through the link focus claim (F8)", () => {
    it("no file focuses on open past the claim more often than it does today, and a file that does less lowers its count", () => {
        const counts: Record<string, number> = {};
        for (const file of walk(join(FRONTEND, "app"))) {
            const rel = relative(FRONTEND, file).split("\\").join("/");
            if (FACILITY.includes(rel)) continue;
            const n = onOpenFocusCalls(readFileSync(file, "utf8"));
            if (n) counts[rel] = n;
        }
        const over = Object.entries(counts)
            .filter(([rel, n]) => n > (TODAY[rel] ?? 0))
            .map(([rel, n]) => `${rel}: ${n} (allowed ${TODAY[rel] ?? 0}): use focusOnOpen or focusWhenRendered (util/focusutil.ts)`);
        expect(over).toEqual([]);
        const lower = Object.entries(TODAY)
            .filter(([rel, n]) => (counts[rel] ?? 0) < n)
            .map(([rel, n]) => `${rel}: ${counts[rel] ?? 0} (listed ${n})`);
        expect(lower).toEqual([]);
    });

    it("can fail: a raw focus in a mount or a frame is caught; a click's focus, a helper and a comment are not", () => {
        expect(onOpenFocusCalls("onMount(() => { input.focus(); });")).toBe(1);
        expect(onOpenFocusCalls("requestAnimationFrame(() => el?.focus({ preventScroll: true }));")).toBe(1);
        expect(onOpenFocusCalls("createEffect(() => { if (open()) queueMicrotask(() => box.focus()); });")).toBe(1);
        expect(onOpenFocusCalls("const onClick = () => input.focus();")).toBe(0);
        expect(onOpenFocusCalls("onMount(() => focusOnOpen(input));")).toBe(0);
        expect(onOpenFocusCalls("onMount(() => { /* input.focus() */ });")).toBe(0);
    });
});
