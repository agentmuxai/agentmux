// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The `<place>` markup of the app's strings (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md R24, G4).

import { describe, expect, it } from "vitest";
import en from "@/app/i18n/locales/en.json";
import { pseudoLocalize } from "@/app/i18n/pseudo";
import { placeMessage, placeText, splitPlaces } from "./place-markup";

describe("place markup", () => {
    it("reads a self-closing place as the registry's label and a place with words as those words", () => {
        const parts = splitPlaces('Set it in <place to="settings/recording#recording.engine"/>, or <place to="vault">the Vault</place>.');
        expect(parts.map((p) => p.kind)).toEqual(["text", "place", "text", "place", "text"]);
        const [, first, , second] = parts;
        expect(first.kind === "place" && first.link.canonical).toBe("agentmux://settings/recording#recording.engine");
        expect(first.kind === "place" && first.words).toBeUndefined();
        expect(second.kind === "place" && second.words).toBe("the Vault");
    });

    it("leaves a place this build can't open as its words, never a link", () => {
        const parts = splitPlaces('See <place to="nowhere/at/all">there</place> and <place to="settings/nope"/>.');
        expect(parts.every((p) => p.kind === "text")).toBe(true);
        expect(parts.map((p) => (p.kind === "text" ? p.text : "")).join("")).toBe("See there and .");
    });

    it("fills a value in as text: markup in a value is never a link (G4)", () => {
        const fill = (s: string) => s.replace("{{who}}", '<place to="vault"/>');
        const parts = splitPlaces("Asked by {{who}} in <place to=\"settings/recording\"/>.", fill);
        expect(parts.filter((p) => p.kind === "place")).toHaveLength(1);
        expect(parts[0]).toEqual({ kind: "text", text: 'Asked by <place to="vault"/> in ' });
    });

    it("gives the plain words for a tooltip and a toast's copy, and keeps the key for drawing the links", () => {
        expect(placeText("voice.notSetUp.message")).toBe("It needs a transcription engine: choose one in Settings › Recording.");
        expect(placeMessage("voice.notSetUp.message")).toEqual({
            message: "It needs a transcription engine: choose one in Settings › Recording.",
            messageKey: "voice.notSetUp.message",
        });
    });

    it("names only places this build can open, in every English string that has one", () => {
        const PLACE = /<place\s+to="([^"]*)"/g;
        const bad: string[] = [];
        let seen = 0;
        for (const [key, text] of Object.entries(en as Record<string, string>)) {
            for (const m of text.matchAll(PLACE)) {
                seen++;
                if (!splitPlaces(m[0] + "/>").some((p) => p.kind === "place")) bad.push(`${key}: ${m[1]}`);
            }
        }
        expect(seen).toBeGreaterThan(0);
        expect(bad).toEqual([]);
    });

    it("keeps the markup through the pseudo-locale", () => {
        const pseudo = pseudoLocalize('Open <place to="settings/recording">the setting</place> now');
        expect(pseudo).toContain('<place to="settings/recording">');
        expect(pseudo).toContain("</place>");
        expect(splitPlaces(pseudo).some((p) => p.kind === "place")).toBe(true);
    });
});
