// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent's proposal to add a service is a card in its own pane. The card says in plain words which service, which key, what it may
 * send and to whom, and the person's click is the window's own answer (`services.ask.answer`, by the proposal's id and nothing
 * else); the card goes when srv's list no longer has the proposal.
 */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const answer = vi.fn();
const list = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ServicesAskAnswerCommand: (...a: unknown[]) => answer(...a),
        ServicesAsksCommand: (...a: unknown[]) => list(...a),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
let onEvent: ((data: unknown) => void) | null = null;
vi.mock("@/app/store/mps", () => ({ onMuxEvent: (_: string, f: (d: unknown) => void) => (onEvent = f) }));
vi.mock("@/app/notification/waiting-for-you", () => ({ startWaitingForYou: () => {}, endWaitingForYou: () => {} }));
// The panes that exist, by id: a test deletes one by setting it to undefined.
const panes = new Map<string, ReturnType<typeof createSignal<object | undefined>>>();
const pane = (id: string) => {
    if (!panes.has(id)) panes.set(id, createSignal<object | undefined>({ oid: id }));
    return panes.get(id)!;
};
vi.mock("@/app/store/global", () => ({
    MOS: { getMuxObjectAtom: (key: string) => pane(key.replace("block:", ""))[0] },
}));

import { paneRequests } from "@/app/store/pane-requests";
import { startServiceAsks } from "./service-ask-cards";

const ASK = {
    id: "svc-1",
    name: "ci",
    key: "AAAA",
    key_id: "k1d2e3f4",
    kinds: ["info", "status"],
    max_tier: "info",
    to: ["*"],
    reason: "it posts our build results",
    agent: "Fenn",
    asker_id: "fenn",
    block_id: "b1",
    requested_ms: 1,
};

const cardOf = (blockId = "b1") => paneRequests.of(blockId).find((c) => c.source === "service-ask");

beforeEach(async () => {
    list.mockResolvedValue({ asks: [] });
    startServiceAsks();
    onEvent!({ asks: [] });
    await Promise.resolve();
});

afterEach(() => {
    cleanup();
    answer.mockReset();
});

function renderCard() {
    const card = cardOf()!;
    const close = vi.fn();
    const Card = card.Component;
    render(() => <Card {...card.props} close={close} />);
    return close;
}

describe("agents' proposals of a service", () => {
    it("a proposal is one card in the proposing agent's pane that only the person can answer, and the same one twice is still one", async () => {
        onEvent!({ asks: [ASK] });
        onEvent!({ asks: [ASK] });
        await Promise.resolve();
        expect(paneRequests.of("b1").filter((c) => c.source === "service-ask")).toHaveLength(1);
        expect(cardOf()?.presentation).toBe("card");
        expect(cardOf()?.operatorOnly).toBe(true);
        expect(cardOf()?.summary).toBe("Fenn: service ci");
    });

    it("says who proposes, which service and key, what it may send and to whom, and why", async () => {
        onEvent!({ asks: [ASK] });
        await Promise.resolve();
        renderCard();
        expect(screen.getByLabelText("Fenn proposes the service ci for your Jekt registry")).toBeTruthy();
        expect(screen.getByTestId("service-ask-key").textContent).toBe("Its key: k1d2e3f4");
        expect(screen.getByTestId("service-ask-sends").textContent).toBe("It may send: info, status");
        expect(screen.getByTestId("service-ask-to").textContent).toBe("It may send to: ANY agent on this machine");
        expect(screen.getByTestId("service-ask-to-any").tagName).toBe("STRONG");
        expect(screen.getByTestId("service-ask-effect").textContent).toMatch(/marked as coming from the service ci, at most as info messages/);
        expect(screen.getByTestId("service-ask-reason").textContent).toBe("Fenn's reason: it posts our build results");
    });

    it("names the agents a service may send to when it is not every agent", async () => {
        onEvent!({ asks: [{ ...ASK, to: ["opaz", "parlo"] }] });
        await Promise.resolve();
        renderCard();
        expect(screen.getByTestId("service-ask-to").textContent).toBe("It may send to: opaz, parlo");
        expect(screen.queryByTestId("service-ask-to-any")).toBeNull();
    });

    it("Allow is the window's answer for that proposal's id and nothing else, and the card closes", async () => {
        onEvent!({ asks: [ASK] });
        await Promise.resolve();
        const close = renderCard();
        answer.mockResolvedValue({ outcome: "added" });
        fireEvent.click(screen.getByTestId("service-ask-allow"));
        await vi.waitFor(() => expect(answer).toHaveBeenCalledWith(expect.anything(), { id: "svc-1", allow: true }));
        await vi.waitFor(() => expect(close).toHaveBeenCalledTimes(1));
    });

    it("Don't allow is the window's no for that proposal, and the card closes", async () => {
        onEvent!({ asks: [ASK] });
        await Promise.resolve();
        const close = renderCard();
        answer.mockResolvedValue({ outcome: "declined" });
        fireEvent.click(screen.getByTestId("service-ask-decline"));
        await vi.waitFor(() => expect(answer).toHaveBeenCalledWith(expect.anything(), { id: "svc-1", allow: false }));
        await vi.waitFor(() => expect(close).toHaveBeenCalledTimes(1));
    });

    it("shows a failed answer and stays", async () => {
        onEvent!({ asks: [ASK] });
        await Promise.resolve();
        const close = renderCard();
        answer.mockRejectedValue(new Error("services: the registry file was not made by this install"));
        fireEvent.click(screen.getByTestId("service-ask-allow"));
        await vi.waitFor(() => expect(screen.getByRole("alert").textContent).toMatch(/not made by this install/));
        expect(close).not.toHaveBeenCalled();
    });

    it("the card goes when srv's list no longer has the proposal", async () => {
        onEvent!({ asks: [ASK] });
        await Promise.resolve();
        expect(cardOf()).toBeTruthy();
        onEvent!({ asks: [] });
        await Promise.resolve();
        expect(cardOf()).toBeUndefined();
    });
});
