// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { MEMORY_SECTIONS, MEMORY_VIEW, memoryDreamsGroupOf } from "@/app/store/section-panes";
import { memoryPaneTab } from "./memory";

// The pane people read as "Mind" keeps its stored view id, "memory", so a saved layout and a link keep opening it.
describe("the Mind pane", () => {
    it("is called Mind, and keeps the view id memory", () => {
        expect(memoryPaneTab.label).toBe("Mind");
        expect(memoryPaneTab.view).toBe(MEMORY_VIEW);
        expect(MEMORY_VIEW).toBe("memory");
    });

    it("gives each tab an icon of its own, none of them the pane's or the Agent pane's", () => {
        const icons = MEMORY_SECTIONS.items.map((s) => s.icon);
        expect(new Set(icons).size).toBe(icons.length);
        expect(icons).not.toContain(memoryPaneTab.icon);
        expect(icons).not.toContain("wand-magic-sparkles");
    });

    it("lists its tabs in order: Workspace instructions, Agent memory, Skills, Dreams, Pollination and Conversation history", () => {
        expect(MEMORY_SECTIONS.items.map((s) => s.label)).toEqual([
            "Workspace instructions",
            "Agent memory",
            "Skills",
            "Dreams",
            "Pollination",
            "Conversation history",
        ]);
        expect(MEMORY_SECTIONS.default).toBe("global");
        expect(MEMORY_SECTIONS.items[0]).toMatchObject({ id: "global", icon: "globe" });
        expect(MEMORY_SECTIONS.items[2]).toMatchObject({ id: "skills", icon: "bolt" });
    });

    it("keeps the old section ids as redirects to Dreams and its groups", () => {
        expect(MEMORY_SECTIONS.redirects).toEqual({ history: "dreams", metrics: "dreams" });
        expect(memoryDreamsGroupOf("history")).toBe("history");
        expect(memoryDreamsGroupOf("metrics")).toBe("metrics");
        expect(memoryDreamsGroupOf("dreams")).toBeNull();
    });
});
