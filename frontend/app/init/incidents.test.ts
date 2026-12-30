// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Recovery notices (SPEC_RECOVERY_NOTICES_AND_TOASTS_2026_10_16.md §4.2).

import { beforeEach, describe, expect, it, vi } from "vitest";

const pushed: NotificationType[] = [];
const removed: string[] = [];
const handlers = new Map<string, (p: unknown) => void>();
const api = {
    listIncidents: vi.fn(),
    acknowledgeIncident: vi.fn(async (_id: string) => true),
    listen: vi.fn(async (event: string, fn: (p: unknown) => void) => {
        handlers.set(event, fn);
        return () => {};
    }),
};

const muxHandlers = new Map<string, (p: unknown) => void>();
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (event: string, fn: (p: unknown) => void) => {
        muxHandlers.set(event, fn);
        return () => {};
    },
}));

vi.mock("@/store/global", () => ({
    getApi: () => api,
    pushNotification: (n: NotificationType) => pushed.push(n),
    removeNotificationById: (id: string) => removed.push(id),
}));

// vi.mock above is hoisted, so this import already sees the mock.
import { hasOpenIncident, incidentMessage, incidentNotification, incidentReport, recentIncidents, surfaceIncidents } from "./incidents";

const crash = {
    id: "1-a",
    at_ms: 1_000,
    kind: "renderer_crashed",
    what: "An AgentMux window crashed",
    cause: "GPU process crashed",
    did: ["Every agent kept running: agents don't run in the window."],
};

describe("recovery notices", () => {
    beforeEach(() => {
        pushed.length = 0;
        removed.length = 0;
    });

    it("say what happened, why, and what AgentMux saved, and stay until closed", () => {
        const n = incidentNotification(crash);
        expect(n.title).toBe("An AgentMux window crashed");
        expect(n.message).toBe("GPU process crashed Every agent kept running: agents don't run in the window.");
        expect(n.persistent).toBe(true);
        expect(n.expiration).toBeUndefined();
        expect(incidentMessage({ ...crash, cause: undefined, did: [], lost: ["An unsent message."] })).toBe("May be lost: An unsent message.");
    });

    it("closing one acknowledges it", () => {
        incidentNotification(crash).onClose?.();
        expect(api.acknowledgeIncident).toHaveBeenCalledWith("1-a");
    });

    it("shows what wasn't closed, oldest first, and follows other windows", async () => {
        const older = { ...crash, id: "0-z", what: "older" };
        const done = { ...crash, id: "2-b", acknowledged_at_ms: 5 };
        api.listIncidents.mockResolvedValue({ incidents: [done, crash, older] });
        await surfaceIncidents();
        expect(pushed.map((n) => n.id)).toEqual(["incident-0-z", "incident-1-a"]);
        // Closed in another window: closed here too.
        handlers.get("incident-acknowledged")?.({ id: "1-a" });
        expect(removed).toEqual(["incident-1-a"]);
        // Recorded while this window is open: shown now.
        handlers.get("incident-recorded")?.({ ...crash, id: "3-c", at_ms: 9_000 });
        expect(pushed.at(-1)?.id).toBe("incident-3-c");

        // Recorded by srv (a corrupt transcript zone): shown now too, and the same window's history has it.
        muxHandlers.get("incident:recorded")?.({ id: "4-d", at_ms: 9_500, kind: "transcript_damaged", what: "Saved history for agent 4775c42b is damaged", did: ["x"], lost: [] });
        expect(pushed.at(-1)?.id).toBe("incident-4-d");
        expect(pushed.at(-1)?.title).toBe("Saved history for agent 4775c42b is damaged");
        // srv closes one itself when a newer one replaces it: it comes again, acknowledged.
        const shown = pushed.length;
        muxHandlers.get("incident:recorded")?.({ id: "4-d", at_ms: 9_500, kind: "transcript_damaged", what: "Saved history for agent 4775c42b is damaged", did: ["x"], lost: [], acknowledged_at_ms: 9_600 });
        expect(removed.at(-1)).toBe("incident-4-d");
        expect(pushed.length).toBe(shown);

        // The status bar's history (§4.3): every one, closed or not, newest first.
        expect(recentIncidents().map((i) => i.id)).toEqual(["4-d", "3-c", "2-b", "1-a", "0-z"]);
        expect(recentIncidents().find((i) => i.id === "1-a")?.acknowledged_at_ms).toBeGreaterThan(0);
        expect(hasOpenIncident()).toBe(true);
        for (const id of ["0-z", "3-c"]) handlers.get("incident-acknowledged")?.({ id });
        expect(hasOpenIncident()).toBe(false);
    });

    it("shows a notice that happened again once, with its count, and closing it closes every record", async () => {
        vi.resetModules();
        const { surfaceIncidents } = await import("./incidents");
        const restart = { id: "r1", at_ms: Date.now() - 3_000, kind: "host_restarted", what: "AgentMux restarted its window after it stopped unexpectedly" };
        api.listIncidents.mockResolvedValue({ incidents: [{ ...restart, id: "r3", at_ms: restart.at_ms + 2_000 }, { ...restart, id: "r2", at_ms: restart.at_ms + 1_000 }, restart] });
        await surfaceIncidents();
        // The three records at start are one toast, drawn once (no "(2 times)" on the way to "(3 times)").
        expect(pushed.map((n) => n.id)).toEqual(["incident-r3"]);
        expect(removed).toEqual([]);
        expect(pushed.at(-1)?.title).toBe("AgentMux restarted its window after it stopped unexpectedly (3 times)");
        // A fourth one while the window is open joins the same toast.
        handlers.get("incident-recorded")?.({ ...restart, id: "r4", at_ms: restart.at_ms + 3_000 });
        expect(pushed.at(-1)?.id).toBe("incident-r4");
        expect(pushed.at(-1)?.title).toContain("(4 times)");
        // The same record arriving twice (the event and the list) is not a second time.
        handlers.get("incident-recorded")?.({ ...restart, id: "r4", at_ms: restart.at_ms + 3_000 });
        expect(pushed.at(-1)?.title).toContain("(4 times)");
        api.acknowledgeIncident.mockClear();
        pushed.at(-1)?.onClose?.();
        expect(api.acknowledgeIncident.mock.calls.map((c) => c[0] as string).sort()).toEqual(["r1", "r2", "r3", "r4"]);
        // Closed by the user here: acknowledging each record does not bring the toast back.
        const before = pushed.length;
        for (const id of ["r1", "r2", "r3", "r4"]) handlers.get("incident-acknowledged")?.({ id });
        expect(pushed.length).toBe(before);
        // A record of that notice recorded later starts a new count.
        handlers.get("incident-recorded")?.({ ...restart, id: "r4b", at_ms: restart.at_ms + 3_500 });
        expect(pushed.at(-1)?.title).toBe("AgentMux restarted its window after it stopped unexpectedly");
        handlers.get("incident-acknowledged")?.({ id: "r4b" });
    });

    it("keeps a notice open for the records that are not acknowledged when another window closes one", async () => {
        vi.resetModules();
        const { surfaceIncidents } = await import("./incidents");
        const restart = { id: "r1", at_ms: Date.now() - 3_000, kind: "host_restarted", what: "AgentMux restarted its window after it stopped unexpectedly" };
        api.listIncidents.mockResolvedValue({ incidents: [{ ...restart, id: "r2", at_ms: restart.at_ms + 1_000 }, { ...restart, id: "r3", at_ms: restart.at_ms + 2_000 }, restart] });
        await surfaceIncidents();
        removed.length = 0;
        pushed.length = 0;
        // One record closed in another window (a day-old one expiring there): the others stay on show, recounted.
        handlers.get("incident-acknowledged")?.({ id: "r2" });
        expect(removed).toEqual([]);
        expect(pushed.at(-1)?.id).toBe("incident-r3");
        expect(pushed.at(-1)?.title).toContain("(2 times)");
        // The newest one closed: the toast is keyed by the next newest, and the notice goes on.
        handlers.get("incident-acknowledged")?.({ id: "r3" });
        expect(removed).toEqual(["incident-r3"]);
        expect(pushed.at(-1)?.id).toBe("incident-r1");
        expect(pushed.at(-1)?.title).toBe("AgentMux restarted its window after it stopped unexpectedly");
        // The last one: the toast goes.
        handlers.get("incident-acknowledged")?.({ id: "r1" });
        expect(removed.at(-1)).toBe("incident-r1");
    });

    it("keeps records that differ in what was lost as separate notices", async () => {
        vi.resetModules();
        const { surfaceIncidents } = await import("./incidents");
        const one = { id: "s1", at_ms: Date.now() - 2_000, kind: "srv_restarted", what: "AgentMux's background service restarted", did: ["1 running agent was stopped with the service."], lost: ["Whatever it had under way in its current turn."] };
        const three = { ...one, id: "s2", at_ms: Date.now() - 1_000, did: ["3 running agents were stopped with the service."], lost: ["Whatever each had under way in its current turn."] };
        api.listIncidents.mockResolvedValue({ incidents: [three, one] });
        await surfaceIncidents();
        expect(pushed.map((n) => n.id)).toEqual(["incident-s1", "incident-s2"]);
        expect(pushed.every((n) => !String(n.title).includes("times"))).toBe(true);
    });

    it("closes a restart notice that is over a day old instead of showing it at the next start", async () => {
        vi.resetModules();
        const { surfaceIncidents, recentIncidents, hasOpenIncident } = await import("./incidents");
        api.acknowledgeIncident.mockClear();
        const day = 86_400_000;
        const old = { id: "o1", at_ms: Date.now() - day - 60_000, kind: "host_restarted", what: "AgentMux restarted its window after it stopped unexpectedly" };
        const gaveUp = { ...old, id: "o2", kind: "host_give_up", what: "AgentMux stopped: its window process kept crashing" };
        const fresh = { ...old, id: "o3", at_ms: Date.now() - 60_000, what: "AgentMux restarted its window after it stopped unexpectedly" };
        api.listIncidents.mockResolvedValue({ incidents: [fresh, gaveUp, old] });
        await surfaceIncidents();
        // The day-old restart is closed; the same age of a give-up (the app is not running) and the fresh restart stay.
        expect(api.acknowledgeIncident.mock.calls.map((c) => c[0])).toEqual(["o1"]);
        expect(pushed.map((n) => n.id)).toEqual(["incident-o2", "incident-o3"]);
        expect(recentIncidents().find((i) => i.id === "o1")?.acknowledged_at_ms).toBeGreaterThan(0);
        expect(hasOpenIncident()).toBe(true);
    });

    it("copy as a report with everything the record says", () => {
        const report = incidentReport({ ...crash, lost: ["An unsent message."], evidence: "host log, 2026-10-16T21:31:39Z" });
        expect(report).toBe(
            [
                "AgentMux incident 1-a (renderer_crashed)",
                "When: 1970-01-01T00:00:01.000Z",
                "What: An AgentMux window crashed",
                "Why: GPU process crashed",
                "Did: Every agent kept running: agents don't run in the window.",
                "May be lost: An unsent message.",
                "Evidence: host log, 2026-10-16T21:31:39Z",
            ].join("\n")
        );
    });
});
