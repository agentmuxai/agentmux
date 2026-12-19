// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const history = vi.hoisted(() => ({ recordNotification: vi.fn(), markNotificationRead: vi.fn() }));

vi.mock("@/app/notification/notification-history", () => history);

import { flashErrors, pushFlashError, removeFlashError } from "./flash-notifications";

describe("flash errors in the history", () => {
    beforeEach(() => {
        for (const f of [...flashErrors()]) removeFlashError(f.id);
        history.recordNotification.mockClear();
        history.markNotificationRead.mockClear();
    });

    it("records a flash error as a history row under its own id", () => {
        pushFlashError({ icon: "i", title: "Nope", message: "it failed", expiration: 1 } as FlashErrorType);
        const ferr = flashErrors()[0];
        expect(ferr.id).toBeTruthy();
        expect(history.recordNotification).toHaveBeenCalledWith(expect.objectContaining({ id: ferr.id, type: "error" }));
    });

    it("marks the row read when the flash error leaves the screen", () => {
        pushFlashError({ icon: "i", title: "Nope", message: "it failed", expiration: 1 } as FlashErrorType);
        const ferr = flashErrors()[0];
        removeFlashError(ferr.id);
        expect(flashErrors()).toEqual([]);
        expect(history.markNotificationRead).toHaveBeenCalledWith(ferr);
    });

    it("does not mark anything read for an error that is not there", () => {
        removeFlashError("missing");
        expect(history.markNotificationRead).not.toHaveBeenCalled();
    });
});
