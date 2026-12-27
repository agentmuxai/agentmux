// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";
import {
    MemoryHistoryModel,
    orderVersionsOldestFirst,
    sourceLabel,
    sourceWarning,
    type MemoryHistorySource,
    type MemoryVersionMeta,
} from "./memory-history-model";

function createMockSource(
    versions: MemoryVersionMeta[] = [],
    initialContent = "live memory text",
): MemoryHistorySource & {
    versionsList: MemoryVersionMeta[];
    content: string;
    diffCalls: Array<[string, string]>;
    revertCalls: string[];
} {
    const diffCalls: Array<[string, string]> = [];
    const revertCalls: string[] = [];

    return {
        versionsList: versions,
        content: initialContent,
        diffCalls,
        revertCalls,
        async listVersions() {
            return this.versionsList;
        },
        async diff(from: string, to: string) {
            diffCalls.push([from, to]);
            return `--- ${from}\n+++ ${to}\n@@ -1 +1 @@\n-old\n+new`;
        },
        async revert(versionId: string) {
            revertCalls.push(versionId);
            this.versionsList = [
                {
                    id: `rev-${Date.now()}`,
                    content_hash: `hash-${versionId}`,
                    source: "revert",
                    source_detail: JSON.stringify({ reverted_to: versionId }),
                    created_at: Date.now(),
                },
                ...this.versionsList,
            ];
        },
        async readContent() {
            return this.content;
        },
    };
}

describe("orderVersionsOldestFirst", () => {
    // versions list is newest-first: index 0 is newest, index 2 is oldest
    const versions = [{ id: "v3" }, { id: "v2" }, { id: "v1" }];

    it("orders oldest first when given in either order", () => {
        // v1 (index 2) is older than v3 (index 0)
        expect(orderVersionsOldestFirst("v1", "v3", versions)).toEqual(["v1", "v3"]);
        expect(orderVersionsOldestFirst("v3", "v1", versions)).toEqual(["v1", "v3"]);

        // v2 (index 1) vs v1 (index 2)
        expect(orderVersionsOldestFirst("v1", "v2", versions)).toEqual(["v1", "v2"]);
        expect(orderVersionsOldestFirst("v2", "v1", versions)).toEqual(["v1", "v2"]);
    });

    it("returns [idA, idB] unchanged when either version id is unknown", () => {
        expect(orderVersionsOldestFirst("v1", "unknown", versions)).toEqual(["v1", "unknown"]);
        expect(orderVersionsOldestFirst("unknown", "v1", versions)).toEqual(["unknown", "v1"]);
        expect(orderVersionsOldestFirst("unknown-a", "unknown-b", versions)).toEqual(["unknown-a", "unknown-b"]);
    });

    it("handles identical ids without error", () => {
        expect(orderVersionsOldestFirst("v2", "v2", versions)).toEqual(["v2", "v2"]);
    });
});

describe("sourceLabel", () => {
    it("returns human-readable names for standard sources and falls back to raw source", () => {
        expect(sourceLabel("human")).toBe("Human");
        expect(sourceLabel("agent_inferred")).toBe("Agent");
        expect(sourceLabel("jekt")).toBe("Jekt");
        expect(sourceLabel("external_fs_write")).toBe("Detected outside AgentMux");
        expect(sourceLabel("revert")).toBe("Revert");
        expect(sourceLabel("unknown_custom")).toBe("unknown_custom");
    });
});

describe("sourceWarning", () => {
    it("formats jekt warnings with TIER and TRUST from source_detail JSON", () => {
        // Both TIER and TRUST
        expect(
            sourceWarning({
                source: "jekt",
                source_detail: JSON.stringify({ TIER: "coord", TRUST: "network-claimed" }),
            }),
        ).toBe("written in response to a jekt — TIER=coord, TRUST=network-claimed");

        // Only TIER
        expect(
            sourceWarning({
                source: "jekt",
                source_detail: JSON.stringify({ TIER: "user" }),
            }),
        ).toBe("written in response to a jekt — TIER=user");

        // Only TRUST
        expect(
            sourceWarning({
                source: "jekt",
                source_detail: JSON.stringify({ TRUST: "host-verified" }),
            }),
        ).toBe("written in response to a jekt — TRUST=host-verified");

        // Empty JSON or missing fields
        expect(
            sourceWarning({
                source: "jekt",
                source_detail: "{}",
            }),
        ).toBe("written in response to a jekt");

        // Invalid JSON falls through gracefully
        expect(
            sourceWarning({
                source: "jekt",
                source_detail: "invalid-json",
            }),
        ).toBe("written in response to a jekt");

        // Non-string values are ignored
        expect(
            sourceWarning({
                source: "jekt",
                source_detail: JSON.stringify({ TIER: 123, TRUST: true }),
            }),
        ).toBe("written in response to a jekt");
    });

    it("formats external_fs_write warnings with detected_via detail", () => {
        expect(
            sourceWarning({
                source: "external_fs_write",
                source_detail: JSON.stringify({ detected_via: "watchdog" }),
            }),
        ).toBe("detected outside AgentMux's write path — provenance unknown (watchdog)");

        expect(
            sourceWarning({
                source: "external_fs_write",
                source_detail: "{}",
            }),
        ).toBe("detected outside AgentMux's write path — provenance unknown");

        expect(
            sourceWarning({
                source: "external_fs_write",
                source_detail: "broken{json",
            }),
        ).toBe("detected outside AgentMux's write path — provenance unknown");

        expect(
            sourceWarning({
                source: "external_fs_write",
                source_detail: JSON.stringify({ detected_via: 42 }),
            }),
        ).toBe("detected outside AgentMux's write path — provenance unknown");
    });

    it("returns null for other sources", () => {
        expect(sourceWarning({ source: "human", source_detail: "" })).toBeNull();
        expect(sourceWarning({ source: "agent_inferred", source_detail: "" })).toBeNull();
        expect(sourceWarning({ source: "revert", source_detail: "" })).toBeNull();
        expect(sourceWarning({ source: "other", source_detail: "" })).toBeNull();
    });
});

describe("MemoryHistoryModel", () => {
    const SAMPLE_VERSIONS: MemoryVersionMeta[] = [
        { id: "v3", content_hash: "h3", source: "human", source_detail: "", created_at: 3000 },
        { id: "v2", content_hash: "h2", source: "agent_inferred", source_detail: "", created_at: 2000 },
        { id: "v1", content_hash: "h1", source: "human", source_detail: "", created_at: 1000 },
    ];

    it("loads versions and content on construction, with index 0 representing current version", async () => {
        let resolveContent!: (c: string) => void;
        const source = createMockSource(SAMPLE_VERSIONS, "current text");
        source.readContent = vi.fn().mockImplementation(
            () => new Promise<string>((res) => { resolveContent = res; }),
        );

        const model = new MemoryHistoryModel(source);

        // Initial loading state: synchronously true before readContent resolves
        expect(model.contentLoadingAtom()).toBe(true);
        expect(model.contentAtom()).toBeNull();

        resolveContent("current text");
        await Promise.resolve();
        await Promise.resolve();

        expect(model.loadingAtom()).toBe(false);
        expect(model.contentLoadingAtom()).toBe(false);
        expect(model.errorAtom()).toBeNull();
        expect(model.contentErrorAtom()).toBeNull();

        const versions = model.versionsAtom();
        expect(versions).toHaveLength(3);
        // Order is newest first: index 0 is the current/latest version
        expect(versions[0].id).toBe("v3");
        expect(versions[2].id).toBe("v1");
        expect(model.contentAtom()).toBe("current text");
    });

    it("handles empty history and single-version history correctly", async () => {
        // Empty history
        const emptySource = createMockSource([], "");
        const emptyModel = new MemoryHistoryModel(emptySource);
        await Promise.resolve();
        expect(emptyModel.versionsAtom()).toEqual([]);

        // One version
        const singleSource = createMockSource([SAMPLE_VERSIONS[0]], "first version");
        const singleModel = new MemoryHistoryModel(singleSource);
        await Promise.resolve();
        expect(singleModel.versionsAtom()).toHaveLength(1);
        expect(singleModel.versionsAtom()[0].id).toBe("v3");
    });

    it("handles source without readContent capability", async () => {
        const source = createMockSource(SAMPLE_VERSIONS);
        delete (source as any).readContent;

        const model = new MemoryHistoryModel(source);
        expect(model.contentLoadingAtom()).toBe(false);
        expect(model.contentAtom()).toBeNull();

        const loaded = await model.loadContent();
        expect(loaded).toBe(false);
        expect(model.contentErrorAtom()).toBeNull();
    });

    it("handles errors in loadHistory and loadContent", async () => {
        const source = createMockSource();
        source.listVersions = vi.fn().mockRejectedValue(new Error("network error"));
        source.readContent = vi.fn().mockRejectedValue(new Error("disk error"));

        const model = new MemoryHistoryModel(source);
        await Promise.resolve();
        await Promise.resolve();

        expect(model.errorAtom()).toBe("Failed to load history: network error");
        expect(model.contentErrorAtom()).toBe("Failed to load content: disk error");
        expect(model.loadingAtom()).toBe(false);
        expect(model.contentLoadingAtom()).toBe(false);
    });

    it("ignores stale responses in loadHistory and loadContent", async () => {
        let resolveFirstHistory!: (v: MemoryVersionMeta[]) => void;
        let resolveSecondHistory!: (v: MemoryVersionMeta[]) => void;
        let resolveFirstContent!: (c: string) => void;
        let resolveSecondContent!: (c: string) => void;

        const source = createMockSource();
        let historyCall = 0;
        source.listVersions = vi.fn().mockImplementation(() => {
            historyCall++;
            if (historyCall === 1) {
                return new Promise<MemoryVersionMeta[]>((res) => { resolveFirstHistory = res; });
            }
            return new Promise<MemoryVersionMeta[]>((res) => { resolveSecondHistory = res; });
        });

        let contentCall = 0;
        source.readContent = vi.fn().mockImplementation(() => {
            contentCall++;
            if (contentCall === 1) {
                return new Promise<string>((res) => { resolveFirstContent = res; });
            }
            return new Promise<string>((res) => { resolveSecondContent = res; });
        });

        const model = new MemoryHistoryModel(source);
        expect(model.loadingAtom()).toBe(true);

        // Start a second history and content request while first is in flight
        const h2 = model.loadHistory();
        const c2 = model.loadContent();

        // Resolve second (newer) requests first
        resolveSecondHistory([SAMPLE_VERSIONS[0]]);
        resolveSecondContent("new text");
        await h2;
        const c2Applied = await c2;

        expect(c2Applied).toBe(true);
        expect(model.versionsAtom()).toEqual([SAMPLE_VERSIONS[0]]);
        expect(model.contentAtom()).toBe("new text");

        // Now resolve first (stale) requests: should be ignored and return false
        resolveFirstHistory(SAMPLE_VERSIONS);
        resolveFirstContent("stale text");
        await Promise.resolve();
        await Promise.resolve();
        await Promise.resolve();

        expect(model.versionsAtom()).toEqual([SAMPLE_VERSIONS[0]]);
        expect(model.contentAtom()).toBe("new text");
    });

    it("toggleDiffSelection: selects up to two, orders oldest first, and triggers computeDiff", async () => {
        const source = createMockSource(SAMPLE_VERSIONS);
        const model = new MemoryHistoryModel(source);
        await Promise.resolve();

        // Select first version
        model.toggleDiffSelection("v3");
        expect(model.diffSelectionAtom()).toEqual(["v3"]);
        expect(model.diffTextAtom()).toBeNull();
        expect(source.diffCalls).toHaveLength(0);

        // Select second version: clicked v1 after v3.
        // v1 (index 2) is older than v3 (index 0), so diff is computed from v1 -> v3
        model.toggleDiffSelection("v1");
        expect(model.diffSelectionAtom()).toEqual(["v3", "v1"]);
        expect(model.diffLoadingAtom()).toBe(true);

        await Promise.resolve();
        expect(model.diffLoadingAtom()).toBe(false);
        expect(source.diffCalls).toEqual([["v1", "v3"]]);
        expect(model.diffTextAtom()).toContain("--- v1\n+++ v3");

        // Deselecting v3 leaves [v1] and clears diff
        model.toggleDiffSelection("v3");
        expect(model.diffSelectionAtom()).toEqual(["v1"]);
        expect(model.diffTextAtom()).toBeNull();

        // Re-selecting v2 computes diff between v1 and v2 (v1 is older than v2)
        model.toggleDiffSelection("v2");
        await Promise.resolve();
        expect(source.diffCalls[1]).toEqual(["v1", "v2"]);

        // Selecting a 3rd version clears down to just the 3rd one and clears diff
        model.toggleDiffSelection("v3");
        expect(model.diffSelectionAtom()).toEqual(["v3"]);
        expect(model.diffTextAtom()).toBeNull();
    });

    it("clearDiffSelection resets selection and diff text", async () => {
        const source = createMockSource(SAMPLE_VERSIONS);
        const model = new MemoryHistoryModel(source);
        await Promise.resolve();

        model.toggleDiffSelection("v1");
        model.toggleDiffSelection("v2");
        await Promise.resolve();
        expect(model.diffTextAtom()).not.toBeNull();

        model.clearDiffSelection();
        expect(model.diffSelectionAtom()).toEqual([]);
        expect(model.diffTextAtom()).toBeNull();
    });

    it("ignores stale diff responses when selection changes while diff is in flight", async () => {
        let resolveDiff!: (d: string) => void;
        const source = createMockSource(SAMPLE_VERSIONS);
        source.diff = vi.fn().mockImplementation(
            () => new Promise<string>((res) => { resolveDiff = res; }),
        );

        const model = new MemoryHistoryModel(source);
        await Promise.resolve();

        model.toggleDiffSelection("v1");
        model.toggleDiffSelection("v2"); // in flight

        // Before diff resolves, user clears or changes selection
        model.clearDiffSelection();

        // Stale diff resolves
        resolveDiff("stale diff");
        await Promise.resolve();
        await Promise.resolve();
        await Promise.resolve();

        expect(model.diffTextAtom()).toBeNull();
    });

    it("handles error in computeDiff", async () => {
        const source = createMockSource(SAMPLE_VERSIONS);
        source.diff = vi.fn().mockRejectedValue(new Error("diff server down"));

        const model = new MemoryHistoryModel(source);
        await Promise.resolve();

        model.toggleDiffSelection("v1");
        model.toggleDiffSelection("v2");
        await Promise.resolve();

        expect(model.errorAtom()).toBe("Failed to load diff: diff server down");
        expect(model.diffLoadingAtom()).toBe(false);
        expect(model.diffTextAtom()).toBeNull();
    });

    it("revertTo restores version as a new version, refreshes history and content, and fires onReverted", async () => {
        const source = createMockSource(SAMPLE_VERSIONS, "initial content");
        const model = new MemoryHistoryModel(source);
        await Promise.resolve();

        const onReverted = vi.fn();
        model.onReverted = onReverted;

        let inFlightReverting = false;
        // Change live content after revert
        source.revert = vi.fn().mockImplementation(async (versionId: string) => {
            inFlightReverting = model.revertingAtom();
            source.content = `reverted to ${versionId}`;
            source.versionsList = [
                { id: "v4", content_hash: "h4", source: "revert", source_detail: "", created_at: 4000 },
                ...source.versionsList,
            ];
        });

        await model.revertTo("v1");

        expect(inFlightReverting).toBe(true);
        expect(model.revertingAtom()).toBe(false);
        expect(source.revert).toHaveBeenCalledWith("v1");
        expect(model.versionsAtom()[0].id).toBe("v4");
        expect(model.contentAtom()).toBe("reverted to v1");
        expect(onReverted).toHaveBeenCalledWith("reverted to v1");
        expect(model.diffSelectionAtom()).toEqual([]);

        // When readContent returns null, onReverted receives empty string ""
        source.readContent = vi.fn().mockResolvedValue(null as any);
        onReverted.mockClear();
        await model.revertTo("v1");
        expect(onReverted).toHaveBeenCalledWith("");
    });

    it("revertTo sets error when source.revert fails", async () => {
        const source = createMockSource(SAMPLE_VERSIONS);
        source.revert = vi.fn().mockRejectedValue(new Error("permission denied"));

        const model = new MemoryHistoryModel(source);
        await Promise.resolve();

        await model.revertTo("v1");

        expect(model.errorAtom()).toBe("Revert failed: permission denied");
        expect(model.revertingAtom()).toBe(false);
    });

    it("revertTo does not fire onReverted if content refresh fails", async () => {
        const source = createMockSource(SAMPLE_VERSIONS);
        source.revert = vi.fn().mockResolvedValue(undefined);
        const onReverted = vi.fn();

        const model = new MemoryHistoryModel(source);
        await Promise.resolve();
        model.onReverted = onReverted;

        // Content read fails during revert refresh
        source.readContent = vi.fn().mockRejectedValue(new Error("failed read"));

        await model.revertTo("v1");

        expect(onReverted).not.toHaveBeenCalled();
        expect(model.contentErrorAtom()).toBe("Failed to load content: failed read");
    });

    it("two versions picked, their diff still loading, then a third picked and a fourth: the first diff's late answer doesn't show", async () => {
        let resolveDiff1!: (d: string) => void;
        let resolveDiff2!: (d: string) => void;
        const source = createMockSource([
            { id: "v4", content_hash: "h4", source: "human", source_detail: "", created_at: 4000 },
            { id: "v3", content_hash: "h3", source: "human", source_detail: "", created_at: 3000 },
            { id: "v2", content_hash: "h2", source: "human", source_detail: "", created_at: 2000 },
            { id: "v1", content_hash: "h1", source: "human", source_detail: "", created_at: 1000 },
        ]);

        let diffCall = 0;
        source.diff = vi.fn().mockImplementation(() => {
            diffCall++;
            if (diffCall === 1) {
                return new Promise<string>((res) => { resolveDiff1 = res; });
            }
            return new Promise<string>((res) => { resolveDiff2 = res; });
        });

        const model = new MemoryHistoryModel(source);
        await Promise.resolve();

        // Pick v1 and v2 (diff 1 starts)
        model.toggleDiffSelection("v1");
        model.toggleDiffSelection("v2");
        expect(model.diffLoadingAtom()).toBe(true);

        // While diff 1 is still loading, pick v3 (resets to [v3]) and pick v4 (starts diff 2)
        model.toggleDiffSelection("v3");
        model.toggleDiffSelection("v4");
        expect(model.diffSelectionAtom()).toEqual(["v3", "v4"]);

        // Resolve diff 2 (newer)
        resolveDiff2("diff v3-v4");
        await Promise.resolve();
        await Promise.resolve();
        expect(model.diffTextAtom()).toBe("diff v3-v4");

        // Late answer for diff 1 arrives
        resolveDiff1("diff v1-v2");
        await Promise.resolve();
        await Promise.resolve();

        // Must still show diff 2, NOT diff 1
        expect(model.diffTextAtom()).toBe("diff v3-v4");
    });

    it("revertTo empties a selection made before it", async () => {
        const source = createMockSource(SAMPLE_VERSIONS);
        const model = new MemoryHistoryModel(source);
        await Promise.resolve();

        // Make a diff selection first
        model.toggleDiffSelection("v1");
        model.toggleDiffSelection("v2");
        expect(model.diffSelectionAtom()).toEqual(["v1", "v2"]);

        // Call revertTo
        await model.revertTo("v1");

        // Selection must be cleared
        expect(model.diffSelectionAtom()).toEqual([]);
        expect(model.diffTextAtom()).toBeNull();
    });

    it("an older loadHistory that fails after a newer one succeeded shows no error", async () => {
        let rejectOldHistory!: (e: Error) => void;
        let resolveNewHistory!: (v: MemoryVersionMeta[]) => void;

        const source = createMockSource();
        let historyCall = 0;
        source.listVersions = vi.fn().mockImplementation(() => {
            historyCall++;
            if (historyCall === 1) {
                return new Promise<MemoryVersionMeta[]>((_, rej) => { rejectOldHistory = rej; });
            }
            return new Promise<MemoryVersionMeta[]>((res) => { resolveNewHistory = res; });
        });

        const model = new MemoryHistoryModel(source); // starts call 1

        // Start call 2
        const h2 = model.loadHistory();

        // Resolve call 2 successfully
        resolveNewHistory([SAMPLE_VERSIONS[0]]);
        await h2;
        expect(model.versionsAtom()).toEqual([SAMPLE_VERSIONS[0]]);
        expect(model.errorAtom()).toBeNull();

        // Now call 1 rejects late
        rejectOldHistory(new Error("old network failure"));
        await Promise.resolve();
        await Promise.resolve();

        // Must NOT show error from stale request
        expect(model.errorAtom()).toBeNull();
        expect(model.versionsAtom()).toEqual([SAMPLE_VERSIONS[0]]);
    });
});
