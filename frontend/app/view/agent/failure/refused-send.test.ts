// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";
import type { AttachmentRef } from "@/types/rpc/AttachmentRef";
import { forgetRefusedSend, refusedSendOf, rememberRefusedSend, sendAfterFirstSignIn, sendRefused } from "./refused-send";

describe("refused sends", () => {
    afterEach(() => forgetRefusedSend("b1"));

    it("keeps both messages when a second send is refused before Move here", () => {
        const att = { path: "a.png" } as unknown as AttachmentRef;
        rememberRefusedSend("b1", { text: "first", attachments: [] });
        rememberRefusedSend("b1", { text: "second", attachments: [att] });
        expect(refusedSendOf("b1")).toEqual({ text: "first\n\nsecond", attachments: [att] });
    });

    it("does not repeat the kept message when its resend is refused again", () => {
        rememberRefusedSend("b1", { text: "first", attachments: [] });
        rememberRefusedSend("b1", { text: "first", attachments: [] });
        expect(refusedSendOf("b1")?.text).toBe("first");
    });

    it("keeps both payloads when the same text is refused with different attachments", () => {
        const one = { path: "1.png" } as unknown as AttachmentRef;
        const two = { path: "2.png" } as unknown as AttachmentRef;
        rememberRefusedSend("b1", { text: "look", attachments: [one] });
        rememberRefusedSend("b1", { text: "look", attachments: [two] });
        expect(refusedSendOf("b1")?.attachments).toEqual([one, two]);
    });

    const doc = { text: "# Session Context", attachments: [], system: true };

    it("keeps AgentMux's document and the person's words apart", () => {
        rememberRefusedSend("b1", doc);
        rememberRefusedSend("b1", { text: "say ok", attachments: [] });
        expect(refusedSendOf("b1")).toEqual({ text: "say ok", attachments: [] });
    });

    it("sends each again as what it is, AgentMux's document first, and keeps neither", async () => {
        const att = { path: "a.png" } as unknown as AttachmentRef;
        rememberRefusedSend("b1", { text: "say ok", attachments: [att] });
        rememberRefusedSend("b1", doc);
        const send = vi.fn(async () => {});
        await sendRefused("b1", send);
        expect(send.mock.calls).toEqual([
            ["# Session Context", [], true],
            ["say ok", [att], undefined],
        ]);
        expect(refusedSendOf("b1")).toBeUndefined();
        expect(sendRefused("b1", send)).toBeUndefined();
    });

    it("sends the held words once after a first sign-in made here, behind the start-up document", async () => {
        rememberRefusedSend("b1", { text: "hi", attachments: [] });
        const order: string[] = [];
        const startup = async () => {
            // Taken first: the document going through would otherwise put the words back in the box.
            expect(refusedSendOf("b1")).toBeUndefined();
            order.push("start-up");
        };
        await sendAfterFirstSignIn("b1", startup, async (text) => void order.push(text));
        expect(order).toEqual(["start-up", "hi"]);
    });

    it("writes no second start-up document when the first one was refused too", async () => {
        rememberRefusedSend("b1", doc);
        rememberRefusedSend("b1", { text: "hi", attachments: [] });
        const startup = vi.fn(async () => {});
        const sent: string[] = [];
        await sendAfterFirstSignIn("b1", startup, async (text) => void sent.push(text));
        expect(startup).not.toHaveBeenCalled();
        expect(sent).toEqual(["# Session Context", "hi"]);
    });

    it("forgets a kept message", () => {
        rememberRefusedSend("b1", { text: "x", attachments: [] });
        forgetRefusedSend("b1");
        expect(refusedSendOf("b1")).toBeUndefined();
    });
});
