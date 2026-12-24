// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import type { DocumentNode, JektMessageNode } from "@/app/agent-model/node-types";
import { deliveredAt, dismissalKey, jektsAwaitingYou, unnamedBySrv } from "./jekts-awaiting-you";

let n = 0;
const jekt = (over: Partial<JektMessageNode> = {}): JektMessageNode => ({
    type: "jekt_message",
    id: `j${++n}`,
    from: "agent2",
    to: "agent1",
    message: "do the thing",
    raw: "",
    tier: "sensitive",
    deliveryTier: "host",
    trust: "host-verified",
    msgId: `m${n}`,
    priority: "normal",
    direction: "incoming",
    timestamp: 10_000,
    escalate: "required",
    ...over,
});
const user = (): DocumentNode => ({ type: "user_message", id: `u${++n}`, message: "yes, go" }) as DocumentNode;
const text = (): DocumentNode => ({ type: "agent_message", id: `a${++n}`, text: "ok" }) as unknown as DocumentNode;
const none = new Set<string>();

/** srv passed all of these to the person. */
const named = (...nodes: JektMessageNode[]): Set<string> => new Set(nodes.map(dismissalKey));

describe("jektsAwaitingYou", () => {
    it("is a sensitive jekt that requires escalation and that srv passed to the person, until they next speak", () => {
        const waiting = jekt();
        expect(jektsAwaitingYou([text(), waiting], none, named(waiting))).toEqual([waiting]);
        expect(jektsAwaitingYou([text(), waiting, user()], none, named(waiting))).toEqual([]);
    });

    it("is never one srv has not named: the window does not decide that by itself", () => {
        const waiting = jekt();
        expect(jektsAwaitingYou([text(), waiting], none)).toEqual([]);
        expect(jektsAwaitingYou([text(), waiting], none, new Set(["another"]))).toEqual([]);
    });

    it("leaves out a message that is in its leader's hands", () => {
        const waiting = jekt();
        expect(jektsAwaitingYou([text(), waiting], none, named(waiting), named(waiting))).toEqual([]);
    });

    it("takes one from a replayed history when srv names it", () => {
        const old = jekt({ replayed: true, timestamp: 1_000 });
        expect(jektsAwaitingYou([text(), old], none, named(old))).toEqual([old]);
        expect(jektsAwaitingYou([text(), old], named(old), named(old))).toEqual([]);
    });

    it("keeps waiting through a turn the pane wrote itself, and ends on a Swarm broadcast copy", () => {
        const waiting = jekt();
        const turn = (over: object): DocumentNode => ({ ...user(), ...over }) as DocumentNode;
        const supervisor = turn({ supervisor: { mode: "steady", n: 1, of: 3 } });
        expect(jektsAwaitingYou([waiting, supervisor], none, named(waiting))).toEqual([waiting]);
        expect(jektsAwaitingYou([waiting, turn({ isStartup: true })], none, named(waiting))).toEqual([waiting]);
        expect(jektsAwaitingYou([waiting, turn({ system: true })], none, named(waiting))).toEqual([waiting]);
        expect(jektsAwaitingYou([waiting, turn({ broadcast: { recipients: 3 } })], none, named(waiting))).toEqual([]);
    });

    it("is not one that only informs: sensitive from a proven sender, or a lower tier", () => {
        for (const informs of [jekt({ escalate: "none" }), jekt({ escalate: undefined }), jekt({ tier: "coord" })]) {
            expect(jektsAwaitingYou([informs], none, named(informs))).toEqual([]);
        }
    });

    it("is not the agent's own outgoing echo", () => {
        const echo = jekt({ direction: "outgoing" });
        expect(jektsAwaitingYou([echo], none, named(echo))).toEqual([]);
        expect(unnamedBySrv([echo], none, none)).toEqual([]);
    });

    it("lists the ones after the person's last message, oldest first", () => {
        const [old, a, b] = [jekt(), jekt(), jekt()];
        expect(jektsAwaitingYou([old, user(), a, text(), b], none, named(old, a, b))).toEqual([a, b]);
    });

    it("dates a held jekt by when it was delivered, not when it was sent", () => {
        expect(deliveredAt(jekt({ timestamp: 5_000, heldForSecs: 10 }))).toBe(15_000);
    });

    it("leaves out what the person dismissed, by the sender's message id", () => {
        const a = jekt({ msgId: "keep" });
        const b = jekt({ msgId: "gone" });
        expect(jektsAwaitingYou([a, b], new Set(["gone"]), named(a, b))).toEqual([a]);
        expect(dismissalKey(jekt({ msgId: "", id: "node-7" }))).toBe("node-7");
    });

    it("asks srv about a live one it has not named, and about nothing it has, or that is history", () => {
        const [mine, led, raised, old] = [jekt(), jekt(), jekt(), jekt({ replayed: true })];
        expect(unnamedBySrv([mine, led, raised, old], named(raised), named(led))).toEqual([dismissalKey(mine)]);
        expect(unnamedBySrv([mine, user()], none, none)).toEqual([]);
    });
});
