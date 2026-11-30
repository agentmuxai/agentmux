// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment node

/**
 * The check of R15 (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md §5): a place in AgentMux is opened through
 * the resolver (`openDestination`), not by code of its own. It fails on a new call of `openOrFocusPaneByView` or
 * `openOrFocusPaneIdByView` outside the framework, and on a new hand-written `<view>:section` key in a pane's meta
 * outside the framework and outside that view's own folder (a view keeps its own section in its meta). The openers of
 * §2.2 that are still to be replaced are counted per file as they are today: a count may come down, never go up, and
 * a file that has fewer lowers its number here.
 */

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { describe, expect, it } from "vitest";

/** The framework: the resolver, the function it makes or finds a pane with, and the saved-section contract. */
const FRAMEWORK = ["app/deeplinks/", "app/store/block-component-registry.ts", "app/store/pane-sections.ts"];

/** Today's openers outside the framework, by file: [calls of `openOrFocusPane(Id)ByView`, hand-written section keys]. */
const TODAY: Record<string, [number, number]> = {
    "app/block/missing-widget.tsx": [0, 1],
    "app/statusbar/LanPeerRow.tsx": [2, 2],
    "app/statusbar/summary-go.ts": [3, 0],
    "app/statusbar/SummaryStatus.tsx": [1, 0],
    "app/store/command-registry.ts": [3, 2],
    "app/store/keyboard-focus-request.ts": [1, 2],
    "app/store/keymodel.ts": [2, 0],
    "app/store/palette-open-pane.ts": [1, 0],
    "app/store/section-panes.ts": [2, 0],
    "app/util/open-kanban-task.ts": [1, 0],
    "app/view/audit/open-audit.ts": [3, 0],
    "app/view/browser/browser-view.tsx": [1, 0],
    "app/view/drone/open-drone.ts": [1, 0],
    "app/view/settings/open-settings.ts": [1, 0],
    "app/view/vault/open-vault.ts": [2, 0],
    "app/view/vault/vault-activity.tsx": [1, 0],
    "app/view/warden/open-warden.ts": [1, 0],
    "app/window/action-widgets-config.ts": [1, 0],
};

const OPENER = /\bopenOrFocusPane(?:Id)?ByView\s*\(/g;
/** A `<view>:section` key written into an object or assigned: `"settings:section": …`, `meta["vault:section"] = …`. */
const SECTION_KEY = /["'`]([a-z][a-z-]*):section["'`]\s*\]?\s*[:=](?!=)/g;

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

/** How many ad-hoc openers a source file at `rel` (relative to `frontend/`) has: [opener calls, section keys]. */
function openersIn(source: string, rel: string): [number, number] {
    if (FRAMEWORK.some((f) => (f.endsWith("/") ? rel.startsWith(f) : rel === f))) return [0, 0];
    const code = source.replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|[^:])\/\/.*$/gm, "$1");
    const ownView = /^app\/view\/([^/]+)\//.exec(rel)?.[1];
    const calls = code.match(OPENER)?.length ?? 0;
    const keys = [...code.matchAll(SECTION_KEY)].filter((m) => m[1] !== ownView).length;
    return [calls, keys];
}

describe("a place is opened through the resolver (R15)", () => {
    it("no file opens a place its own way more often than it does today, and a file that does less lowers its count", () => {
        const counts: Record<string, [number, number]> = {};
        for (const file of walk(join(FRONTEND, "app"))) {
            const rel = relative(FRONTEND, file).split("\\").join("/");
            const n = openersIn(readFileSync(file, "utf8"), rel);
            if (n[0] || n[1]) counts[rel] = n;
        }
        const over = Object.entries(counts)
            .filter(([rel, [calls, keys]]) => calls > (TODAY[rel]?.[0] ?? 0) || keys > (TODAY[rel]?.[1] ?? 0))
            .map(([rel, n]) => `${rel}: ${n.join(", ")} (allowed ${(TODAY[rel] ?? [0, 0]).join(", ")}): open it with openDestination`);
        expect(over).toEqual([]);
        const lower = Object.entries(TODAY)
            .filter(([rel, [calls, keys]]) => (counts[rel]?.[0] ?? 0) < calls || (counts[rel]?.[1] ?? 0) < keys)
            .map(([rel, n]) => `${rel}: ${(counts[rel] ?? [0, 0]).join(", ")} (listed ${n.join(", ")})`);
        expect(lower).toEqual([]);
    });

    it("can fail: a new opener and a hand-written section key are caught; the framework, a view's own section and a comment are not", () => {
        const opener = 'void openOrFocusPaneByView("vault", { meta: { view: "vault" } });';
        const meta = 'createBlock({ meta: { view: "settings", "settings:section": "devices" } });';
        expect(openersIn(opener, "app/statusbar/new-row.tsx")).toEqual([1, 0]);
        expect(openersIn(meta, "app/statusbar/new-row.tsx")).toEqual([0, 1]);
        expect(openersIn('meta["vault:section"] = "cards";', "app/block/x.ts")).toEqual([0, 1]);
        expect(openersIn(opener + meta, "app/deeplinks/open.ts")).toEqual([0, 0]);
        expect(openersIn('model.setMeta({ "vault:section": id });', "app/view/vault/vault-view.tsx")).toEqual([0, 0]);
        expect(openersIn('if (meta["settings:section"] === "keyboard") go();', "app/block/x.ts")).toEqual([0, 0]);
        expect(openersIn('// openOrFocusPaneByView("vault") and "settings:section": x', "app/block/x.ts")).toEqual([0, 0]);
    });
});
