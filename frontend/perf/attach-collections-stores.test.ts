// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { readCollections } from "./attach-collections";

describe("the stores that say how big they are", () => {
    it("the transcript store and the block atom cache are registered once they are loaded, with counts only", async () => {
        await import("@/app/store/agent-document-store");
        await import("@/app/store/block-atom-cache");
        const out = readCollections();
        const names = out.map((c) => c.name);
        expect(names).toContain("agent_documents");
        expect(names).toContain("block_atom_cache");
        for (const c of out) {
            expect(Object.keys(c).sort()).toEqual(["items", "largest_owner_items", "name", "owners"]);
            expect(Number.isInteger(c.items)).toBe(true);
        }
    });
});
