// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The one-time foreman offer (SPEC_FOREMAN_PANE_2026_12_24.md §4): whom it is offered to, both answers, and that it is asked once. */

import type { AgentDefinition } from "@/app/store/rpc-api";
import type { AgentSeat } from "@/types/rpc/AgentSeat";
import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const listAgents = vi.fn();
const setSeat = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListAgentDefinitionsCommand: (...args: unknown[]) => listAgents(...args),
        AgentSetSeatCommand: (...args: unknown[]) => setSeat(...args),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
// Settings have loaded: until then nothing is offered.
vi.mock("@/app/store/config-signals", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/config-signals")>()),
    fullConfigAtom: () => ({}),
}));
const [stored, setStored] = createSignal<string | undefined>(undefined);
vi.mock("@/app/store/ui-pref", () => ({
    getSettingPref: () => stored(),
    setSettingPref: (_key: string, value: string) => setStored(value),
}));

import { ForemanOfferFor, foremanOfferFor } from "./ForemanOffer";

const agent = (id: string, seat?: Partial<AgentSeat>, created_at = 1, is_seeded = 0) =>
    ({ id, name: id.toUpperCase(), is_seeded, created_at, seat: seat && { set_at_ms: 5, ...seat } }) as unknown as AgentDefinition;

describe("foremanOfferFor", () => {
    it("offers nothing with one agent, whatever its seat", () => {
        expect(foremanOfferFor([agent("a")])).toBeNull();
        expect(foremanOfferFor([agent("a", { role: "leader" }), agent("tpl", undefined, 1, 1)])).toBeNull();
    });

    it("offers the older of two agents with no seats", () => {
        expect(foremanOfferFor([agent("new", undefined, 20), agent("old", undefined, 10)])).toBe("old");
    });

    it("does not count a worker an agent spawned", () => {
        const spawned = agent("w", { role: "worker", lead: "a", set_at_ms: 0 });
        expect(foremanOfferFor([agent("a"), spawned])).toBeNull();
    });

    it("offers the one leader with no lead above it", () => {
        const agents = [agent("a", { role: "worker", lead: "b" }), agent("b", { role: "leader" }), agent("c", { role: "leader", lead: "b" })];
        expect(foremanOfferFor(agents)).toBe("b");
    });

    it("offers nothing when it would have to choose", () => {
        expect(foremanOfferFor([agent("a", { role: "leader" }), agent("b", { role: "leader" })])).toBeNull();
        expect(foremanOfferFor([agent("a"), agent("b"), agent("c")])).toBeNull();
    });

    it("offers nothing once there is a foreman", () => {
        expect(foremanOfferFor([agent("a", { role: "leader" }), agent("b", { role: "foreman" })])).toBeNull();
    });
});

describe("ForemanOfferFor", () => {
    beforeEach(() => {
        setStored(undefined);
        listAgents.mockReset();
        setSeat.mockReset();
        listAgents.mockResolvedValue([agent("a", { role: "leader", qualifier: "product", area: "panes" }), agent("b", { role: "worker", lead: "a" })]);
        setSeat.mockResolvedValue({ seat: null });
    });
    afterEach(() => cleanup());

    const offerIn = (agentId: string, seat?: unknown) => render(() => <ForemanOfferFor meta={{ agentId, "agent:seat": seat }} />);
    const question = () => screen.queryByText("Make A your foreman?");

    it("makes the agent the foreman, keeping the rest of its seat, and does not ask again", async () => {
        offerIn("a", { role: "leader" });
        fireEvent.click(await screen.findByRole("button", { name: "Make foreman" }));
        await waitFor(() =>
            expect(setSeat).toHaveBeenCalledWith({}, { agent_id: "a", seat: { role: "foreman", qualifier: "product", area: "panes", lane: undefined } })
        );
        await waitFor(() => expect(stored()).toBe("answered"));
        expect(question()).toBeNull();
    });

    it("goes for good on Not now, setting no seat", async () => {
        offerIn("a", { role: "leader" });
        fireEvent.click(await screen.findByRole("button", { name: "Not now" }));
        expect(stored()).toBe("answered");
        expect(question()).toBeNull();
        expect(setSeat).not.toHaveBeenCalled();
    });

    it("stays, saying why, when srv refuses", async () => {
        setSeat.mockRejectedValue(new Error("agent.setSeat: C is already the foreman"));
        offerIn("a", { role: "leader" });
        fireEvent.click(await screen.findByRole("button", { name: "Make foreman" }));
        expect((await screen.findByRole("alert")).textContent).toBe("C is already the foreman");
        expect(question()).not.toBeNull();
        expect(stored()).toBeUndefined();
    });

    it("is in that agent's pane only", async () => {
        offerIn("b");
        await waitFor(() => expect(listAgents).toHaveBeenCalled());
        expect(question()).toBeNull();
    });

    it("asks for no roster in a pane whose agent could not be offered it", () => {
        offerIn("b", { role: "worker" });
        offerIn("c", { role: "leader", lead: { id: "a" } });
        expect(listAgents).not.toHaveBeenCalled();
    });
});
