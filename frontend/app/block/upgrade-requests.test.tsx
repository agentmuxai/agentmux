// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** An agent's request to upgrade AgentMux opens a prompt; the user's answer goes to srv. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import type { Component } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

const answer = vi.fn();
const list = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { AppUpgradeRequestsCommand: (...a: unknown[]) => list(...a) },
}));
vi.mock("@/util/app-api", () => ({
    getApi: () => ({ approvals: { decideUpgrade: (...a: unknown[]) => answer(...a) } }),
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
let onEvent: ((data: unknown) => void) | null = null;
vi.mock("@/app/store/mps", () => ({ onMuxEvent: (_: string, f: (d: unknown) => void) => (onEvent = f) }));
const opened: { comp: Component<any>; props: any }[] = [];
vi.mock("@/app/store/modalmodel", () => ({
    modalsModel: { openModal: (comp: Component<any>, props: any) => opened.push({ comp, props }) },
}));

import { startUpgradeRequests, upgradeRequests } from "./upgrade-requests";

const REQUEST = { id: "r1", agent: "QTest", reason: "0.59.27 fixes the send bug", version: "0.59.27", asked_ms: 1 };

afterEach(() => cleanup());

describe("agents' upgrade requests", () => {
    it("open one prompt per request, and the answer goes to srv", async () => {
        list.mockResolvedValue({ requests: [] });
        startUpgradeRequests();
        onEvent!({ requests: [REQUEST] });
        onEvent!({ requests: [REQUEST] });
        await Promise.resolve();
        expect(opened).toHaveLength(1);
        expect(upgradeRequests()).toEqual([REQUEST]);

        const close = vi.fn();
        const { comp: Prompt, props } = opened[0];
        render(() => <Prompt {...props} close={close} />);
        expect(screen.getByText("QTest asks to upgrade AgentMux to 0.59.27")).toBeTruthy();
        expect(screen.getByText("0.59.27 fixes the send bug")).toBeTruthy();

        answer.mockResolvedValue(undefined);
        fireEvent.click(screen.getByRole("button", { name: "Later" }));
        await Promise.resolve();
        // Through the host, for the version the prompt showed.
        expect(answer).toHaveBeenCalledWith("r1", "0.59.27", false);
    });

    it("Upgrade now accepts, and a request answered elsewhere closes its prompt", async () => {
        onEvent!({ requests: [{ ...REQUEST, id: "r2" }] });
        await Promise.resolve();
        const { comp: Prompt, props } = opened[opened.length - 1];
        const close = vi.fn();
        render(() => <Prompt {...props} close={close} />);
        answer.mockResolvedValue(undefined);
        fireEvent.click(screen.getByRole("button", { name: "Upgrade now" }));
        await Promise.resolve();
        expect(answer).toHaveBeenLastCalledWith("r2", "0.59.27", true);

        onEvent!({ requests: [] });
        await Promise.resolve();
        expect(close).toHaveBeenCalled();
    });

    it("an answer srv refuses closes the prompt when srv no longer has the request, and keeps it with the reason when it has", async () => {
        const request = { ...REQUEST, id: "r3" };
        onEvent!({ requests: [request] });
        await Promise.resolve();
        const { comp: Prompt, props } = opened[opened.length - 1];
        const close = vi.fn();
        render(() => <Prompt {...props} close={close} />);

        list.mockResolvedValue({ requests: [request] });
        answer.mockRejectedValue(new Error("srv is busy"));
        fireEvent.click(screen.getByRole("button", { name: "Later" }));
        expect(await screen.findByText("srv is busy")).toBeTruthy();
        expect(close).not.toHaveBeenCalled();

        // srv restarted: it holds no request any more, and says so to every answer.
        list.mockResolvedValue({ requests: [] });
        answer.mockRejectedValue(new Error("that upgrade request was already answered"));
        fireEvent.click(screen.getByRole("button", { name: "Upgrade now" }));
        await vi.waitFor(() => expect(close).toHaveBeenCalled());
        expect(upgradeRequests()).toEqual([]);
    });
});
