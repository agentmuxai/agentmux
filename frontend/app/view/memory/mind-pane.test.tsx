// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { MEMORY_SECTIONS, MEMORY_VIEW } from "@/app/store/section-panes";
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

    it("keeps its tabs named as they were, so Memory is not read as the pane's name", () => {
        expect(MEMORY_SECTIONS.items.map((s) => s.label)).toEqual(["Global", "Personal", "Dreams", "History", "Metrics", "Skills"]);
    });
});
