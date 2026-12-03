// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Driving a remote pane (remote-pane-drive.ts): it opens watching whatever the host allowed, driving is the person's
// click, a host that has not allowed it is never offered, and a message the host did not take is kept with its reason.

import { describe, expect, it } from "vitest";
import { createRemoteDrive, type RemoteDriveRpc } from "./remote-pane-drive";

const TARGET = { computer: "c1", agent: "korp" };

function setup(answers: string[] = []) {
    const sent: Array<{ message: string; id: string }> = [];
    const rpc: RemoteDriveRpc = {
        send: async (_t, message, id) => {
            sent.push({ message, id });
            const refusal = answers.shift();
            if (refusal) throw new Error(refusal);
            return { status: "delivered" };
        },
    };
    return { drive: createRemoteDrive(TARGET, rpc), sent };
}

describe("createRemoteDrive", () => {
    it("opens watching, even when the host allowed driving", async () => {
        const { drive, sent } = setup();
        drive.learn("allowed");
        expect(drive.driving()).toBe(false);
        expect(await drive.send("hello")).toBe(false);
        expect(sent).toEqual([]);
    });

    it("drives on a person's click, and goes back to watching in one", async () => {
        const { drive, sent } = setup();
        drive.learn("allowed");
        drive.start();
        expect(drive.driving()).toBe(true);
        expect(await drive.send("hello")).toBe(true);
        expect(sent.map((s) => s.message)).toEqual(["hello"]);
        drive.stop();
        expect(drive.driving()).toBe(false);
        expect(await drive.send("again")).toBe(false);
        expect(sent).toHaveLength(1);
    });

    it("never starts when the host has not allowed it, and stops if it says so later", () => {
        const { drive } = setup();
        drive.learn("off");
        drive.start();
        expect(drive.driving()).toBe(false);
        drive.learn("allowed");
        drive.start();
        expect(drive.driving()).toBe(true);
        drive.learn("off");
        expect(drive.driving()).toBe(false);
    });

    it("offers driving while the host has not said, and lets the host refuse the send", async () => {
        const { drive } = setup(["Area54 has not let this computer drive."]);
        expect(drive.grant()).toBe("unknown");
        drive.start();
        expect(drive.driving()).toBe(true);
        expect(await drive.send("hello")).toBe(false);
        expect(drive.error()).toBe("Area54 has not let this computer drive.");
    });

    it("sends the same text again under the same id, so the host takes it once, and a new send under a new one", async () => {
        const { drive, sent } = setup(["Cannot reach Area54."]);
        drive.learn("allowed");
        drive.start();
        expect(await drive.send("hello")).toBe(false);
        expect(drive.error()).toBe("Cannot reach Area54.");
        expect(await drive.send("hello")).toBe(true);
        expect(drive.error()).toBe("");
        expect(sent[1].id).toBe(sent[0].id);
        expect(await drive.send("hello")).toBe(true);
        expect(sent[2].id).not.toBe(sent[0].id);
    });

    it("takes the open answer's grant only when the host has not said it since", () => {
        const heardFirst = setup().drive;
        heardFirst.learn("off");
        heardFirst.learnFromOpen("allowed");
        expect(heardFirst.grant()).toBe("off");
        const openOnly = setup().drive;
        openOnly.learnFromOpen("allowed");
        expect(openOnly.grant()).toBe("allowed");
    });

    it("sends nothing for an empty message", async () => {
        const { drive, sent } = setup();
        drive.learn("allowed");
        drive.start();
        expect(await drive.send("  \n")).toBe(false);
        expect(sent).toEqual([]);
    });
});
