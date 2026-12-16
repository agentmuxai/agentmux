// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent's ask to move or forget a pin is a card in its own pane. The card says in plain words what is trusted now and what would
 * be trusted instead, and the person's click is the window's own answer (`pins.ask.answer`, by the ask's id and nothing else); the
 * card goes when srv's list no longer has the ask.
 */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const answer = vi.fn();
const list = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        PinsAskAnswerCommand: (...a: unknown[]) => answer(...a),
        PinsAsksCommand: (...a: unknown[]) => list(...a),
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
import { startPinAsks } from "./pin-ask-cards";

const MOVE = {
    id: "ask-1",
    change: "move",
    kind: "lan",
    agent_id: "opaz",
    channel: "",
    from: "aaaa1111",
    from_install: "charlie~2vb2zq00",
    to: "bbbb2222",
    to_install: "charlie~iavk4jc0",
    reason: "charlie now runs the stable install",
    agent: "Fenn",
    asker_id: "fenn",
    block_id: "b1",
    requested_ms: 1,
};
const FORGET = { ...MOVE, id: "ask-2", change: "forget", to: "", to_install: "" };

const cardOf = (blockId = "b1") => paneRequests.of(blockId).find((c) => c.source === "pin-ask");

beforeEach(async () => {
    list.mockResolvedValue({ asks: [] });
    startPinAsks();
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

describe("agents' asks to change a pin", () => {
    it("an ask is one card in the asking agent's pane that only the person can answer, and the same ask twice is still one", async () => {
        onEvent!({ asks: [MOVE] });
        onEvent!({ asks: [MOVE] });
        await Promise.resolve();
        expect(paneRequests.of("b1").filter((c) => c.source === "pin-ask")).toHaveLength(1);
        expect(cardOf()?.presentation).toBe("card");
        expect(cardOf()?.operatorOnly).toBe(true);
        expect(cardOf()?.summary).toBe("Fenn: move opaz");
    });

    it("a move says who asks, which name, what is trusted now and instead, and why", async () => {
        onEvent!({ asks: [MOVE] });
        await Promise.resolve();
        renderCard();
        expect(screen.getByLabelText("Fenn asks to change who is trusted as opaz")).toBeTruthy();
        expect(screen.getByTestId("pin-ask-now").textContent).toBe("Trusted now: key aaaa1111, from install charlie~2vb2zq00");
        expect(screen.getByTestId("pin-ask-after").textContent).toBe("Trusted instead: key bbbb2222, from install charlie~iavk4jc0");
        expect(screen.getByTestId("pin-ask-effect").textContent).toMatch(/opaz is trusted under the new key, and the old one stops being trusted/);
        expect(screen.getByTestId("pin-ask-reason").textContent).toBe("Fenn's reason: charlie now runs the stable install");
    });

    it("a forget says the next key shown for the name is trusted, so the person knows what it opens", async () => {
        onEvent!({ asks: [FORGET] });
        await Promise.resolve();
        renderCard();
        expect(screen.getByLabelText("Fenn asks AgentMux to forget opaz")).toBeTruthy();
        expect(screen.getByTestId("pin-ask-after").textContent).toMatch(/nothing \(the next key shown for opaz is trusted\)/);
        expect(screen.getByTestId("pin-ask-effect").textContent).toMatch(/trusts whichever one opaz shows next/);
    });

    it("a pin through the cloud is an install, and says so", async () => {
        onEvent!({ asks: [{ ...MOVE, kind: "wan", channel: "stable", from: "starpower~11111111", to: "starpower~22222222", from_install: "", to_install: "" }] });
        await Promise.resolve();
        renderCard();
        expect(screen.getByTestId("pin-ask-now").textContent).toBe("Trusted now: install starpower~11111111");
        expect(screen.getByTestId("pin-ask-after").textContent).toBe("Trusted instead: install starpower~22222222");
    });

    it("Allow is the window's answer for that ask's id and nothing else, and the card closes", async () => {
        onEvent!({ asks: [MOVE] });
        await Promise.resolve();
        const close = renderCard();
        answer.mockResolvedValue({ outcome: "changed" });
        fireEvent.click(screen.getByTestId("pin-ask-allow"));
        await vi.waitFor(() => expect(answer).toHaveBeenCalledWith(expect.anything(), { id: "ask-1", allow: true }));
        await vi.waitFor(() => expect(close).toHaveBeenCalledTimes(1));
    });

    it("Don't allow is the window's no for that ask, and the card closes", async () => {
        onEvent!({ asks: [MOVE] });
        await Promise.resolve();
        const close = renderCard();
        answer.mockResolvedValue({ outcome: "declined" });
        fireEvent.click(screen.getByTestId("pin-ask-decline"));
        await vi.waitFor(() => expect(answer).toHaveBeenCalledWith(expect.anything(), { id: "ask-1", allow: false }));
        await vi.waitFor(() => expect(close).toHaveBeenCalledTimes(1));
    });

    it("shows a failed answer and stays", async () => {
        onEvent!({ asks: [MOVE] });
        await Promise.resolve();
        const close = renderCard();
        answer.mockRejectedValue(new Error("the pin changed"));
        fireEvent.click(screen.getByTestId("pin-ask-allow"));
        expect(await screen.findByText("the pin changed")).toBeTruthy();
        expect(close).not.toHaveBeenCalled();
    });

    it("goes when srv's list no longer has the ask (answered in another window, replaced, or timed out)", async () => {
        onEvent!({ asks: [MOVE] });
        await Promise.resolve();
        expect(cardOf()).toBeDefined();
        onEvent!({ asks: [] });
        await Promise.resolve();
        expect(cardOf()).toBeUndefined();
    });

    it("a replaced ask has a new id: its old card goes and the new one shows what is asked now", async () => {
        onEvent!({ asks: [MOVE] });
        await Promise.resolve();
        onEvent!({ asks: [FORGET] });
        await Promise.resolve();
        expect(paneRequests.of("b1").filter((c) => c.source === "pin-ask")).toHaveLength(1);
        expect(cardOf()?.summary).toBe("Fenn: forget opaz");
    });
});

describe("the class of a pin ask", () => {
    it("is a Confirm card, because a pin decides which key may speak under a name", async () => {
        onEvent!({ asks: [MOVE] });
        await Promise.resolve();
        renderCard();
        const card = screen.getByTestId("pin-ask-card");
        expect(card.getAttribute("data-prompt-class")).toBe("confirm");
        expect(card.querySelector(".prompt-frame__label")?.textContent).toBe("Confirm");
        expect(screen.getByTestId("pin-ask-allow").className).toContain("ui-tone-danger");
    });
});
