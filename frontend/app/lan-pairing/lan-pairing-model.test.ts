// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import type { LanInstance } from "@/types/rpc/LanInstance";
import { askable, attentionCount, clock, groupedCode, isCodeComplete, pairingLabel, secondsLeft } from "./lan-pairing-model";
import type { PairingList, PairSession } from "./lan-pairing-state";

const list = (over: Partial<PairingList> = {}): PairingList => ({ me: { install_id: "amx-me", person_id: "loc:1", name: "Sam" }, sessions: [], pairings: [], refusals: [], legacy: [], ...over });
const peer = (install_id: string): LanInstance => ({ install_id, hostname: install_id } as unknown as LanInstance);
const session = (over: Partial<PairSession>): PairSession => ({ sid: "s", role: "asked", phase: "hello", install_id: "amx-a", person_id: "", name: "", host: "", same_account: false, mode: "type", code: null, tries_left: 3, my_relation: null, their_relation: null, failed: null, expires_at: 0, ...over });

describe("the pairing model", () => {
    it("names a machine by the person's nickname, then the name it shows, then its host", () => {
        expect(pairingLabel({ nickname: "mine", name: "Pat", host: "h", install_id: "i" })).toBe("mine");
        expect(pairingLabel({ nickname: "", name: "Pat", host: "h", install_id: "i" })).toBe("Pat");
        expect(pairingLabel({ nickname: "", name: "", host: "h", install_id: "i" })).toBe("h");
    });

    it("offers a machine that announces an install, is not this one, not paired and not in a session, once", () => {
        const l = list({ pairings: [{ install_id: "amx-paired" } as never], sessions: [session({ install_id: "amx-busy", phase: "code" })] });
        const ids = ["amx-me", "amx-paired", "amx-busy", "", "amx-new", "amx-new"].map(peer);
        expect(askable(ids, l).map((p) => p.install_id)).toEqual(["amx-new"]);
    });

    it("offers a machine again once its session failed", () => {
        expect(askable([peer("amx-a")], list({ sessions: [session({ phase: "failed" })] })).map((p) => p.install_id)).toEqual(["amx-a"]);
    });

    it("counts what needs the person: requests, open sessions and machines waiting to be confirmed", () => {
        const l = list({ sessions: [session({}), session({ sid: "t", role: "asking", phase: "code" }), session({ sid: "u", phase: "failed" })], legacy: [{ install_id: "amx-old" } as never] });
        expect(attentionCount(l)).toBe(3);
    });

    it("reads a code as two groups and knows when a typed one could be right", () => {
        expect(groupedCode("048213")).toBe("048 213");
        expect(isCodeComplete("048-213")).toBe(true);
        expect(isCodeComplete("04821")).toBe(false);
        expect(clock(65)).toBe("1:05");
        expect(secondsLeft(100, 160)).toBe(0);
        expect(secondsLeft(200, 160)).toBe(40);
    });
});
