// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type Handler = (event: MuxEvent) => void;
const handlers = new Map<string, Handler>();
vi.mock("@/app/store/mps", async () => {
    const { isNoPayloadMuxEvent } = await vi.importActual<typeof import("@/app/store/mps-events.generated")>("@/app/store/mps-events.generated");
    const mock = {
        muxEventSubscribe: (...subs: { eventType: string; handler: Handler }[]) => {
            for (const s of subs) handlers.set(s.eventType, s.handler);
            return () => {};
        },
    };
    // As the real onMuxEvent: a typed subscription is a muxEventSubscribe whose handler gets the data.
    const onMuxEvent = (eventType: string, handler: (data: unknown, event: unknown) => void, scope?: string) =>
        (mock.muxEventSubscribe as (sub: unknown) => () => void)({ eventType, scope, handler: (e: any) => { if (e?.data != null) handler(e.data, e); else if (isNoPayloadMuxEvent(eventType)) handler(null, e); } } as any);
    return { ...mock, onMuxEvent };
});
let resolveHistory: Array<(events: MuxEvent[]) => void> = [];
const keepCommand = vi.fn();
const nowCommand = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        EventReadHistoryCommand: () => new Promise<MuxEvent[]>((r) => resolveHistory.push(r)),
        AgentShutdownKeepCommand: (...a: unknown[]) => keepCommand(...a),
        AgentShutdownNowCommand: (...a: unknown[]) => nowCommand(...a),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
const tone = vi.fn();
vi.mock("@/app/notification/sound/sound-service", () => ({ playShutdownPendingTone: () => tone() }));

import { ShutdownPendingBanner } from "./ShutdownPendingBanner";
import type { MuxEvent } from "@/types/rpc/MuxEvent";

const flush = () => new Promise((r) => setTimeout(r, 0));

const pending = (id: string) =>
    ({
        event: "agent:shutdown-pending",
        data: { request_id: id, block_id: "b1", by: "Korp", via: "ClosePane", reason: "stuck", deadline_ms: Date.now() + 15_000 },
    }) as unknown as MuxEvent;
const cleared = (id: string) =>
    ({ event: "agent:shutdown-pending-cleared", data: { request_id: id, outcome: "kept_by_user" } }) as unknown as MuxEvent;

describe("ShutdownPendingBanner (SPEC_AGENT_SELF_QUIT §6.5)", () => {
    beforeEach(() => {
        handlers.clear();
        resolveHistory = [];
        vi.clearAllMocks();
    });
    afterEach(cleanup);

    const mount = () => render(() => <ShutdownPendingBanner blockId="b1" agentId="camper" agentName="Camper" />);

    it("shows the live request with a countdown and chimes", () => {
        mount();
        handlers.get("agent:shutdown-pending")!(pending("r1"));
        expect(screen.getByText(/Korp asked to close Camper: stuck\. Closing in 1[45] s\./)).toBeTruthy();
        expect(tone).toHaveBeenCalledTimes(1);
    });

    it("marks itself for the person, so an agent's UI click, query and key presses leave it alone", () => {
        const { container } = mount();
        handlers.get("agent:shutdown-pending")!(pending("r1"));
        expect(container.querySelector(".pane-row")?.hasAttribute("data-operator-only")).toBe(true);
    });

    it("shows the reason as text: markup in it creates no element", () => {
        const { container } = mount();
        const hostile = pending("r1");
        (hostile.data as Record<string, unknown>).reason = "retire <b>QTimer</b></text><img src=x onerror=alert(1)>";
        handlers.get("agent:shutdown-pending")!(hostile);
        expect(screen.getByText(/retire <b>QTimer<\/b><\/text><img src=x onerror=alert\(1\)>\./)).toBeTruthy();
        expect(container.querySelector("b, img")).toBeNull();
    });

    it("shows srv's hidden-reason text as given", () => {
        mount();
        const hidden = pending("r1");
        (hidden.data as Record<string, unknown>).reason = "Reason hidden: it looks sensitive.";
        handlers.get("agent:shutdown-pending")!(hidden);
        expect(screen.getByText(/Korp asked to close Camper: Reason hidden: it looks sensitive\./)).toBeTruthy();
    });

    it("a pane opened mid-countdown shows it from history, without a chime", async () => {
        mount();
        resolveHistory[0]([pending("r1")]);
        resolveHistory[1]([]);
        await flush();
        expect(screen.queryByText(/Korp asked to close Camper/)).toBeTruthy();
        expect(tone).not.toHaveBeenCalled();
    });

    it("a history replay that lands after a live -cleared doesn't bring the banner back", async () => {
        mount();
        handlers.get("agent:shutdown-pending")!(pending("r1"));
        handlers.get("agent:shutdown-pending-cleared")!(cleared("r1"));
        expect(screen.queryByText(/Korp asked/)).toBeNull();
        // The stale replay resolves now, still saying r1 is pending.
        resolveHistory[0]([pending("r1")]);
        resolveHistory[1]([]);
        await flush();
        expect(screen.queryByText(/Korp asked/)).toBeNull();
    });

    it("Keep running asks srv once and hides the banner once kept", async () => {
        keepCommand.mockResolvedValue({ outcome: "kept_by_user" });
        mount();
        handlers.get("agent:shutdown-pending")!(pending("r1"));
        const button = screen.getByText("Keep running");
        fireEvent.click(button);
        fireEvent.click(button);
        expect(keepCommand).toHaveBeenCalledTimes(1);
        expect(keepCommand.mock.calls[0][1]).toEqual({ blockid: "b1", request_id: "r1" });
        await flush();
        expect(screen.queryByText(/Korp asked/)).toBeNull();
    });

    it("Close now asks srv once, and neither button works while it is asked", async () => {
        nowCommand.mockResolvedValue({ outcome: "closed_now" });
        mount();
        handlers.get("agent:shutdown-pending")!(pending("r1"));
        const button = screen.getByText("Close now");
        fireEvent.click(button);
        fireEvent.click(screen.getByText("Keep running"));
        expect(nowCommand).toHaveBeenCalledTimes(1);
        expect(nowCommand.mock.calls[0][1]).toEqual({ blockid: "b1", request_id: "r1" });
        expect(keepCommand).not.toHaveBeenCalled();
        await flush();
        // srv's cleared event settles the banner; until it comes, the button says so.
        expect(screen.getByText("Closing…")).toBeTruthy();
    });

    it("a Close now that is too late lets the buttons work again", async () => {
        nowCommand.mockResolvedValue({ outcome: "too_late" });
        mount();
        handlers.get("agent:shutdown-pending")!(pending("r1"));
        fireEvent.click(screen.getByText("Close now"));
        await flush();
        expect(screen.getByText("Close now")).toBeTruthy();
    });

    it("a Keep running that did not get through says so while the countdown goes on", async () => {
        keepCommand.mockRejectedValue(new Error("the backend went away"));
        mount();
        handlers.get("agent:shutdown-pending")!(pending("r1"));
        fireEvent.click(screen.getByText("Keep running"));
        await flush();
        expect(screen.getByText(/Closing in 1[45] s\. “Keep running” didn't go through\. Press it again\. \(the backend went away\)/)).toBeTruthy();
        // The next press takes the line down while it is out.
        keepCommand.mockReturnValue(new Promise(() => {}));
        fireEvent.click(screen.getByText("Keep running"));
        expect(screen.queryByText(/didn't go through/)).toBeNull();
    });

    it("waits a few seconds for Keep running, then says there is no answer yet", async () => {
        keepCommand.mockRejectedValue(new Error("EC-TIME: timeout waiting for response"));
        mount();
        handlers.get("agent:shutdown-pending")!(pending("r1"));
        fireEvent.click(screen.getByText("Keep running"));
        await flush();
        // A hung server is given up on: the engine sets no limit unless the call asks for one.
        expect(keepCommand.mock.calls[0][2]).toEqual({ timeout: 5_000 });
        expect(screen.getByText(/No answer to “Keep running” yet\. Press it again\./)).toBeTruthy();
    });
});
