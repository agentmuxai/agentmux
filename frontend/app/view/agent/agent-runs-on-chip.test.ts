// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";
import { runsOnChip } from "./agent-runs-on-chip";

/** The chip, as the text button it is. */
function chipOf(input: Parameters<typeof runsOnChip>[0]) {
    const [chip] = runsOnChip(input);
    if (chip?.elemtype !== "textbutton") throw new Error("expected a text button");
    return chip;
}

const base = { computer: "narko", moved: false, movable: true, openMove: vi.fn() };

describe("the runs on chip in an agent pane's header", () => {
    it("says nothing while no other computer is on the LAN", () => {
        expect(runsOnChip({ ...base, computer: undefined })).toEqual([]);
    });

    it("says nothing for an agent that moved: its pane says where it went", () => {
        expect(runsOnChip({ ...base, moved: true })).toEqual([]);
    });

    it("names this computer, and opens the Move panel when the agent can be moved", () => {
        const openMove = vi.fn();
        const chip = chipOf({ ...base, openMove });
        expect(chip.text).toBe("runs on narko");
        expect(chip.title).toContain("Click to move it");
        chip.onClick?.({} as MouseEvent);
        expect(openMove).toHaveBeenCalledOnce();
    });

    it("is only text, with its tooltip, for an agent that has no saved definition to move", () => {
        const chip = chipOf({ ...base, movable: false });
        expect(chip.onClick).toBeUndefined();
        expect(chip.title).toBe("This agent runs on narko: its process, history and memory are there.");
    });
});
