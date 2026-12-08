// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { isMuxBusConnecting, isMuxBusSessionOk, muxbusNeedsSignInAgain } from "./muxbus-session";

describe("muxbus session state", () => {
    it("a dead sign-in is not ok even while its token lasts", () => {
        const dead = { connected: true, valid: true, needsReauth: true };
        expect(isMuxBusSessionOk(dead)).toBe(false);
        expect(muxbusNeedsSignInAgain(dead)).toBe(true);
    });

    it("a live, unexpired sign-in is ok", () => {
        const live = { connected: true, valid: true, needsReauth: false };
        expect(isMuxBusSessionOk(live)).toBe(true);
        expect(muxbusNeedsSignInAgain(live)).toBe(false);
    });

    it("expired, signed-out and unknown are not ok and not dead", () => {
        for (const s of [
            { connected: true, valid: false, needsReauth: false },
            { connected: false, valid: false },
            null,
        ]) {
            expect(isMuxBusSessionOk(s)).toBe(false);
            expect(muxbusNeedsSignInAgain(s)).toBe(false);
        }
    });
});

describe("muxbus session on its way up", () => {
    it("is connecting while a sign-in runs, while srv says reconnecting, and while a good sign-in has no link yet", () => {
        expect(isMuxBusConnecting({ connected: false, valid: false }, true)).toBe(true);
        expect(isMuxBusConnecting({ connected: true, valid: true }, false, "reconnecting")).toBe(true);
        expect(isMuxBusConnecting({ connected: false, valid: true, needsReauth: false }, false)).toBe(true);
    });

    it("is not connecting when connected, signed out, unknown, or only a new sign-in helps", () => {
        expect(isMuxBusConnecting({ connected: true, valid: true }, false, "connected")).toBe(false);
        expect(isMuxBusConnecting({ connected: false, valid: false }, false, "signed_out")).toBe(false);
        expect(isMuxBusConnecting(null, false)).toBe(false);
        // A sign-in the cloud left behind is not a connection under way, until the person signs in again.
        expect(isMuxBusConnecting({ connected: false, valid: true, needsReauth: true }, false, "reconnecting")).toBe(false);
        expect(isMuxBusConnecting({ connected: false, valid: true, needsReauth: true }, true)).toBe(true);
    });
});
