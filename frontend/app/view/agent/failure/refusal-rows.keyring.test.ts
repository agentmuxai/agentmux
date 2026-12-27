// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A send refused while the pane waits for the keyring: no row about restarting, and the words go back to the box. */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let waiting = false;
vi.mock("../unavailable/keyring-wait", () => ({ waitsForKeyring: () => waiting }));
const raiseFailure = vi.fn();
vi.mock("./failure-writer", () => ({ raiseFailure: (...a: unknown[]) => raiseFailure(...a), clearFailure: vi.fn() }));
const restoreRefusedSend = vi.fn(async () => {});
vi.mock("./refused-send-restore", () => ({ restoreRefusedSend: () => restoreRefusedSend() }));
vi.mock("@/app/store/agent-pane-state-store", () => ({ snapshot: () => null }));

import { createRefusalRows } from "./refusal-rows";

const refuse = () =>
    createRefusalRows({ blockId: "b1", model: { dispatchPane: vi.fn() } }).refused({
        text: "hello",
        attachments: undefined,
        why: "no controller for block b1",
        sentAt: Date.now(),
        before: null,
        stillShown: false,
    });

beforeEach(() => {
    vi.useFakeTimers();
    raiseFailure.mockClear();
    restoreRefusedSend.mockClear();
});
afterEach(() => vi.useRealTimers());

describe("a refused send", () => {
    it("says nothing of its own while the pane waits for the keyring, and gives the message back", async () => {
        waiting = true;
        refuse();
        await vi.advanceTimersByTimeAsync(2_000);
        expect(raiseFailure).not.toHaveBeenCalled();
        expect(restoreRefusedSend).toHaveBeenCalledOnce();
    });

    it("says why as before when it does not", async () => {
        waiting = false;
        refuse();
        await vi.advanceTimersByTimeAsync(2_000);
        expect(raiseFailure).toHaveBeenCalledOnce();
    });
});
