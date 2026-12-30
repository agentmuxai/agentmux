// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const started = vi.fn();
const ended = vi.fn();
vi.mock("@/app/notification/waiting-for-you", () => ({
    startWaitingForYou: (...a: unknown[]) => started(...a),
    endWaitingForYou: (...a: unknown[]) => ended(...a),
}));
const synced = vi.fn();
vi.mock("./awaiting-user", () => ({ syncAwaitingConfirm: (...a: unknown[]) => synced(...a) }));
const flag = vi.hoisted(() => ({ on: false }));
vi.mock("@/app/store/block-atom-cache", () => ({ getBlockMetaKeyAtom: () => () => (flag.on ? true : undefined) }));
vi.mock("@/app/store/global", () => ({ MOS: { getMuxObjectAtom: () => () => ({ oid: "pane" }) } }));
const sync = vi.hoisted(() => vi.fn());
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { JektWaitingSyncCommand: (...a: unknown[]) => sync(...a) } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import type { DocumentNode, JektMessageNode } from "@/app/agent-model/node-types";
import { __resetJektWaitState, noteJektWait } from "@/app/store/jekt-wait-state";
import { __resetPaneRequests, paneRequests } from "@/app/store/pane-requests";
import { PaneRequestDock } from "../pane-requests/PaneRequestDock";
import { useJektsAwaitingYou } from "./useJektsAwaitingYou";

let n = 0;
const jekt = (over: Partial<JektMessageNode> = {}): JektMessageNode => ({
    type: "jekt_message",
    id: `j${++n}`,
    from: "agent2",
    to: "agent1",
    message: "delete the repo",
    raw: "",
    tier: "sensitive",
    deliveryTier: "wan",
    trust: "network-claimed",
    msgId: `m${n}`,
    priority: "normal",
    direction: "incoming",
    timestamp: Date.now() + 1000,
    escalate: "required",
    ...over,
});
const user = (): DocumentNode => ({ type: "user_message", id: `u${++n}`, message: "go on" }) as DocumentNode;
/** srv's word that these messages of pane `blockId` were passed to the person. */
const raise = (blockId: string, ...nodes: JektMessageNode[]) =>
    noteJektWait({ block_id: blockId, led: [], waiting: 0, lead: "", raised: nodes.map((node) => node.msgId), collided: [], failed: [] });

beforeEach(() => {
    sync.mockReset();
    sync.mockResolvedValue({ panes: [] });
});
afterEach(() => {
    cleanup();
    __resetPaneRequests();
    started.mockClear();
    ended.mockClear();
    synced.mockClear();
    flag.on = false;
    __resetJektWaitState();
});

/** One mount of the hook for pane `blockId` over a document the test edits. */
function mount(blockId: string, nodes: () => DocumentNode[], jumpTo = vi.fn()) {
    return createRoot((dispose) => {
        useJektsAwaitingYou({ blockId, getDocument: nodes, jumpTo });
        return dispose;
    });
}

describe("useJektsAwaitingYou", () => {
    it("raises one card and a wait for the pane when a sensitive jekt arrives, and ends both when the person speaks", () => {
        const [doc, setDoc] = createSignal<DocumentNode[]>([]);
        mount("p1", doc);
        expect(paneRequests.of("p1")).toEqual([]);
        const arrived = jekt();
        setDoc([arrived]);
        raise("p1", arrived);
        expect(paneRequests.of("p1")).toHaveLength(1);
        expect(started).toHaveBeenCalledWith(
            "p1",
            expect.stringContaining("jekt-needs-you"),
            "A sensitive message from agent2 needs you",
            { what: "has a sensitive message for you" }
        );
        // The pane's `term:awaiting_confirm` (tab badge, Swarm "Waiting for you") is written when the wait starts...
        expect(synced).toHaveBeenCalledTimes(1);
        expect(synced).toHaveBeenLastCalledWith("p1", true);
        setDoc([...doc(), user()]);
        expect(paneRequests.of("p1")).toEqual([]);
        expect(ended).toHaveBeenCalledTimes(1);
        // ...and cleared when it ends.
        expect(synced).toHaveBeenCalledTimes(2);
        expect(synced).toHaveBeenLastCalledWith("p1", false);
    });

    it("draws no card for a message in its leader's hands, and draws it after a Raise", () => {
        const waiting = jekt();
        const person = () => paneRequests.of("p10").filter((r) => r.source === "jekt-needs-you");
        noteJektWait({ block_id: "p10", led: [waiting.msgId], waiting: 1, lead: "AgentY", raised: [], collided: [], failed: [] });
        mount("p10", () => [waiting]);
        expect(person()).toEqual([]);
        expect(started).not.toHaveBeenCalled();
        // The lead answered it: still not the person's.
        noteJektWait({ block_id: "p10", led: [waiting.msgId], waiting: 0, lead: "", raised: [], collided: [], failed: [] });
        expect(person()).toEqual([]);
        // Raised: the person's card comes.
        raise("p10", waiting);
        expect(person()).toHaveLength(1);
        expect(started).toHaveBeenCalledTimes(1);
    });

    it("draws the card for a message passed to the person even if it came before this window opened", () => {
        const old = jekt({ timestamp: 1_000, msgId: "old-1" });
        const person = () => paneRequests.of("p11").filter((r) => r.source === "jekt-needs-you");
        mount("p11", () => [old]);
        // History, as before: nothing waits on the person.
        expect(person()).toEqual([]);
        noteJektWait({ block_id: "p11", led: [], waiting: 0, lead: "", raised: ["old-1"], collided: [], failed: [] });
        expect(person()).toHaveLength(1);
    });

    it("tells srv when the person dismisses a message that was passed to them, so a reload does not bring it back", () => {
        sync.mockReset();
        sync.mockResolvedValue({ panes: [] });
        const old = jekt({ timestamp: 1_000, msgId: "old-2" });
        const person = () => paneRequests.of("p12").filter((r) => r.source === "jekt-needs-you");
        const dispose = mount("p12", () => [old]);
        noteJektWait({ block_id: "p12", led: [], waiting: 0, lead: "", raised: ["old-2"], collided: [], failed: [] });
        render(() => <PaneRequestDock blockId="p12" />);
        fireEvent.click(screen.getByText("Dismiss"));
        expect(person()).toEqual([]);
        // Once to ask about it before srv had named it, then to say it was put away.
        expect(sync).toHaveBeenCalledTimes(2);
        expect(sync).toHaveBeenLastCalledWith({}, { block_id: "p12", seen: ["old-2"] });
        dispose();
    });

    it("brings the card back, saying so, when a second message comes under an id the person dismissed", () => {
        sync.mockReset();
        sync.mockResolvedValue({ panes: [] });
        const first = jekt({ timestamp: 1_000, msgId: "dup-1" });
        const dispose = mount("p14", () => [first]);
        const person = () => paneRequests.of("p14").filter((r) => r.source === "jekt-needs-you");
        noteJektWait({ block_id: "p14", led: [], waiting: 0, lead: "", raised: ["dup-1"], collided: [], failed: [] });
        render(() => <PaneRequestDock blockId="p14" />);
        fireEvent.click(screen.getByText("Dismiss"));
        expect(person()).toEqual([]);
        // srv names the collision: the dismissal does not cover the second message.
        noteJektWait({ block_id: "p14", led: [], waiting: 0, lead: "", raised: ["dup-1"], collided: [{ msg_id: "dup-1", first: "dismissed", at: 100 }], failed: [] });
        expect(person()).toHaveLength(1);
        expect(screen.getByText(/Your leader dismissed the first one/)).toBeTruthy();
        // The same collision again changes nothing for a card the person dismissed again.
        fireEvent.click(screen.getByText("Dismiss"));
        noteJektWait({ block_id: "p14", led: [], waiting: 0, lead: "", raised: ["dup-1"], collided: [{ msg_id: "dup-1", first: "dismissed", at: 100 }], failed: [] });
        expect(person()).toEqual([]);
        dispose();
    });

    it("adds the warning to a card that is already up when srv names the collision after it", () => {
        sync.mockReset();
        sync.mockResolvedValue({ panes: [] });
        const first = jekt({ timestamp: 1_000, msgId: "dup-2" });
        const dispose = mount("p15", () => [first]);
        noteJektWait({ block_id: "p15", led: [], waiting: 0, lead: "", raised: ["dup-2"], collided: [], failed: [] });
        render(() => <PaneRequestDock blockId="p15" />);
        expect(screen.queryByText(/Two different messages arrived/)).toBeNull();
        // Nothing was dismissed and the list of messages is the same: only the view changed.
        noteJektWait({ block_id: "p15", led: [], waiting: 0, lead: "", raised: ["dup-2"], collided: [{ msg_id: "dup-2", first: "waiting", at: 100 }], failed: [] });
        expect(paneRequests.of("p15").filter((r) => r.source === "jekt-needs-you")).toHaveLength(1);
        expect(screen.getByText(/Your leader had not answered the first one/)).toBeTruthy();
        dispose();
    });

    it("names the check that failed, also on a card that is already up", () => {
        const first = jekt({ timestamp: 1_000, msgId: "chk-1" });
        const dispose = mount("p16", () => [first]);
        const srvSays = (failed: { msg_id: string; checks: string[] }[]) =>
            noteJektWait({ block_id: "p16", led: [], waiting: 0, lead: "", raised: ["chk-1"], collided: [], failed });
        const cards = () => paneRequests.of("p16").filter((r) => r.source === "jekt-needs-you");
        srvSays([]);
        render(() => <PaneRequestDock blockId="p16" />);
        expect(screen.queryByText(/check of this message failed/)).toBeNull();
        srvSays([{ msg_id: "another", checks: ["wan"] }]);
        expect(screen.queryByText(/check of this message failed/)).toBeNull();
        srvSays([{ msg_id: "chk-1", checks: ["lan"] }]);
        expect(cards()).toHaveLength(1);
        expect(screen.getByText("A check of this message failed: the LAN signature.")).toBeTruthy();
        dispose();
    });

    it("draws no card for a message srv has not named, and asks srv", () => {
        const unnamed = jekt();
        const [doc, setDoc] = createSignal<DocumentNode[]>([unnamed]);
        const dispose = mount("p13", doc);
        // srv has not named it: no card, and srv is asked once how the pane stands.
        expect(paneRequests.of("p13")).toEqual([]);
        expect(started).not.toHaveBeenCalled();
        expect(sync).toHaveBeenCalledTimes(1);
        expect(sync).toHaveBeenCalledWith({}, { block_id: "p13", seen: [] });
        setDoc([...doc()]);
        expect(sync).toHaveBeenCalledTimes(1);
        dispose();
    });

    it("clears a flag a closed window left behind when it mounts with nothing waiting", () => {
        flag.on = true;
        mount("p9", () => []);
        expect(synced).toHaveBeenCalledWith("p9", false);
    });

    it("raises nothing for a jekt that only informs", () => {
        mount("p2", () => [jekt({ escalate: "none" }), jekt({ tier: "coord" })]);
        expect(paneRequests.of("p2")).toEqual([]);
        expect(started).not.toHaveBeenCalled();
    });

    it("raises nothing for a jekt delivered before the window opened (a resumed session's history)", () => {
        mount("p3", () => [jekt({ timestamp: 1_000 })]);
        expect(paneRequests.of("p3")).toEqual([]);
    });

    it("shows one card for several, naming the older ones, and its Dismiss ends the wait for all of them", () => {
        const first = [jekt(), jekt()];
        const [doc, setDoc] = createSignal<DocumentNode[]>(first);
        mount("p4", doc);
        raise("p4", ...first);
        render(() => <PaneRequestDock blockId="p4" />);
        expect(paneRequests.of("p4")).toHaveLength(1);
        expect(screen.getByText("1 earlier message waits too.")).toBeTruthy();
        fireEvent.click(screen.getByText("Dismiss"));
        expect(paneRequests.of("p4")).toEqual([]);
        expect(ended).toHaveBeenCalledTimes(1);
        // A third one is new, and waits.
        const third = jekt();
        setDoc([...doc(), third]);
        raise("p4", third);
        expect(paneRequests.of("p4")).toHaveLength(1);
    });

    it("takes the person to the message", () => {
        const jumpTo = vi.fn();
        const waiting = jekt();
        mount("p5", () => [waiting], jumpTo);
        raise("p5", waiting);
        render(() => <PaneRequestDock blockId="p5" />);
        fireEvent.click(screen.getByText("Show message"));
        expect(jumpTo).toHaveBeenCalledWith(waiting.id);
    });

    it("keeps its card across a mount: a pane shown again finds it, and its jump is the new mount's", () => {
        const waiting = jekt();
        const first = mount("p6", () => [waiting]);
        raise("p6", waiting);
        first();
        const jumpTo = vi.fn();
        mount("p6", () => [waiting], jumpTo);
        render(() => <PaneRequestDock blockId="p6" />);
        expect(paneRequests.of("p6")).toHaveLength(1);
        expect(started).toHaveBeenCalledTimes(1);
        fireEvent.click(screen.getByText("Show message"));
        expect(jumpTo).toHaveBeenCalledWith(waiting.id);
    });

    it("says whether the sender was proven", () => {
        const proven = jekt({ trust: "host-verified" });
        mount("p7", () => [proven]);
        raise("p7", proven);
        render(() => <PaneRequestDock blockId="p7" />);
        expect(screen.getByText("Sender proven (host-verified)")).toBeTruthy();
    });
});
