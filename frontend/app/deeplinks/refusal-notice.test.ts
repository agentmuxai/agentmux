// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const pushed = vi.hoisted(() => [] as Record<string, unknown>[]);
vi.mock("@/app/store/global", () => ({ pushNotification: (n: Record<string, unknown>) => void pushed.push(n) }));

import { showRefusal } from "./refusal-notice";

beforeEach(() => {
    pushed.length = 0;
});

describe("the notice for a refused click", () => {
    it("says what was refused, why, and what would work", () => {
        showRefusal(
            {
                outcome: "refused",
                label: "Kanban › Task",
                reason: { code: "on_another_computer", text: "That place is on laptop." },
                remedy: { text: "Open agentmux://kanban/task/12 on laptop.", link: "agentmux://kanban/task/12" },
            },
            "Kanban › Task #12"
        );
        expect(pushed).toHaveLength(1);
        expect(pushed[0]).toMatchObject({
            title: "Couldn't open Kanban › Task #12",
            message: "That place is on laptop. Open agentmux://kanban/task/12 on laptop.",
            type: "info",
        });
        expect(pushed[0].expiration).toEqual(expect.any(Number));
    });

    it("shows nothing for an open that went through, and a plain title with no label", () => {
        showRefusal({ outcome: "opened", label: "Help", blockId: "b1" }, "Help");
        showRefusal({ outcome: "reused", label: "Help", blockId: "b1" }, "Help");
        expect(pushed).toEqual([]);
        showRefusal({ outcome: "refused", label: "", reason: { code: "invalid_link", text: "That link isn't a place in AgentMux." } }, "");
        expect(pushed[0]).toMatchObject({ title: "Couldn't open the link", message: "That link isn't a place in AgentMux." });
    });
});
