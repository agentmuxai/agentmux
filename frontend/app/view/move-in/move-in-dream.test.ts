// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Unit tests for Move-In dreaming state tones, keys, icons, activity checks, and API calls. */

import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("./move-in-http", () => ({
    post: vi.fn(),
}));

import { post } from "./move-in-http";
import {
    dreamAction,
    dreamActive,
    dreamIcon,
    dreamStateKey,
    dreamTone,
    loadDreaming,
    loadDreamingStatus,
    startDreams,
    type DreamJob,
    type Dreaming,
} from "./move-in-dream";

const mockPost = vi.mocked(post);

describe("dreamTone", () => {
    it("returns 'ok' for applied and partly_applied states", () => {
        expect(dreamTone("applied")).toBe("ok");
        expect(dreamTone("partly_applied")).toBe("ok");
    });

    it("returns 'warn' for ready, queued, running, and checking states", () => {
        expect(dreamTone("ready")).toBe("warn");
        expect(dreamTone("queued")).toBe("warn");
        expect(dreamTone("running")).toBe("warn");
        expect(dreamTone("checking")).toBe("warn");
    });

    it("returns 'neutral' for all other states", () => {
        expect(dreamTone("refused")).toBe("neutral");
        expect(dreamTone("rejected")).toBe("neutral");
        expect(dreamTone("reverted")).toBe("neutral");
        expect(dreamTone("held")).toBe("neutral");
        expect(dreamTone("failed")).toBe("neutral");
        expect(dreamTone("unknown")).toBe("neutral");
    });
});

describe("dreamStateKey", () => {
    it("converts underscores to hyphens and prefixes with moveIn.dream.state.", () => {
        expect(dreamStateKey("partly_applied")).toBe("moveIn.dream.state.partly-applied");
        expect(dreamStateKey("running")).toBe("moveIn.dream.state.running");
        expect(dreamStateKey("ready")).toBe("moveIn.dream.state.ready");
    });
});

describe("dreamIcon", () => {
    it("returns circle-check for applied and partly_applied", () => {
        expect(dreamIcon("applied")).toBe("circle-check");
        expect(dreamIcon("partly_applied")).toBe("circle-check");
    });

    it("returns hourglass-half for ready", () => {
        expect(dreamIcon("ready")).toBe("hourglass-half");
    });

    it("returns clock for queued", () => {
        expect(dreamIcon("queued")).toBe("clock");
    });

    it("returns spinner for running and checking", () => {
        expect(dreamIcon("running")).toBe("spinner");
        expect(dreamIcon("checking")).toBe("spinner");
    });

    it("returns appropriate icons for negative/held states", () => {
        expect(dreamIcon("refused")).toBe("ban");
        expect(dreamIcon("rejected")).toBe("xmark");
        expect(dreamIcon("reverted")).toBe("rotate-left");
        expect(dreamIcon("held")).toBe("pause");
        expect(dreamIcon("failed")).toBe("triangle-exclamation");
    });

    it("returns undefined for unknown states", () => {
        expect(dreamIcon("unknown")).toBeUndefined();
        expect(dreamIcon("")).toBeUndefined();
    });
});

describe("dreamActive", () => {
    it("returns true only for queued, running, and checking states", () => {
        expect(dreamActive({ state: "queued" } as DreamJob)).toBe(true);
        expect(dreamActive({ state: "running" } as DreamJob)).toBe(true);
        expect(dreamActive({ state: "checking" } as DreamJob)).toBe(true);

        expect(dreamActive({ state: "ready" } as DreamJob)).toBe(false);
        expect(dreamActive({ state: "applied" } as DreamJob)).toBe(false);
        expect(dreamActive({ state: "refused" } as DreamJob)).toBe(false);
        expect(dreamActive({ state: "held" } as DreamJob)).toBe(false);
    });
});

describe("loadDreaming", () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });

    it("posts to /api/v1/move-in/dreams and returns dreaming payload or null", async () => {
        const mockDreaming: Dreaming = {
            version: 1,
            planId: "p1",
            updatedMs: 1000,
            route: { via: "srv", model: "claude", priced: true },
            jobs: [],
        };
        mockPost.mockResolvedValueOnce({ ok: true, dreaming: mockDreaming });

        const res = await loadDreaming("p1");
        expect(mockPost).toHaveBeenCalledWith("/api/v1/move-in/dreams", { planId: "p1" });
        expect(res).toEqual(mockDreaming);

        mockPost.mockResolvedValueOnce({ ok: true, dreaming: undefined });
        const emptyRes = await loadDreaming("p1");
        expect(emptyRes).toBeNull();
    });
});

describe("loadDreamingStatus", () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });

    it("posts to /api/v1/move-in/status and returns dreaming status or null", async () => {
        const mockDreaming: Dreaming = {
            version: 1,
            planId: "p2",
            updatedMs: 2000,
            route: { via: "srv", model: "claude", priced: false },
            jobs: [],
        };
        mockPost.mockResolvedValueOnce({ ok: true, dreaming: mockDreaming });

        const res = await loadDreamingStatus("p2");
        expect(mockPost).toHaveBeenCalledWith("/api/v1/move-in/status", { planId: "p2" });
        expect(res).toEqual(mockDreaming);

        mockPost.mockResolvedValueOnce({ ok: true, dreaming: null });
        const nullRes = await loadDreamingStatus("p2");
        expect(nullRes).toBeNull();

        mockPost.mockResolvedValueOnce({ ok: true });
        const undefRes = await loadDreamingStatus("p2");
        expect(undefRes).toBeNull();
    });
});

describe("startDreams", () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });

    it("posts to /api/v1/move-in/dream and returns started, skipped, and dreaming records with defaults", async () => {
        mockPost.mockResolvedValueOnce({
            ok: true,
            dreaming: { planId: "p3" } as Dreaming,
            started: [{ proposedId: "prop1", name: "Agent1", dreamId: "d1" }],
            skipped: [{ proposedId: "prop2", name: "Agent2", reason: "no memories" }],
        });

        const res = await startDreams("p3", "prop1");
        expect(mockPost).toHaveBeenCalledWith("/api/v1/move-in/dream", { planId: "p3", proposedId: "prop1" });
        expect(res).toEqual({
            dreaming: { planId: "p3" },
            started: [{ proposedId: "prop1", name: "Agent1", dreamId: "d1" }],
            skipped: [{ proposedId: "prop2", name: "Agent2", reason: "no memories" }],
        });

        // Fallbacks for missing started/skipped/dreaming
        mockPost.mockResolvedValueOnce({ ok: true });
        const fallbackRes = await startDreams("p3", "");
        expect(fallbackRes).toEqual({
            dreaming: null,
            started: [],
            skipped: [],
        });
    });
});

describe("dreamAction", () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });

    it("posts action to /api/v1/move-in/dream/action and returns dreaming record or null", async () => {
        mockPost.mockResolvedValueOnce({
            ok: true,
            dreaming: { planId: "p4" } as Dreaming,
        });

        const res = await dreamAction("p4", "prop1", "apply");
        expect(mockPost).toHaveBeenCalledWith("/api/v1/move-in/dream/action", {
            planId: "p4",
            proposedId: "prop1",
            action: "apply",
        });
        expect(res).toEqual({ planId: "p4" });

        mockPost.mockResolvedValueOnce({ ok: true });
        const nullRes = await dreamAction("p4", "prop1", "reject");
        expect(nullRes).toBeNull();
    });
});
