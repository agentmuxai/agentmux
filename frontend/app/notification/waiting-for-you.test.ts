// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The waiting-for-you registry: one pane waits while any of its calls to
 *  action does, and srv's announcements count only in the windows they name
 *  (REPORT_AGENT_ATTENTION_CTA_CONTRAST_AND_TONE_2026_10_10.md §2). */

import { createEffect, createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// The pane's block object, which the registry watches: present until deleted.
const [blocks, setBlocks] = createSignal<Record<string, object | undefined>>({});
const settings: Record<string, unknown> = {};
// The window's workspaces and tabs, and which workspace it shows: a pane moved to another window leaves its workspace.
const [objects, setObjects] = createSignal<Record<string, object | undefined>>({});
const [shownWorkspace, setShownWorkspace] = createSignal<object | undefined>(undefined);
vi.mock("@/app/store/global", () => ({
    MOS: {
        getMuxObjectAtom: (oref: string) => () => blocks()[oref],
        getObjectValue: (oref: string) => objects()[oref],
        makeORef: (otype: string, oid: string) => `${otype}:${oid}`,
    },
    workspace: () => shownWorkspace(),
    getSettingsKeyAtom: (key: string) => () => settings[key],
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
const syncAwaitingUser = vi.fn();
vi.mock("@/app/view/agent/hooks/awaiting-user", () => ({ syncAwaitingUser }));
import { addEventListener as addPaneListener } from "@/app/store/agent-pane-state-store";
import type { AgentPaneEvent } from "@/app/store/agent-pane-state/types";
import {
    __resetWaitingForYou,
    applyUserAttention,
    endWaitingForYou,
    isAgentWaitingForYou,
    isWaitingForYou,
    onWaitingEnded,
    startWaitingForYou,
    type UserAttention,
    waitingApps,
    waitingElsewhere,
    waitingPanes,
} from "./waiting-for-you";

let events: [string, AgentPaneEvent][] = [];
let unsubscribe = () => {};

beforeEach(() => {
    events = [];
    unsubscribe = addPaneListener((blockId, ev) => events.push([blockId, ev]));
});

afterEach(() => {
    unsubscribe();
    __resetWaitingForYou();
});

const types = () => events.map(([b, e]) => `${b}:${e.type}`);

describe("waiting for you", () => {
    it("asks once per pane while any of its calls to action waits", () => {
        startWaitingForYou("b1", "question", "Which branch?");
        startWaitingForYou("b1", "permission", "Allow Bash?");
        expect(types()).toEqual(["b1:waiting-for-input"]);
        expect(events[0][1]).toMatchObject({ question: "Which branch?" });
        endWaitingForYou("b1", "question");
        expect(isWaitingForYou("b1")).toBe(true);
        endWaitingForYou("b1", "permission");
        expect(types()).toEqual(["b1:waiting-for-input", "b1:waiting-ended"]);
        expect(isWaitingForYou("b1")).toBe(false);
        // Ending what isn't waiting changes nothing.
        endWaitingForYou("b1", "question");
        expect(events).toHaveLength(2);
    });

    it("takes srv's announcements for this window, or for every window", () => {
        const a: UserAttention = { key: "k1", block_id: "b2", kind: "browser", text: "Lark needs you: sign in", window_ids: ["w1"], since_ms: 0, active: true };
        applyUserAttention(a, "w2");
        expect(events, "another window's pane").toHaveLength(0);
        applyUserAttention(a, "w1");
        expect(types()).toEqual(["b2:waiting-for-input"]);
        applyUserAttention({ ...a, active: false }, "w1");
        expect(types()).toEqual(["b2:waiting-for-input", "b2:waiting-ended"]);

        // Browser requests can be left out (Settings → Sounds); an end still applies.
        settings["notify:waiting:browser"] = false;
        applyUserAttention({ ...a, key: "k3", block_id: "b5" }, "w1");
        expect(isWaitingForYou("b5")).toBe(false);
        delete settings["notify:waiting:browser"];

        // No pane: every window, under an app: key.
        applyUserAttention({ ...a, key: "k2", block_id: "", window_ids: [] }, "w9");
        expect(events[2]).toEqual(["app:k2", expect.objectContaining({ type: "waiting-for-input" })]);
    });

    it("ends a wait on its own when it stops waiting, or its pane is deleted, mounted or not", async () => {
        setBlocks({ "block:b3": {}, "block:b4": {} });
        const [pending, setPending] = createSignal(true);
        startWaitingForYou("b3", "question", "Which?", { questionCount: 3, stillWaiting: pending });
        expect(events[0][1]).toMatchObject({ type: "waiting-for-input", questionCount: 3 });
        setPending(false);
        await Promise.resolve();
        expect(types()).toEqual(["b3:waiting-for-input", "b3:waiting-ended"]);
        expect(events[1][1]).toMatchObject({ reason: "submitted" });

        startWaitingForYou("b4", "permission", "Allow Bash?", { stillWaiting: () => true });
        setBlocks({ "block:b3": {} });
        await Promise.resolve();
        expect(events.at(-1)).toEqual(["b4", expect.objectContaining({ type: "waiting-ended", reason: "closed" })]);
        expect(isWaitingForYou("b4")).toBe(false);
    });

    describe("a pane that is moved while it waits", () => {
        const ws = { oid: "w1", tabids: ["t1", "t2"], pinnedtabids: [] };
        /** Workspace w1 with b1 in the tab named, or in none. */
        const place = (tab?: "t1" | "t2") =>
            setObjects({
                "workspace:w1": ws,
                "tab:t1": { blockids: tab === "t1" ? ["b1"] : [] },
                "tab:t2": { blockids: tab === "t2" ? ["b1"] : [] },
            });
        const ask = () => {
            setBlocks({ "block:b1": {} });
            place("t1");
            setShownWorkspace(ws);
            // What a moved pane's old mount reads for ever: still waiting.
            startWaitingForYou("b1", "question", "Which branch?", { stillWaiting: () => true });
        };
        beforeEach(() => vi.useFakeTimers());
        afterEach(() => {
            vi.useRealTimers();
            setObjects({});
            setShownWorkspace(undefined);
        });

        it("stops waiting once it has left the workspace, and is not an ask that ended", async () => {
            const ended = vi.fn();
            const off = onWaitingEnded(ended);
            ask();
            await vi.advanceTimersByTimeAsync(2000);
            expect(isWaitingForYou("b1")).toBe(true);
            place(undefined);
            await vi.advanceTimersByTimeAsync(2000);
            expect(isWaitingForYou("b1")).toBe(false);
            expect(types()).toEqual(["b1:waiting-for-input", "b1:waiting-ended"]);
            expect(ended).not.toHaveBeenCalled();
            off();
        });

        it("keeps waiting when it only changes tab, or the window shows another workspace", async () => {
            ask();
            // Between the two tabs' updates the pane is in neither.
            place(undefined);
            await vi.advanceTimersByTimeAsync(100);
            place("t2");
            await vi.advanceTimersByTimeAsync(2000);
            setShownWorkspace({ oid: "w2", tabids: [], pinnedtabids: [] });
            await vi.advanceTimersByTimeAsync(2000);
            expect(isWaitingForYou("b1")).toBe(true);
            expect(types()).toEqual(["b1:waiting-for-input"]);
        });
    });

    it("says of a countdown that it goes ahead unless stopped, and that it has an OS notification of its own", () => {
        const a: UserAttention = { key: "c9", block_id: "b9", kind: "countdown", text: "x", window_ids: [], since_ms: 0, active: true };
        applyUserAttention(a, "w1");
        expect(events[0][1]).toMatchObject({ type: "waiting-for-input", ownNotice: true });
        expect(waitingPanes()).toMatchObject([{ blockId: "b9", what: "will go ahead unless you stop it", kinds: ["countdown"] }]);
        applyUserAttention({ ...a, active: false }, "w1");
        expect(isWaitingForYou("b9")).toBe(false);
    });

    it("announces a question asked during a countdown, and says the question is what the pane waits on", () => {
        const a: UserAttention = { key: "c8", block_id: "b8", kind: "countdown", text: "x", window_ids: [], since_ms: 0, active: true };
        applyUserAttention(a, "w1");
        startWaitingForYou("b8", "question", "Which branch?");
        expect(types()).toEqual(["b8:waiting-for-input", "b8:waiting-for-input"]);
        expect(events[1][1]).toMatchObject({ question: "Which branch?" });
        expect(events[1][1]).not.toHaveProperty("ownNotice");
        expect(waitingPanes()).toMatchObject([{ blockId: "b8", what: "asks you a question", kinds: ["countdown", "own"] }]);
        // The same question again, and one more ask beside it, say nothing new.
        startWaitingForYou("b8", "question", "Which branch?");
        startWaitingForYou("b8", "permission", "Allow Bash?");
        expect(events).toHaveLength(2);
    });

    it("counts a Vault ask as the agent's own wait, for its tab's and the Swarm's Waiting for you", async () => {
        syncAwaitingUser.mockClear();
        const a: UserAttention = { key: "v1", block_id: "b7", kind: "vault", text: "Builder wants to run a command", window_ids: ["w1"], since_ms: 0, active: true };
        applyUserAttention({ ...a, key: "x1", kind: "browser" }, "w1");
        expect(isAgentWaitingForYou("b7"), "a browser hand-off is not the agent's wait").toBe(false);
        applyUserAttention(a, "w1");
        expect(isAgentWaitingForYou("b7")).toBe(true);
        await vi.waitFor(() => expect(syncAwaitingUser).toHaveBeenCalledWith("b7"));
        applyUserAttention({ ...a, active: false }, "w1");
        expect(isAgentWaitingForYou("b7")).toBe(false);
        await vi.waitFor(() => expect(syncAwaitingUser).toHaveBeenCalledTimes(2));
    });

    it("lists the panes that wait, oldest first, with what each wants in a few words", () => {
        const now = vi.spyOn(Date, "now");
        try {
            now.mockReturnValue(1000);
            startWaitingForYou("b1", "question", "Which branch?");
            now.mockReturnValue(2000);
            startWaitingForYou("b2", "permission", "Allow Bash?", { what: "asks to approve a Bash call" });
            startWaitingForYou("b2", "srv:k", "x");
            expect(waitingPanes()).toEqual([
                { blockId: "b1", what: "asks you a question", since: 1000, kinds: ["own"] },
                { blockId: "b2", what: "asks to approve a Bash call", since: 2000, kinds: ["own"] },
            ]);
            endWaitingForYou("b1", "question");
            expect(waitingPanes().map((p) => p.blockId)).toEqual(["b2"]);
        } finally {
            now.mockRestore();
        }
    });

    it("words srv's announcements by their kind, and leaves a request that belongs to no pane off the list", () => {
        const a: UserAttention = { key: "k1", block_id: "b2", kind: "consent", text: "SSH?", window_ids: [], since_ms: 0, active: true };
        applyUserAttention(a, "w1");
        applyUserAttention({ ...a, key: "k2", block_id: "b3", kind: "widget" }, "w1");
        applyUserAttention({ ...a, key: "k3", block_id: "" }, "w1");
        // A pane asking about the person's own click (add a host, install a tool) is not an agent's consent.
        applyUserAttention({ ...a, key: "k4", block_id: "b4", kind: "confirm" }, "w1");
        expect(waitingPanes().map((p) => [p.blockId, p.what])).toEqual([
            ["b2", "asks for your consent"],
            ["b3", "asks to install a widget"],
            ["b4", "asks you to confirm"],
        ]);
    });
});

describe("what the status bar's summary reads of the registry", () => {
    it("keeps the kind srv announced a wait as, and lists a request with no pane apart from the panes", () => {
        __resetWaitingForYou();
        applyUserAttention({ key: "v1", block_id: "b7", kind: "vault", text: "x", window_ids: [], since_ms: 0, active: true }, "w1");
        applyUserAttention({ key: "c1", block_id: "", kind: "consent", text: "SSH?", window_ids: [], since_ms: 0, active: true }, "w1");
        expect(waitingPanes().map((p) => [p.blockId, p.kinds])).toEqual([["b7", ["vault"]]]);
        expect(waitingApps().map((a) => [a.key, a.kind, a.what])).toEqual([["c1", "consent", "asks for your consent"]]);
        applyUserAttention({ key: "c1", block_id: "", kind: "consent", text: "SSH?", window_ids: [], since_ms: 0, active: false }, "w1");
        expect(waitingApps()).toEqual([]);
    });

    it("says what an upgrade ask and a desktop ask want, not just that they need you", () => {
        __resetWaitingForYou();
        applyUserAttention({ key: "u1", block_id: "", kind: "upgrade", text: "x", window_ids: [], since_ms: 0, active: true }, "w1");
        applyUserAttention({ key: "d1", block_id: "", kind: "desktop", text: "x", window_ids: [], since_ms: 0, active: true }, "w1");
        expect(waitingApps().map((a) => a.what)).toEqual(["asks to upgrade AgentMux", "asks to use your desktop"]);
    });

    it("lists an agent's own question beside a Vault wait, so the pane is not taken for a Vault-only one", () => {
        __resetWaitingForYou();
        startWaitingForYou("b9", "question", "Which branch?");
        applyUserAttention({ key: "v9", block_id: "b9", kind: "vault", text: "x", window_ids: [], since_ms: 0, active: true }, "w1");
        expect(waitingPanes()[0].kinds?.slice().sort()).toEqual(["own", "vault"]);
    });

    it("lists the pane again, with its remaining kinds, when one of two waits ends", () => {
        __resetWaitingForYou();
        startWaitingForYou("b8", "question", "Which branch?");
        applyUserAttention({ key: "v8", block_id: "b8", kind: "vault", text: "x", window_ids: [], since_ms: 0, active: true }, "w1");
        const seen: string[][] = [];
        createRoot((dispose) => {
            createEffect(() => seen.push(waitingPanes()[0]?.kinds?.slice().sort() ?? []));
            return dispose;
        });
        endWaitingForYou("b8", "question");
        expect(seen[seen.length - 1]).toEqual(["vault"]);
    });
});

describe("the end of a pane's last wait", () => {
    it("tells its listeners what it was, how long it had waited and how it ended, once, when the last wait ends", () => {
        const ended: unknown[] = [];
        const stop = onWaitingEnded((e) => ended.push(e));
        startWaitingForYou("b1", "permission", "Allow Bash?");
        startWaitingForYou("b1", "srv:k1", "Allow?", { what: "asks you to confirm", kind: "confirm" });
        endWaitingForYou("b1", "srv:k1", "submitted");
        expect(ended, "one wait is left, so the pane still waits").toEqual([]);
        endWaitingForYou("b1", "permission", "closed");
        expect(ended).toEqual([
            { blockId: "b1", what: "asks to approve a Bash call", kind: "own", since: expect.any(Number), reason: "closed" },
        ]);
        stop();
        startWaitingForYou("b2", "question", "Which?");
        endWaitingForYou("b2", "question");
        expect(ended, "a listener that stopped hears nothing").toHaveLength(1);
    });

    it("names a request with no pane by the kind srv announced it as", () => {
        const ended: { blockId: string; kind: string; reason: string }[] = [];
        const stop = onWaitingEnded((e) => ended.push(e));
        applyUserAttention({ key: "k9", kind: "consent", active: true, text: "Agent access", block_id: "", window_ids: [] } as UserAttention, "w1");
        applyUserAttention({ key: "k9", kind: "consent", active: false, text: "", block_id: "", window_ids: [] } as UserAttention, "w1");
        expect(ended).toMatchObject([{ kind: "consent", reason: "submitted" }]);
        expect(ended[0].blockId).toContain("k9");
        stop();
    });
});

describe("a wait for a pane that another window shows", () => {
    const a: UserAttention = { key: "f1", block_id: "bf", kind: "browser", text: "Korp needs you: passkey", window_ids: ["floating-1"], since_ms: 0, active: true };

    it("is listed for the status bar, with no pane event and so no tone, in a window it does not name", () => {
        applyUserAttention(a, "main");
        expect(waitingElsewhere()).toMatchObject([{ blockId: "bf", kind: "browser", what: expect.any(String) }]);
        expect(waitingPanes(), "this window's registry does not hold it").toEqual([]);
        expect(types(), "nothing fires the tone").toEqual([]);
    });

    it("ends with srv's end, and keeps its first-heard time while it is announced again", () => {
        applyUserAttention(a, "main");
        const since = waitingElsewhere()[0].since;
        applyUserAttention({ ...a, text: "again" }, "main");
        expect(waitingElsewhere()[0].since).toBe(since);
        applyUserAttention({ ...a, active: false }, "main");
        expect(waitingElsewhere()).toEqual([]);
    });

    it("moves into the registry when srv then names this window", () => {
        applyUserAttention(a, "main");
        applyUserAttention({ ...a, window_ids: ["main"] }, "main");
        expect(waitingElsewhere()).toEqual([]);
        expect(waitingPanes().map((p) => p.blockId)).toEqual(["bf"]);
        expect(types()).toEqual(["bf:waiting-for-input"]);
    });

    it("leaves a Browser wait out when Browser waits are switched off, and lists any other kind", () => {
        settings["notify:waiting:browser"] = false;
        applyUserAttention(a, "main");
        expect(waitingElsewhere()).toEqual([]);
        applyUserAttention({ ...a, key: "f2", kind: "consent", window_ids: ["window-2"] }, "main");
        expect(waitingElsewhere().map((w) => w.kind)).toEqual(["consent"]);
        delete settings["notify:waiting:browser"];
    });
});

describe("the log of waits", () => {
    it("writes one line when a wait starts and one when it ends, with the window, the pane and the kind", () => {
        const info = vi.spyOn(console, "info").mockImplementation(() => {});
        startWaitingForYou("b1", "srv:k1", "Allow?", { what: "asks you to confirm", kind: "confirm" });
        endWaitingForYou("b1", "srv:k1", "closed");
        const lines = info.mock.calls.map((c) => String(c[0])).filter((l) => l.startsWith("[waiting]"));
        info.mockRestore();
        expect(lines).toHaveLength(2);
        expect(lines[0]).toMatch(/^\[waiting\] start window=\S* key=b1 source=srv:k1 kind=confirm first=true$/);
        expect(lines[1]).toMatch(/^\[waiting\] end window=\S* key=b1 source=srv:k1 kind=confirm reason=closed left=0$/);
    });
});

describe("what a Vault question is said to be", () => {
    it("says a changed password is waiting to be saved, not that a secret is wanted", () => {
        const a = { kind: "vault", text: "x", window_ids: [] as string[], since_ms: 0, active: true };
        applyUserAttention({ ...a, key: "s1", block_id: "b-secret" }, "w1");
        applyUserAttention({ ...a, key: "c1", block_id: "b-changed", about: "changed-password" }, "w1");
        const said = Object.fromEntries(waitingPanes().map((w) => [w.blockId, w.what]));
        expect(said).toEqual({ "b-secret": "needs a secret from you", "b-changed": "asks to save a changed password" });
    });
});
