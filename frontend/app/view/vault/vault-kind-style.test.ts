// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Every kind of entry has an icon for its row's chip, and the icon exists in the font the app ships.

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { KIND_ICONS, kindIcon, KINDS_WITHOUT_ICON } from "./vault-kind-style";
import { VAULT_KINDS } from "./vault-kinds";

describe("the kind chip's icons", () => {
    it("has one for every kind the pane can make, and none for a kind it cannot", () => {
        expect(KINDS_WITHOUT_ICON()).toEqual([]);
        expect(Object.keys(KIND_ICONS).sort()).toEqual(VAULT_KINDS.map((k) => k.name).sort());
    });

    it("names only icons the shipped font has", () => {
        const css = readFileSync(new URL("../../../../public/fontawesome/css/fontawesome.min.css", import.meta.url), "utf8");
        for (const [kind, icon] of Object.entries(KIND_ICONS)) {
            expect(css.includes(`.fa-${icon}`), `${kind} wears fa-${icon}`).toBe(true);
        }
    });

    it("tells the kinds of one section apart by their icon, since they share a hue", () => {
        const bySection = new Map<string, string[]>();
        for (const k of VAULT_KINDS) bySection.set(k.section, [...(bySection.get(k.section) ?? []), kindIcon(k.name)]);
        // Cards and banks differ; the identity numbers share the number sign, which their own names tell apart.
        expect(new Set(bySection.get("cards")).size).toBe(2);
        expect(new Set(bySection.get("personal")).size).toBeGreaterThanOrEqual(5);
    });

    it("gives a kind this build does not know a key, so a newer srv's kind still shows a chip", () => {
        expect(kindIcon("something-new")).toBe("key");
    });
});
