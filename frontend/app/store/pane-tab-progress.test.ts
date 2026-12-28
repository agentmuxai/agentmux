// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { createEffect, createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    metaSignal: null as null | [() => Record<string, unknown> | undefined, (m: Record<string, unknown> | undefined) => void],
    status: { is_agent_pane: true, turn_active: false } as { is_agent_pane?: boolean; turn_active?: boolean },
    listeners: [] as Array<{ scope: string; cb: (data: Record<string, unknown>) => void; unsub: ReturnType<typeof vi.fn> }>,
    getStatus: vi.fn(),
    rowSignal: null as null | [() => string | undefined, (state: string | undefined) => void],
}));

vi.mock("./agent-runtime-live", () => ({
    sharedAgentRuntime: () => ({
        rowOfBlock: () => {
            const state = h.rowSignal?.[0]();
            return state ? { state } : undefined;
        },
    }),
}));

vi.mock("@/app/store/global", () => ({
    MOS: {
        getMuxObjectAtom: () => () => ({ meta: h.metaSignal?.[0]() }),
        makeORef: (type: string, id: string) => `${type}:${id}`,
    },
}));
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (_event: string, cb: (data: Record<string, unknown>) => void, scope: string) => {
        const unsub = vi.fn();
        h.listeners.push({ scope, cb, unsub });
        return unsub;
    },
}));
vi.mock("@/app/store/mps-events", () => ({ WpsEvent: { ControllerStatus: "controllerstatus" } }));
vi.mock("@/app/store/services", () => ({ BlockService: { GetControllerStatus: (...a: unknown[]) => h.getStatus(...a) } }));

import { META_AWAITING_CONFIRM } from "./agent-status";
import { openProgressSubscriptions, progressOf, usePaneTabProgress } from "./pane-tab-progress";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "../../..");
type Row = {
    name: string;
    controller_type: string;
    turn_active: boolean;
    awaiting_user: boolean;
    failure: { code: string; resets_at_ms: number | null } | null;
    now_ms: number;
    expected: string;
};
const fixture: { rows: Row[] } = JSON.parse(readFileSync(join(ROOT, "test/fixtures/agent-state-decide.json"), "utf8"));

/** The controller types srv reports `is_agent_pane` for. */
const AGENT_CONTROLLERS = new Set(["persistent", "subprocess", "acp", "msp", "app-server"]);
const SHOWN = new Set(["working", "waiting", "signed_out"]);

function metaOf(row: Row): Record<string, unknown> {
    const meta: Record<string, unknown> = {};
    if (row.awaiting_user) meta["term:awaiting_user"] = true;
    if (row.failure) {
        meta["agent:last_failure"] = {
            code: row.failure.code,
            ...(row.failure.resets_at_ms != null ? { resetsAtMs: row.failure.resets_at_ms } : {}),
        };
    }
    return meta;
}

describe("the pill's progress follows srv's decide() rows", () => {
    it("has the shared rows", () => {
        expect(fixture.rows.length).toBeGreaterThanOrEqual(20);
    });

    for (const row of fixture.rows) {
        it(row.name, () => {
            const got = progressOf({
                isAgentPane: AGENT_CONTROLLERS.has(row.controller_type),
                turnActive: row.turn_active,
                meta: metaOf(row),
                now: row.now_ms,
            });
            // A pill shows working, waiting and signed out; every other state (out of quota too) shows nothing.
            expect(got?.state ?? null).toBe(SHOWN.has(row.expected) ? row.expected : null);
        });
    }
});

describe("a sensitive message waiting for confirmation", () => {
    it("shows Waiting for you on the pill while the agent is idle", () => {
        const base = { isAgentPane: true, turnActive: false, now: 1 };
        expect(progressOf({ ...base, meta: { [META_AWAITING_CONFIRM]: true } })?.state).toBe("waiting");
        expect(progressOf({ ...base, meta: {} })).toBeNull();
    });
});

describe("the pill's words", () => {
    const now = new Date(2026, 9, 25, 12, 0).getTime();
    it("says each state in the Swarm chip's words", () => {
        const base = { isAgentPane: true, now };
        expect(progressOf({ ...base, turnActive: true, meta: {} })?.text).toBe("Working");
        expect(progressOf({ ...base, turnActive: true, meta: { "term:awaiting_user": true } })?.text).toBe("Waiting for you");
        expect(progressOf({ ...base, turnActive: false, meta: { "agent:last_failure": { code: "auth" } } })?.text).toBe("Signed out");
    });

    it("shows no line for an out-of-quota agent, with or without a reset", () => {
        const base = { isAgentPane: true, now, turnActive: false };
        expect(
            progressOf({ ...base, meta: { "agent:last_failure": { code: "usage_limit", resetsAtMs: now + 3 * 3600_000 } } })
        ).toBeNull();
        expect(progressOf({ ...base, meta: { "agent:last_failure": { code: "usage_limit" } } })).toBeNull();
    });
});

describe("an agent srv says is signed out, with nothing stored on its block", () => {
    const base = { isAgentPane: true, turnActive: false, meta: {}, now: 1 };

    it("is signed out on the pill", () => {
        expect(progressOf({ ...base, runtimeState: "signed_out" })?.state).toBe("signed_out");
        expect(progressOf({ ...base, runtimeState: "idle" })).toBeNull();
    });

    it("is signed out at a launch that stopped at sign-in with nothing running, which srv calls stopped", () => {
        const meta = { "agent:launch_blocked": "sign_in" };
        expect(progressOf({ ...base, isAgentPane: false, meta, runtimeState: "stopped" })?.state).toBe("signed_out");
        expect(progressOf({ ...base, isAgentPane: false, meta: {}, runtimeState: "stopped" })).toBeNull();
        expect(progressOf({ ...base, meta, runtimeState: "idle" })).toBeNull();
        expect(progressOf({ ...base, meta })).toBeNull();
    });

    it("is working once a turn runs, whatever the row still says", () => {
        expect(progressOf({ ...base, turnActive: true, runtimeState: "signed_out" })?.state).toBe("working");
    });

    it("says Waiting for you first, as for any signed-out agent", () => {
        const meta = { [META_AWAITING_CONFIRM]: true };
        expect(progressOf({ ...base, meta, runtimeState: "signed_out" })?.state).toBe("waiting");
    });
});

describe("the per-block subscription", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        vi.setSystemTime(new Date(2026, 9, 25, 12, 0));
        h.listeners.length = 0;
        h.status = { is_agent_pane: true, turn_active: true };
        h.getStatus.mockImplementation(() => Promise.resolve(h.status));
        const [meta, setMeta] = createSignal<Record<string, unknown> | undefined>({});
        h.metaSignal = [meta, setMeta];
        const [rowState, setRowState] = createSignal<string | undefined>(undefined);
        h.rowSignal = [rowState, setRowState];
    });
    afterEach(() => vi.useRealTimers());

    it("is seeded from the controller status, follows events, and is shared and closed with its last user", async () => {
        const values: Array<string | undefined> = [];
        let disposeA!: () => void;
        let disposeB!: () => void;
        let a!: ReturnType<typeof usePaneTabProgress>;
        createRoot((d) => {
            disposeA = d;
            a = usePaneTabProgress("blk-1");
        });
        createRoot((d) => {
            disposeB = d;
            usePaneTabProgress("blk-1");
        });
        expect(openProgressSubscriptions()).toBe(1);
        expect(h.listeners).toHaveLength(1);
        expect(h.listeners[0].scope).toBe("block:blk-1");
        expect(h.getStatus).toHaveBeenCalledTimes(1);

        await vi.advanceTimersByTimeAsync(0);
        values.push(a()?.state);
        h.listeners[0].cb({ is_agent_pane: true }); // a turn-end event omits the false turn_active
        values.push(a()?.state);
        h.listeners[0].cb({ is_agent_pane: true, turn_active: true });
        values.push(a()?.state);
        h.listeners[0].cb({}); // a terminal pane's event
        values.push(a()?.state);
        expect(values).toEqual(["working", undefined, "working", undefined]);

        disposeA();
        expect(openProgressSubscriptions()).toBe(1);
        expect(h.listeners[0].unsub).not.toHaveBeenCalled();
        disposeB();
        expect(openProgressSubscriptions()).toBe(0);
        expect(h.listeners[0].unsub).toHaveBeenCalledTimes(1);
    });

    it("does not notify when a status event leaves the pill as it was", async () => {
        let runs = 0;
        let dispose!: () => void;
        createRoot((d) => {
            dispose = d;
            const progress = usePaneTabProgress("blk-2");
            createEffect(() => {
                progress();
                runs++;
            });
        });
        await vi.advanceTimersByTimeAsync(0); // the seed: working
        const afterSeed = runs;
        h.listeners[0].cb({ is_agent_pane: true, turn_active: true });
        h.listeners[0].cb({ is_agent_pane: true, turn_active: true });
        expect(runs).toBe(afterSeed);
        h.listeners[0].cb({ is_agent_pane: true });
        expect(runs).toBe(afterSeed + 1);
        dispose();
    });

    it("keeps the controller event when the seed arrives after it", async () => {
        h.status = { is_agent_pane: true, turn_active: false };
        let resolveSeed!: (v: unknown) => void;
        h.getStatus.mockImplementation(() => new Promise((r) => (resolveSeed = r)));
        let dispose!: () => void;
        let progress!: ReturnType<typeof usePaneTabProgress>;
        createRoot((d) => {
            dispose = d;
            progress = usePaneTabProgress("blk-5");
        });
        h.listeners[0].cb({ is_agent_pane: true, turn_active: true }); // the turn starts while the seed is in flight
        resolveSeed({ is_agent_pane: true }); // the older snapshot: idle
        await vi.advanceTimersByTimeAsync(0);
        expect(progress()?.state).toBe("working");
        dispose();
    });

    it("shows signed out for a launch that stopped at sign-in, which has run nothing and has no controller", async () => {
        h.getStatus.mockImplementation(() => Promise.reject(new Error("no controller for block")));
        h.metaSignal![1]({ "agent:launch_blocked": "sign_in" });
        let dispose!: () => void;
        let progress!: ReturnType<typeof usePaneTabProgress>;
        createRoot((d) => {
            dispose = d;
            progress = usePaneTabProgress("blk-6");
        });
        await vi.advanceTimersByTimeAsync(0);
        expect(progress()).toBeNull(); // the mark alone is not trusted: it can outlive the sign-in
        h.rowSignal![1]("stopped"); // nothing registered, no controller
        expect(progress()?.text).toBe("Signed out");
        h.rowSignal![1]("idle");
        expect(progress()).toBeNull();
        dispose();
    });

    it("clears the signed-out line when the failure is cleared", async () => {
        h.status = { is_agent_pane: true, turn_active: false };
        h.metaSignal![1]({ "agent:last_failure": { code: "auth" } });
        let dispose!: () => void;
        let progress!: ReturnType<typeof usePaneTabProgress>;
        createRoot((d) => {
            dispose = d;
            progress = usePaneTabProgress("blk-4");
        });
        await vi.advanceTimersByTimeAsync(0);
        expect(progress()?.state).toBe("signed_out");
        h.metaSignal![1]({});
        expect(progress()).toBeNull();
        dispose();
    });
});
