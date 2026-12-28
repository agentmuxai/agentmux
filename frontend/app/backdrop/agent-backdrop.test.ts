// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { PALETTE } from "@/app/theme/palette";
import { agentBackdrop, FOLLOW_BORDER, NO_BACKDROP, storedBackdrop } from "./agent-backdrop";

const teal = PALETTE.find((s) => s.id === "teal")!;
const black = PALETTE.find((s) => s.id === "black")!;
const record = (id: string) => ({ kind: "builtin", id, polarity: "follow", version: 1 });

describe("what an agent's saved backdrop means for a pane", () => {
    it("is the border's own hue while it follows the border", () => {
        expect(agentBackdrop(FOLLOW_BORDER, teal.hex)).toEqual(record("teal"));
        expect(agentBackdrop(FOLLOW_BORDER, teal.hex.toUpperCase())).toEqual(record("teal"));
    });

    it("is the nearest hue for a colour that is no slot's", () => {
        expect(agentBackdrop(FOLLOW_BORDER, "#14b8a6")?.kind).toBe("builtin");
    });

    it("is none for a black or white border, or no colour", () => {
        expect(agentBackdrop(FOLLOW_BORDER, black.hex)).toBeNull();
        expect(agentBackdrop(FOLLOW_BORDER, "")).toBeNull();
    });

    it("is none when the person chose none", () => {
        expect(agentBackdrop(NO_BACKDROP, teal.hex)).toBeNull();
    });

    it("is the person's own pick, whatever the border is", () => {
        const pick = { kind: "builtin" as const, id: "rose", polarity: "dark" as const, version: 1 };
        expect(agentBackdrop(storedBackdrop(pick), teal.hex)).toEqual(pick);
        const colour = { kind: "color" as const, hex: "#123456", polarity: "follow" as const, version: 1 };
        expect(agentBackdrop(storedBackdrop(colour), teal.hex)).toEqual(colour);
    });

    it("stores no pick as none", () => {
        expect(storedBackdrop(null)).toBe(NO_BACKDROP);
    });

    it("is none for a saved value that can't be read", () => {
        for (const bad of ["{", "teal", '{"kind":"builtin","id":"nope"}', '{"kind":"builtin","id":"teal","version":2}', "null"]) {
            expect(agentBackdrop(bad, teal.hex), bad).toBeNull();
        }
    });
});
