// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
import { DROP_AT } from "./status-bar-drop-at";
import { describe, expect, it } from "vitest";
import { DREAMS_ID, GPU_ID, NOTIFICATIONS_ID, slotDropAt, TOKEN_USAGE_ID } from "./status-bar-fit";

describe("slotDropAt", () => {
    it("keeps the notifications item while anything is unread, so its badge stays visible, and drops it at its tier otherwise", () => {
        expect(slotDropAt(NOTIFICATIONS_ID, 3, false, false, false, true)).toBeUndefined();
        expect(slotDropAt(NOTIFICATIONS_ID, 3, false, false, false, false)).toBe(3);
        expect(slotDropAt(TOKEN_USAGE_ID, 2, false, false, false, true)).toBe(2);
    });
    it("drops the agents item at its tier, and leaves a wait item at its own tier", () => {
        expect(slotDropAt("agentmux:summary-agents", 2)).toBe(2);
        expect(slotDropAt("agentmux:summary-asks", undefined)).toBeUndefined();
    });
    it("keeps the token count while AgentMux's own model calls fail, so its dot stays visible, and drops it at its tier otherwise", () => {
        expect(slotDropAt(TOKEN_USAGE_ID, 2, true)).toBeUndefined();
        expect(slotDropAt(TOKEN_USAGE_ID, 2, false)).toBe(2);
        expect(slotDropAt(TOKEN_USAGE_ID, 2)).toBe(2);
    });
    it("keeps the Graphics item while this window's page is busy, so its red colour stays visible, and drops it at its tier otherwise", () => {
        expect(slotDropAt(GPU_ID, 2, false, true)).toBeUndefined();
        expect(slotDropAt(GPU_ID, 2, false, false)).toBe(2);
        expect(slotDropAt(TOKEN_USAGE_ID, 2, false, false, true)).toBe(2);
    });
    it("keeps the dreams item while a retirement counts down, because the countdown has a veto, and drops it at its tier otherwise", () => {
        expect(slotDropAt(DREAMS_ID, 3, false, false, true)).toBeUndefined();
        expect(slotDropAt(DREAMS_ID, 3, false, false, false)).toBe(3);
        expect(slotDropAt(GPU_ID, 2, false, false, true)).toBe(2);
    });
    it("does not keep another slot for a failure", () => {
        expect(slotDropAt("agentmux:gpu", 2, true)).toBe(2);
    });
    it("leaves every other slot at its tier", () => {
        expect(slotDropAt("agentmux:gpu", 2)).toBe(2);
        expect(slotDropAt("agentmux:backend", undefined)).toBeUndefined();
    });
});

describe("the tiers of AgentMux's own items", () => {
    it("never hides the waiting LED: it shows only while the person is waited on, and a chime without it has nothing to find", () => {
        expect("waiting-led" in DROP_AT).toBe(false);
        expect(DROP_AT["waiting-led"]).toBeUndefined();
    });
});
