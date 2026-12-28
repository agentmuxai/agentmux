// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment node

/**
 * The check of R25 (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md): text that names a place in AgentMux by a
 * path ("Connectors → Remotes", "Settings > Recording") carries a link to it, written as `<place to="..."/>` in the
 * app's strings (R24). It fails on an English string that names a place outside place markup, unless the string is in
 * the allow list with its reason, and on a new string literal in the code that names one, past the count each file has
 * today (those are to move into the dictionary as linked strings, and the count only comes down).
 */

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { describe, expect, it } from "vitest";
import en from "@/app/i18n/locales/en.json";

/** A place named by a path: a place's name, a separator, then a name. Any of the separators people have written; the
 *  operating system's own Settings ("System Settings → Privacy", "Windows Settings > Apps") is not a place of ours. */
const PLACE_PATH = /(?<!System |Windows )\b(Settings|Connectors|Memory|Kanban|Swarm|Audit|Maintenance|Vault)\s*(→|->|>|›|▸)\s*[A-Z]/;
const MARKUP = /<place\s+to="[^"]*"\s*(?:\/>|>[^<]*<\/place>)/g;

/** English strings that name a place in words on purpose, and why. */
const ALLOWED: Record<string, string> = {
    "lanPeer.review": "the label of a button that opens the place itself",
    "failureRow.accounts": "the label of a button that opens the place itself",
    "failureRow.openAccounts": "the tooltip of a button that opens the place itself",
    "failureRow.openSettingsTitle": "the tooltip of a button that opens the place itself",
    "agentBundlesTab.memoryBundles": "the label of a button that opens the place itself",
    "missingWidget.openSettings": "the label of a button that opens the place itself",
    "unavailable.action.openAccounts": "the label of a button that opens the place itself",
    "remoteDrive.off": "names a place on the other computer: a link here would open this computer's own",
};

/** Code that names a place by a path in a string literal today, by file: the count may come down, never go up. */
const LITERALS_TODAY: Record<string, number> = {
    "app/store/launch-phase-state/reducer.ts": 1,
    "app/view/accounts/oauth-catalog.ts": 1,
    "app/view/agent/flows/register-seeded-account.ts": 2,
};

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

/** The string literals of a source file that name a place by a path; comments are not literals. */
function placeLiterals(source: string): string[] {
    const code = source.replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|[^:])\/\/.*$/gm, "$1");
    const literals = code.match(/"(?:[^"\\\n]|\\.)*"|`(?:[^`\\]|\\.)*`|'(?:[^'\\\n]|\\.)*'/g) ?? [];
    return literals.filter((l) => PLACE_PATH.test(l.replace(MARKUP, "")));
}

describe("text that names a place carries a link to it (R25)", () => {
    it("in every English string, outside place markup, except the allowed ones", () => {
        const bare = Object.entries(en as Record<string, string>)
            .filter(([key, text]) => !(key in ALLOWED) && PLACE_PATH.test(text.replace(MARKUP, "")))
            .map(([key, text]) => `${key}: ${text}`);
        expect(bare).toEqual([]);
    });

    it("allows only strings that still name a place, so the list cannot go stale", () => {
        const stale = Object.keys(ALLOWED).filter((key) => !PLACE_PATH.test((en as Record<string, string>)[key] ?? ""));
        expect(stale).toEqual([]);
    });

    it("in the code's string literals, no more than each file has today", () => {
        const over: string[] = [];
        const counts: Record<string, number> = {};
        for (const file of walk(join(FRONTEND, "app"))) {
            const rel = relative(FRONTEND, file).split("\\").join("/");
            const n = placeLiterals(readFileSync(file, "utf8")).length;
            if (n === 0) continue;
            counts[rel] = n;
            if (n > (LITERALS_TODAY[rel] ?? 0)) over.push(`${rel}: ${n} (allowed ${LITERALS_TODAY[rel] ?? 0})`);
        }
        expect(over).toEqual([]);
        // A file that has fewer now lowers its number here, so the room can't be taken back.
        const lower = Object.entries(LITERALS_TODAY).filter(([rel, n]) => (counts[rel] ?? 0) < n).map(([rel, n]) => `${rel}: ${counts[rel] ?? 0} (listed ${n})`);
        expect(lower).toEqual([]);
    });

    it("can fail: a string that names a place in words is caught, and the same string with its link is not", () => {
        expect(PLACE_PATH.test("Set it in Connectors → Remotes.")).toBe(true);
        expect(PLACE_PATH.test('Set it in <place to="connectors/remotes"/>.'.replace(MARKUP, ""))).toBe(false);
        expect(placeLiterals('const a = "open Settings > Recording"; // Settings > Recording')).toHaveLength(1);
    });
});
