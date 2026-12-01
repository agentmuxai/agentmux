// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { computerChipName, handoverDetail, handoverLabel, hasOtherComputer } from "./my-agents-computer";

const peer = (hostname: string) => ({ hostname });

describe("the computer chip on a My Agents tile", () => {
    it("says nothing while this computer is the only one", () => {
        expect(computerChipName([], "Narko")).toBeUndefined();
        expect(computerChipName([peer("narko")], "Narko")).toBeUndefined();
    });
    it("names this computer once another is on the LAN, whatever its case", () => {
        expect(computerChipName([peer("starpower")], "Narko")).toBe("Narko");
        expect(hasOtherComputer([peer("NARKO"), peer("charlie")], "narko")).toBe(true);
    });
    it("says nothing when srv has not said its own name yet", () => {
        expect(computerChipName([peer("starpower")], "")).toBeUndefined();
    });
    it("ignores a peer with no name", () => {
        expect(hasOtherComputer([peer("  ")], "Narko")).toBe(false);
    });
});

describe("what a tile says of an agent that went elsewhere", () => {
    const at_ms = 1;
    it("names the computer a moved agent lives on", () => {
        expect(handoverLabel({ state: "moved", to: "starpower", at_ms })).toBe("Moved to starpower");
        expect(handoverLabel({ state: "moved", to: "", at_ms })).toBe("Moved to another computer");
    });
    it("says a hand-over to a file is a file, and to a computer is that computer", () => {
        expect(handoverLabel({ state: "handed_over", to: "a file", at_ms })).toBe("Handed over (saved to a file)");
        expect(handoverLabel({ state: "handed_over", to: "charlie", at_ms })).toBe("Handed over to charlie");
    });
    it("repeats the whole label in the tooltip, for a name the tag has cut", () => {
        const long = "a-very-long-computer-name-that-the-tag-will-cut-with-an-ellipsis";
        expect(handoverDetail({ state: "moved", to: long, at_ms })).toContain(`Moved to ${long}`);
    });
});
