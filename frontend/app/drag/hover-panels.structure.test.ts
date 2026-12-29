// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A structural check on the drag mode of a pane or a tab (drag-session.ts): every panel that opens on pointer hover
// opens through a path that asks `hoverPanelMayOpen()`. The paths are few and shared (the Tooltip, the title tooltip,
// the agent pane's peek, the status bar's tip, the hover intent of flyouts and submenus); this lists them, and fails on
// a file that adds a hover trigger of its own without being classified here, so a new kind of hover panel is decided
// about the day it is written.
//
// It is a tripwire, not a proof: a file that holds a guarded primitive and also opens a panel of its own on hover
// passes. The guarded primitives themselves are held by their own tests (each refuses an open in every drag kind).

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative, sep } from "node:path";
import { describe, expect, it } from "vitest";

const ROOT = join(process.cwd(), "frontend");

/** The paths every hover panel opens through, and where each asks the guard. */
const GUARDED_PATHS = [
    "app/element/tooltip-state.ts",
    "app/element/title-tooltip.ts",
    "app/view/agent/hooks/useNodePeek.ts",
    "app/view/agent/components/PeekOverlay.tsx",
    "app/statusbar/StatusBarTip.tsx",
    "app/util/submenu-hover.ts",
];

/** A file that has a hover trigger but opens no panel with it, and why. */
const NOT_A_PANEL: Record<string, string> = {
    "app/block/header-elems.ts": "passes a header element's mouse handlers through; the element's own code decides what they do",
    "app/components/context-menu.tsx": "highlights a row of a menu that is already open (a press closes a menu, so none is open in a drag)",
    "app/element/ui/Swatch.tsx": "reports a hover on a colour swatch to its owner, which previews a colour; no panel",
    "app/notification/notificationbubbles.tsx": "a hover holds a toast's countdown; the toast is already shown",
    "app/tab/droppable-tab.tsx": "warms a tab's snapshot on hover; no panel",
    "app/view/agent/attachments/AttachmentTray.tsx": "a hover holds the undo countdown of a removal; no panel",
    "app/view/agent/components/SlashAutocomplete.tsx": "highlights a row of a picker that is open (typing opened it)",
    "app/view/agent/components/SlashCommandPicker.tsx": "highlights a row of a picker that is open",
    "app/view/drone/drone-agent-picker.tsx": "highlights a row of a list that typing opened; no panel opens on hover",
    "app/view/agent/components/ToolBlock.tsx": "holds the block open while the pointer is on it; its peek is useToolPeek over useNodePeek (guarded)",
    "app/view/agent/components/question-panel-activity.ts": "notes that the pointer is on a question panel, which is already open",
    "app/view/agent/components/question-panel-view.tsx": "notes that the pointer is on a question panel, which is already open",
    "app/view/swarm/swarm-order-hold.ts": "holds the Swarm's reordering while the pointer is on it; no panel",
    "app/view/swarm/swarm-row-cut-tips.ts": "puts a cut mark's words in its label before the shared tooltip reads it; that tooltip opens the panel",
    "app/window/more-dropdown-parts.tsx": "rows of the dropdown that a click opened; its submenus open through createSubmenuHover (guarded)",
    "app/workspace/floating-pane-workspace.tsx": "puts the resize cursor back under a still pointer; no panel",
    "layout/lib/TileLayout.darwin.tsx": "sets the cursor over a tile edge; no panel",
};

const TRIGGER = /onMouseEnter|onPointerEnter|["']mouseenter["']|["']pointerenter["']|onMouseOver|["']mouseover["']|["']pointerover["']/;
/** What marks a file as going through a guarded path for what it opens on hover. */
const GUARDED_USE = /hoverPanelMayOpen|useNodePeek|createSubmenuHover|handlePeekEnter|<Tooltip|<PeekOverlay|\btip\(|data-tip|\bpeek\.node|onTriggerEnter/;

function sourceFiles(dir: string, out: string[] = []): string[] {
    for (const name of readdirSync(dir)) {
        const path = join(dir, name);
        if (statSync(path).isDirectory()) {
            if (name !== "node_modules") sourceFiles(path, out);
        } else if (/\.(ts|tsx)$/.test(name) && !/\.(test|d)\.(ts|tsx)$/.test(name) && !path.includes(`${sep}__tests__${sep}`)) {
            out.push(path);
        }
    }
    return out;
}

const posix = (p: string): string => relative(ROOT, p).split(sep).join("/");

/** What the check says of one file: null when it is fine, else why not. */
export function hoverFileProblem(path: string, src: string): string | null {
    if (!TRIGGER.test(src)) return null;
    if (GUARDED_USE.test(src) || path in NOT_A_PANEL) return null;
    return `${path} has a hover trigger and is neither on a guarded path nor classified in NOT_A_PANEL`;
}

describe("every panel that opens on hover goes through the drag-mode guard", () => {
    it("asks hoverPanelMayOpen() in each of the shared open paths", () => {
        for (const path of GUARDED_PATHS) {
            const src = readFileSync(join(ROOT, path), "utf8");
            expect(src, path).toMatch(/hoverPanelMayOpen/);
            expect(src, path).toMatch(/from "@\/app\/drag\/drag-session"/);
        }
    });

    it("closes what is open when the mode starts, in each path that holds state (not the render-only peek overlay)", () => {
        for (const path of GUARDED_PATHS.filter((p) => !p.endsWith("PeekOverlay.tsx") && !p.endsWith("tooltip-state.ts"))) {
            expect(readFileSync(join(ROOT, path), "utf8"), path).toMatch(/onHoverPanelsBlocked/);
        }
        // The Tooltip closes through the guard in its reactive open state.
        expect(readFileSync(join(ROOT, "app/element/tooltip-state.ts"), "utf8")).toMatch(/!hoverPanelMayOpen\(\)/);
    });

    it("finds no source file with a hover trigger of its own that nobody has classified", () => {
        const problems = sourceFiles(ROOT)
            .map((f) => hoverFileProblem(posix(f), readFileSync(f, "utf8")))
            .filter((p): p is string => p !== null);
        expect(problems).toEqual([]);
    });

    it("keeps its classification honest: every classified file still exists and still has a hover trigger", () => {
        for (const path of Object.keys(NOT_A_PANEL)) {
            expect(TRIGGER.test(readFileSync(join(ROOT, path), "utf8")), `${path} no longer has a hover trigger: drop it from NOT_A_PANEL`).toBe(true);
        }
    });

    it("would catch a new hover panel written without the guard", () => {
        const handRolled = `export const X = () => <div onMouseEnter={() => setOpen(true)}>{open() && <Portal><div>card</div></Portal>}</div>;`;
        expect(hoverFileProblem("app/new/hover-card.tsx", handRolled)).not.toBeNull();
        expect(hoverFileProblem("app/new/hover-card.tsx", `import { hoverPanelMayOpen } from "@/app/drag/drag-session"; ${handRolled}`)).toBeNull();
        expect(hoverFileProblem("app/new/plain.tsx", "export const Y = () => <div>no hover</div>;")).toBeNull();
    });
});
