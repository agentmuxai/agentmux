// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What a session end does to the block meta the Swarm row reads
 * (store/swarm-line.ts): the live title is kept as `term:restored_summary`, and
 * everything that belonged to the finished session is cleared. ReAgent P2 on
 * #4234: `term:last_prompt` was left behind, so a fresh session opened under the
 * old session's last message.
 */

import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({
    updates: [] as Array<Record<string, unknown>>,
    blockMeta: {} as Record<string, unknown>,
    handlers: [] as Array<{ eventType: string; handler: (e: unknown) => void }>,
}));

vi.mock("@/app/store/mps", () => {
    const mock = {
        muxEventSubscribe: (sub: { eventType: string; handler: (e: unknown) => void }) => {
            hub.handlers.push(sub);
            return () => {};
        },
    };
    // As the real onMuxEvent: a typed subscription is a muxEventSubscribe whose handler gets the data.
    const onMuxEvent = (eventType: string, handler: (data: unknown, event: unknown) => void, scope?: string) =>
        mock.muxEventSubscribe({ eventType, scope, handler: (e: any) => { if (e?.data != null) handler(e.data, e); } } as any);
    return { ...mock, onMuxEvent };
});
vi.mock("@/app/store/services", () => ({
    ObjectService: {
        UpdateObjectMeta: (_oref: string, meta: Record<string, unknown>) => {
            hub.updates.push(meta);
            return Promise.resolve();
        },
    },
}));
vi.mock("@/app/store/global", () => ({
    MOS: { getMuxObjectAtom: () => () => ({ meta: hub.blockMeta }) },
}));

import { META_AWAITING_USER, META_LAST_PROMPT, META_LAST_PROMPT_AT, META_RESTORED, META_RESTORED_FROM_PROMPT } from "@/app/store/swarm-line";
import { useBlockActivity } from "./useBlockActivity";

function endSession() {
    let dispose = () => {};
    createRoot((d) => {
        dispose = d;
        useBlockActivity({ blockId: "b1" });
    });
    const status = hub.handlers.find((h) => h.eventType === "controllerstatus");
    status!.handler({ data: { shellprocstatus: "done" } });
    dispose();
}

beforeEach(() => {
    hub.updates.length = 0;
    hub.handlers.length = 0;
    hub.blockMeta = {};
});
afterEach(() => vi.clearAllMocks());

describe("useBlockActivity at session end", () => {
    it("keeps the finished session's title as the restored one and clears the live one", () => {
        hub.blockMeta = { "term:ambient_summary": "Set up CI for the docs site" };
        endSession();
        expect(hub.updates).toHaveLength(1);
        expect(hub.updates[0]).toMatchObject({
            "term:ambient_summary": null,
            "term:osc_title": null,
            [META_RESTORED]: "Set up CI for the docs site",
        });
    });

    it("clears the finished session's last message and waiting flag", () => {
        hub.blockMeta = {
            "term:ambient_summary": "Set up CI for the docs site",
            [META_LAST_PROMPT]: "Please fix the login redirect",
            [META_AWAITING_USER]: true,
        };
        endSession();
        expect(hub.updates[0]).toMatchObject({ [META_LAST_PROMPT]: null, [META_LAST_PROMPT_AT]: null, [META_AWAITING_USER]: null });
    });

    it("preserves the last message as the restored summary when the session ended before a title was generated", () => {
        hub.blockMeta = {
            [META_LAST_PROMPT]: "Please fix the login redirect",
        };
        endSession();
        expect(hub.updates).toHaveLength(1);
        expect(hub.updates[0]).toMatchObject({
            [META_LAST_PROMPT]: null,
            [META_LAST_PROMPT_AT]: null,
            [META_RESTORED]: "Fix the login redirect",
            [META_RESTORED_FROM_PROMPT]: true,
        });
    });

    it("leaves an older usable restored title untouched when the session only had a last message", () => {
        hub.blockMeta = {
            [META_RESTORED]: "Older real title",
            [META_LAST_PROMPT]: "Please fix the login redirect",
        };
        endSession();
        expect(hub.updates).toHaveLength(1);
        expect(META_RESTORED in hub.updates[0]).toBe(false);
        expect(META_RESTORED_FROM_PROMPT in hub.updates[0]).toBe(false);
    });

    it("replaces a prompt-derived restored summary with a newer message at stop, while a nudge leaves it", () => {
        hub.blockMeta = {
            [META_RESTORED]: "Fix the login redirect",
            [META_RESTORED_FROM_PROMPT]: true,
            [META_LAST_PROMPT]: "Update the docs",
        };
        endSession();
        expect(hub.updates).toHaveLength(1);
        expect(hub.updates[0]).toMatchObject({
            [META_LAST_PROMPT]: null,
            [META_LAST_PROMPT_AT]: null,
            [META_RESTORED]: "Update the docs",
            [META_RESTORED_FROM_PROMPT]: true,
        });

        hub.updates.length = 0;
        hub.handlers.length = 0;
        hub.blockMeta = {
            [META_RESTORED]: "Fix the login redirect",
            [META_RESTORED_FROM_PROMPT]: true,
            [META_LAST_PROMPT]: "u there",
        };
        endSession();
        expect(META_RESTORED in hub.updates[0]).toBe(false);
        expect(META_RESTORED_FROM_PROMPT in hub.updates[0]).toBe(false);
    });

    it("clears the prompt-fallback marker when a real title is saved to restored summary", () => {
        hub.blockMeta = {
            "term:ambient_summary": "Set up CI for the docs site",
            [META_RESTORED]: "Fix the login redirect",
            [META_RESTORED_FROM_PROMPT]: true,
        };
        endSession();
        expect(hub.updates[0]).toMatchObject({
            [META_RESTORED]: "Set up CI for the docs site",
            [META_RESTORED_FROM_PROMPT]: null,
        });
    });

    it("does not overwrite the restored title when the last message is only a nudge", () => {
        hub.blockMeta = {
            [META_LAST_PROMPT]: "u there",
            [META_RESTORED]: "Older real title",
        };
        endSession();
        expect(META_RESTORED in hub.updates[0]).toBe(false);
    });

    it("does not overwrite the restored title with a placeholder or nothing", () => {
        for (const ended of ["(none yet)", "", undefined]) {
            hub.updates.length = 0;
            hub.handlers.length = 0;
            hub.blockMeta = { "term:ambient_summary": ended, [META_RESTORED]: "Older real title" };
            endSession();
            expect(META_RESTORED in hub.updates[0], `ended=${String(ended)}`).toBe(false);
        }
    });

    it("clears session activity state on session end", async () => {
        const activityMod = await import("./useAgentActivitySummary");
        const spy = vi.spyOn(activityMod, "clearSessionActivityState");
        endSession();
        expect(spy).toHaveBeenCalledWith("b1");
        spy.mockRestore();
    });
});

describe("the title a continued session keeps", () => {
    it("is the restored one when the live title was cleared at the session end", async () => {
        const { titleToRestoreOnContinue } = await import("./useBlockActivity");
        expect(titleToRestoreOnContinue({ [META_RESTORED]: "Set up CI for the docs site" })).toBe("Set up CI for the docs site");
        expect(titleToRestoreOnContinue({ "term:ambient_summary": null, [META_RESTORED]: "  Set up CI  " })).toBe("Set up CI");
    });

    it("is nothing when a live title exists, or none is worth restoring", async () => {
        const { titleToRestoreOnContinue } = await import("./useBlockActivity");
        expect(titleToRestoreOnContinue({ "term:ambient_summary": "A newer title", [META_RESTORED]: "Older" })).toBeNull();
        expect(titleToRestoreOnContinue({ [META_RESTORED]: "(none yet)" })).toBeNull();
        expect(titleToRestoreOnContinue({})).toBeNull();
        expect(titleToRestoreOnContinue(undefined)).toBeNull();
    });

    it("is nothing when the restored summary came from the user's last message rather than a title", async () => {
        const { titleToRestoreOnContinue } = await import("./useBlockActivity");
        expect(
            titleToRestoreOnContinue({
                [META_RESTORED]: "Fix the login redirect",
                [META_RESTORED_FROM_PROMPT]: true,
            }),
        ).toBeNull();
    });
});
