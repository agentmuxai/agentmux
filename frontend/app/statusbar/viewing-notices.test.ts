// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A notice when a device first watches in this window's session and when it first drives; who was already there when
// the window loaded is not announced, and nothing is announced twice.

import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/global", () => ({ pushNotification: () => {} }));

import { createViewingNotices } from "./viewing-notices";
import type { Viewer } from "./viewing-state";

const viewer = (device_id: string, device_name: string, driving: string[] = [], watching: string[] = []): Viewer => ({
    device_id,
    device_name,
    device_kind: "computer",
    since_ms: 1,
    driving: driving.length > 0,
    agents: [...watching.map((agent) => ({ agent, since_ms: 1, driving: false })), ...driving.map((agent) => ({ agent, since_ms: 1, driving: true }))],
});

describe("createViewingNotices", () => {
    it("says nothing before the first load or about who was already there, then once per first watch and first drive", () => {
        const notify = vi.fn();
        const notices = createViewingNotices(notify);
        notices(null);
        notices([viewer("c1", "Studio Mac", ["loap"])]);
        expect(notify).not.toHaveBeenCalled();

        notices([viewer("c1", "Studio Mac", ["loap"]), viewer("p1", "Pixel 9", [], ["korp"])]);
        expect(notify).toHaveBeenCalledTimes(1);
        expect(notify.mock.calls[0][0]).toMatchObject({
            title: "Pixel 9 is watching agents here",
            message: expect.stringContaining("Pixel 9 is watching korp."),
            type: "info",
        });

        notices([viewer("c1", "Studio Mac", ["loap"]), viewer("p1", "Pixel 9", ["korp"])]);
        expect(notify).toHaveBeenCalledTimes(2);
        expect(notify.mock.calls[1][0]).toMatchObject({
            title: "Pixel 9 is driving an agent here",
            message: expect.stringContaining("Pixel 9 sent a message to korp."),
            type: "warning",
        });

        notices([viewer("p1", "Pixel 9", ["korp"])]);
        notices([]);
        notices([viewer("p1", "Pixel 9", ["korp"])]);
        expect(notify).toHaveBeenCalledTimes(2);
    });
});
