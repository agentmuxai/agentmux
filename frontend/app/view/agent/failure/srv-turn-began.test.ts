// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";

const restoreToComposer = vi.hoisted(() => vi.fn());
vi.mock("../composer-restore", () => ({ restoreToComposer }));
vi.mock("../attachments/attachment-draft", () => ({ getAttachmentDraft: () => ({ restoreRefs: vi.fn(async () => {}) }) }));

import { forgetRefusedSend, refusedSendOf, rememberRefusedSend } from "./refused-send";
import { refusedMessageFailure } from "./refused-message";
import { takeDownForSrvTurn } from "./srv-turn-began";

afterEach(() => {
    forgetRefusedSend("b1");
    vi.clearAllMocks();
});

function pane(failure: unknown, pending: unknown[] = []) {
    return { state: { failure, pending } as never, dispatchPane: vi.fn() };
}

const row = { data: { code: "unknown_non_zero" } };

describe("takeDownForSrvTurn", () => {
    it("gives a refused message back to the composer before the row, its only way back, goes", () => {
        rememberRefusedSend("b1", { text: "are you there", attachments: [] });
        const model = pane(row);
        takeDownForSrvTurn("b1", model);
        expect(restoreToComposer).toHaveBeenCalledWith("b1", "are you there");
        expect(model.dispatchPane).toHaveBeenCalledWith({ type: "FailureCleared", reason: "recovered" }, "system");
    });

    it("leaves the row and the message while a send of the pane's own is on its way: it may be that message", () => {
        rememberRefusedSend("b1", { text: "are you there", attachments: [] });
        const model = pane(row, [{ id: "m1" }]);
        takeDownForSrvTurn("b1", model);
        expect(restoreToComposer).not.toHaveBeenCalled();
        expect(model.dispatchPane).not.toHaveBeenCalled();
        expect(refusedSendOf("b1")?.text).toBe("are you there");
    });

    it("takes the row down when nothing is kept, a send on its way or not", () => {
        const model = pane(row, [{ id: "m1" }]);
        takeDownForSrvTurn("b1", model);
        expect(model.dispatchPane).toHaveBeenCalledTimes(1);
    });

    it("leaves the row of a message that was not sent: a turn someone else started does not send it", () => {
        const model = pane({ data: refusedMessageFailure("no controller for block 1") });
        takeDownForSrvTurn("b1", model);
        expect(model.dispatchPane).not.toHaveBeenCalled();
    });

    it("takes down the row of a send that got no answer: the turn may be its message", () => {
        const model = pane({ data: refusedMessageFailure("EC-TIME: still running") });
        takeDownForSrvTurn("b1", model);
        expect(model.dispatchPane).toHaveBeenCalledTimes(1);
    });

    it("does nothing with no row up: the turn may be the pane's own, whose message is still kept until it is taken", () => {
        rememberRefusedSend("b1", { text: "are you there", attachments: [] });
        const model = pane(null);
        takeDownForSrvTurn("b1", model);
        expect(restoreToComposer).not.toHaveBeenCalled();
        expect(model.dispatchPane).not.toHaveBeenCalled();
    });
});
