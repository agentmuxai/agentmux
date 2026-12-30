// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { updateWait } from "./update-wait";

const turn = (...agents: string[]) => agents.map((agent) => ({ agent, why: "turn" }));

describe("updateWait: what a restart says while it waits for agents", () => {
    it("is not a wait with nobody to wait for: nothing can say 'waiting for 0 agents'", () => {
        expect(updateWait([], 0)).toBeNull();
        expect(updateWait(undefined, 0)).toBeNull();
        expect(updateWait(undefined, -1)).toBeNull();
    });

    it("names one, two and three agents", () => {
        expect(updateWait(turn("Vmer"), 1)).toEqual({
            lines: ["Waiting for Vmer to finish its turn."],
            interrupts: "Restart anyway interrupts Vmer.",
        });
        expect(updateWait(turn("Vmer", "Deke"), 2)).toEqual({
            lines: ["Waiting for Vmer and Deke to finish their turn."],
            interrupts: "Restart anyway interrupts Vmer and Deke.",
        });
        expect(updateWait(turn("Vmer", "Deke", "Posa"), 3)).toEqual({
            lines: ["Waiting for Vmer, Deke and Posa to finish their turn."],
            interrupts: "Restart anyway interrupts Vmer, Deke and Posa.",
        });
    });

    it("says so when the number of unsaved files couldn't be read", () => {
        expect(updateWait([{ agent: "", why: "unsaved_files" }], 1)).toEqual({
            lines: ["AgentMux can't tell whether anything has unsaved changes. Check your panes first."],
            interrupts: "Restart anyway loses unsaved changes.",
            unsaved: true,
        });
    });

    it("asks about a command that still runs in a terminal, beside the agents when there are some", () => {
        const command = { agent: "", why: "terminal_work" };
        expect(updateWait([command], 1)).toEqual({
            lines: ["Waiting for a command in a terminal to end."],
            interrupts: "Restart anyway stops what runs in your terminals.",
            terminal: true,
        });
        expect(updateWait([command, ...turn("Vmer")], 2)).toEqual({
            lines: ["Waiting for a command in a terminal to end.", "Waiting for Vmer to finish its turn."],
            interrupts: "Restart anyway stops what runs in your terminals and interrupts Vmer.",
            terminal: true,
        });
    });

    it("says both losses when files are unsaved and a command runs", () => {
        const files = { agent: "", why: "unsaved_files", files: 1 };
        const command = { agent: "", why: "terminal_work" };
        expect(updateWait([files, command], 2)).toMatchObject({
            interrupts: "Restart anyway loses unsaved changes and stops what runs in your terminals.",
            unsaved: true,
            terminal: true,
        });
    });

    it("says three losses in one sentence, with an agent that is retrying named as any other", () => {
        const files = { agent: "", why: "unsaved_files", files: 1 };
        const command = { agent: "", why: "terminal_work" };
        const all = "Restart anyway loses unsaved changes, stops what runs in your terminals, and interrupts Vmer.";
        expect(updateWait([files, command, ...turn("Vmer")], 3)?.interrupts).toBe(all);
        const retrying = updateWait([files, command, { agent: "Vmer", why: "network_retry" }], 3);
        expect(retrying?.lines).toContain("Waiting for Vmer, which is retrying after a network error.");
        expect(retrying?.interrupts).toBe(all);
    });

    it("names two agents, or counts them, inside the one sentence", () => {
        const files = { agent: "", why: "unsaved_files", files: 1 };
        const interrupts = (...agents: string[]) => updateWait([files, ...turn(...agents)], agents.length + 1)?.interrupts;
        expect(interrupts("Vmer", "Deke")).toBe("Restart anyway loses unsaved changes and interrupts Vmer and Deke.");
        expect(interrupts("A", "B", "C", "D")).toBe("Restart anyway loses unsaved changes and interrupts 4 agents' turns.");
        expect(interrupts("")).toBe("Restart anyway loses unsaved changes and interrupts 1 agent's turn.");
    });

    it("counts more than three", () => {
        expect(updateWait(turn("A", "B", "C", "D"), 4)).toEqual({
            lines: ["Waiting for 4 agents to finish their turn."],
            interrupts: "Restart anyway interrupts their turns.",
        });
    });

    it("says what holds a turn up when its request is being retried", () => {
        expect(updateWait([{ agent: "Vmer", why: "network_retry" }], 1)).toEqual({
            lines: ["Waiting for Vmer, which is retrying after a network error."],
            interrupts: "Restart anyway interrupts Vmer.",
        });
        expect(updateWait([...turn("Deke"), { agent: "Vmer", why: "api_retry" }], 2)).toEqual({
            lines: ["Waiting for Deke to finish its turn.", "Waiting for Vmer, which is retrying after an API error."],
            interrupts: "Restart anyway interrupts Deke and Vmer.",
        });
        expect(updateWait([...turn("A", "B", "C"), { agent: "D", why: "network_retry" }, { agent: "E", why: "api_retry" }], 5)?.lines).toEqual([
            "Waiting for 5 agents to finish their turn.",
            "2 of them are retrying after an error.",
        ]);
    });

    it("counts when srv gave no names, or a pane has none", () => {
        // An srv that only counts.
        expect(updateWait(undefined, 1)).toEqual({ lines: ["Waiting for 1 agent to finish its turn."], interrupts: "Restart anyway interrupts its turn." });
        expect(updateWait([], 2)?.lines).toEqual(["Waiting for 2 agents to finish their turn."]);
        // A pane without a name is never written as an empty name.
        expect(updateWait([...turn("Vmer"), { agent: "", why: "turn" }], 2)?.lines).toEqual(["Waiting for 2 agents to finish their turn."]);
        expect(updateWait([{ agent: "", why: "network_retry" }], 1)?.lines).toEqual(["Waiting for 1 agent to finish its turn.", "It is retrying after an error."]);
    });

    it("says an ACP harness can't be asked to pause and when its turn is cancelled", () => {
        const wait = updateWait([{ agent: "Deephar", why: "acp_turn", cancel_in_s: 95 }], 1);
        expect(wait?.lines).toEqual(["Waiting for Deephar, an ACP harness that can't be asked to pause. Its turn is cancelled in 95 s unless it ends first."]);
        expect(wait?.interrupts).toBe("Restart anyway interrupts Deephar.");
    });

    it("says an ACP harness is being asked to end its turn once the grace is up", () => {
        const wait = updateWait([{ agent: "Deephar", why: "acp_turn", cancel_in_s: 0 }], 1);
        expect(wait?.lines).toEqual(["Deephar, an ACP harness that can't be asked to pause, is being asked to end its turn."]);
    });

    it("keeps an ACP harness apart from the agents that are retrying", () => {
        const wait = updateWait([{ agent: "A", why: "turn" }, { agent: "D", why: "acp_turn", cancel_in_s: 10 }], 2);
        expect(wait?.lines[0]).toBe("Waiting for A to finish its turn.");
        expect(wait?.lines[1]).toContain("Waiting for D, an ACP harness");
        expect(wait?.lines.some((l) => l.includes("retrying"))).toBe(false);
    });

    it("counts ACP harnesses in the summary when there are too many to name", () => {
        const many = ["A", "B", "C"].map((agent) => ({ agent, why: "turn" }));
        const lines = updateWait([...many, { agent: "D", why: "acp_turn", cancel_in_s: 30 }], 4)?.lines ?? [];
        expect(lines[0]).toBe("Waiting for 4 agents to finish their turn.");
        expect(lines).toContain("One is an ACP harness that can't be asked to pause; its turn is cancelled after a short wait.");
    });
});

describe("updateWait: a locked keyring", () => {
    it("is asked about beside the files and the agents, and says what going ahead leaves", () => {
        const on = [{ agent: "", why: "unsaved_files", files: 1 }, { agent: "", why: "keyring_locked" }, ...turn("Vmer")];
        const waited = updateWait(on, 3);
        expect(waited?.keyring).toBe(true);
        expect(waited?.lines[1]).toContain("Your keyring is locked.");
        expect(waited?.interrupts).toBe("Restart anyway loses unsaved changes, leaves your keyring locked, and interrupts Vmer.");
    });
});
