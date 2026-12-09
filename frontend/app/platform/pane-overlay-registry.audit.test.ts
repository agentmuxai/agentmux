// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The registry of overlays that can be drawn over a browser pane's page (a native surface above the DOM) is
 * `pane-overlay.ts`: an overlay registers with `usePaneOverlay`, `usePaneOverlayRect` or the `data-pane-overlay`
 * marker, and the host then cuts the page away under it (or hides the pane whole where it can't cut).
 *
 * A Portal is how an overlay gets above the pane, so every file that renders into one must either register or be
 * listed below with the reason it can never sit over a page. A new Portal that does neither fails here, instead
 * of showing up as a page drawn over a menu.
 */

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative, sep } from "node:path";
import { describe, expect, it } from "vitest";

const APP_DIR = join(__dirname, "..");

/** Files that render into a Portal and never sit over a page, by path under app/, with why. */
const NOT_OVER_A_PAGE: Record<string, string> = {
    "view/agent/components/AgentProgressBar.tsx": "a thin bar in the agent pane's own tab strip, never over another pane",
};

const REGISTERS = /usePaneOverlay|usePaneOverlayRect|data-pane-overlay/;
const USES_PORTAL = /<Portal\b|createPortal\(/;

function sourceFiles(dir: string, out: string[] = []): string[] {
    for (const name of readdirSync(dir)) {
        const path = join(dir, name);
        if (statSync(path).isDirectory()) {
            if (name === "__snapshots__" || name === "node_modules") continue;
            sourceFiles(path, out);
        } else if (/\.tsx?$/.test(name) && !/\.test\.tsx?$/.test(name)) {
            out.push(path);
        }
    }
    return out;
}

/** Whether the file registers directly, or through the one that renders its overlay. */
function registers(path: string, text: string): boolean {
    if (REGISTERS.test(text)) return true;
    // search.tsx renders the bar; the bar's own file registers it (search-parts.tsx).
    if (path.endsWith(`element${sep}search.tsx`)) {
        return REGISTERS.test(readFileSync(join(APP_DIR, "element", "search-parts.tsx"), "utf8"));
    }
    return false;
}

describe("every Portal overlay registers as a pane overlay", () => {
    const portalFiles = sourceFiles(APP_DIR)
        .map((path) => ({ path, rel: relative(APP_DIR, path).split(sep).join("/"), text: readFileSync(path, "utf8") }))
        .filter((f) => USES_PORTAL.test(f.text));

    it("finds the Portal files (the scan is not empty)", () => {
        expect(portalFiles.length).toBeGreaterThan(4);
    });

    it("lists no file that registers or that no longer uses a Portal", () => {
        for (const rel of Object.keys(NOT_OVER_A_PAGE)) {
            const file = portalFiles.find((f) => f.rel === rel);
            expect(file, `${rel} is listed as never over a page but renders no Portal`).toBeDefined();
            expect(registers(file!.path, file!.text), `${rel} registers: drop it from the list`).toBe(false);
        }
    });

    it("has no Portal file that neither registers nor says why it needn't", () => {
        const missing = portalFiles
            .filter((f) => !registers(f.path, f.text) && !(f.rel in NOT_OVER_A_PAGE))
            .map((f) => f.rel);
        expect(missing, "register with usePaneOverlay (pane-overlay.ts) or list in NOT_OVER_A_PAGE with a reason").toEqual([]);
    });
});
