// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type Handler = (event: MuxEvent) => void;
const handlers = new Map<string, Handler>();
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (eventType: string, handler: (data: unknown) => void) => {
        handlers.set(eventType, (e: any) => {
            if (e?.data != null) handler(e.data);
        });
        return () => handlers.delete(eventType);
    },
}));
const reconnected = new Set<() => void>();
vi.mock("@/app/store/domain-store", () => ({
    onReconnectRefresh: (refresh: () => void) => {
        reconnected.add(refresh);
        return () => reconnected.delete(refresh);
    },
}));
let resolveHistory: Array<(events: MuxEvent[]) => void> = [];
const decide = vi.fn();
const seen = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        EventReadHistoryCommand: () => new Promise<MuxEvent[]>((r) => resolveHistory.push(r)),
        SensitiveDecideCommand: (...a: unknown[]) => decide(...a),
        SensitiveSeenCommand: (...a: unknown[]) => seen(...a),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
const tone = vi.fn();
vi.mock("@/app/notification/sound/sound-service", () => ({ playShutdownPendingTone: () => tone() }));

import { SensitiveBanner } from "./SensitiveBanner";
import { CHIME_DELAY_MS } from "./sensitive-pending";
import type { MuxEvent } from "@/types/rpc/MuxEvent";

const flush = () => new Promise((r) => setTimeout(r, 0));
const afterChimeDelay = () => new Promise((r) => setTimeout(r, CHIME_DELAY_MS + 100));

/** Moves the banner's clock on, past the moment in which "do it now" waits for the rows to settle. */
let clock = 0;
const later = (ms = 1000) => void (clock += ms);

const pending = (id: string, over: Record<string, unknown> = {}) =>
    ({
        event: "sensitive:pending",
        data: {
            request_id: id,
            op: "upgrade",
            summary: "upgrade AgentMux (version 0.61.0)",
            cancel_label: "Don't upgrade",
            now_label: "Upgrade now",
            requester: "Parlo",
            approver: "Camper",
            deadline_ms: Date.now() + 30_000,
            opened_ms: Date.now(),
            status: "pending",
            ...over,
        },
    }) as unknown as MuxEvent;
const cleared = (id: string) => ({ event: "sensitive:cleared", data: { request_id: id, outcome: "vetoed" } }) as unknown as MuxEvent;
const unknown = (id: string, open = true, text = `An agent asked to ${id}. AgentMux can't say whether it happened.`) =>
    ({ event: "sensitive:unknown", data: { request_id: id, text, open } }) as unknown as MuxEvent;

describe("SensitiveBanner (SPEC_SUPER_AGENT §5)", () => {
    beforeEach(() => {
        handlers.clear();
        resolveHistory = [];
        vi.clearAllMocks();
        clock = 0;
        vi.spyOn(performance, "now").mockImplementation(() => clock);
    });
    afterEach(() => {
        cleanup();
        vi.mocked(performance.now).mockRestore();
    });

    it("shows the countdown with who asked and who approved, and chimes once for two panes", async () => {
        render(() => (
            <>
                <SensitiveBanner />
                <SensitiveBanner />
            </>
        ));
        handlers.get("sensitive:pending")!(pending("r1"));
        expect(screen.getAllByText(/Parlo asked: upgrade AgentMux \(version 0\.61\.0\)\. Approved by Camper\. Starts in (29|30|31) s\./)).toHaveLength(2);
        await afterChimeDelay();
        expect(tone).toHaveBeenCalledTimes(1);
    });

    it("marks itself for the person, so an agent's UI click, query and key presses leave it alone", () => {
        const { container } = render(() => <SensitiveBanner />);
        handlers.get("sensitive:pending")!(pending("r1"));
        expect(container.querySelector(".pane-row")?.hasAttribute("data-operator-only")).toBe(true);
    });

    it("shows srv's words as text: markup in them creates no element", () => {
        const { container } = render(() => <SensitiveBanner />);
        handlers.get("sensitive:pending")!(pending("r1", { summary: "x <b>y</b><img src=x onerror=alert(1)>" }));
        expect(screen.getByText(/x <b>y<\/b><img src=x onerror=alert\(1\)>/)).toBeTruthy();
        expect(container.querySelector("b, img")).toBeNull();
    });

    it("says when no super agent reviewed it", () => {
        render(() => <SensitiveBanner />);
        handlers.get("sensitive:pending")!(pending("r1", { approver: undefined }));
        expect(screen.getByText(/No super agent reviewed this\./)).toBeTruthy();
    });

    it("a countdown already past its deadline, replayed on connect, is not shown or sounded", async () => {
        render(() => <SensitiveBanner />);
        handlers.get("sensitive:pending")!(pending("old", { deadline_ms: Date.now() - 1000 }));
        await afterChimeDelay();
        expect(screen.queryByText(/Parlo asked/)).toBeNull();
        expect(tone).not.toHaveBeenCalled();
    });

    it("a replayed countdown whose clear follows right behind it stays silent", async () => {
        render(() => <SensitiveBanner />);
        handlers.get("sensitive:pending")!(pending("r1"));
        handlers.get("sensitive:cleared")!(cleared("r1"));
        await afterChimeDelay();
        expect(tone).not.toHaveBeenCalled();
    });

    it("a countdown replayed on connect, begun a while ago and still running, is shown but not sounded", async () => {
        render(() => <SensitiveBanner />);
        handlers.get("sensitive:pending")!(pending("r1", { opened_ms: Date.now() - 20_000 }));
        await afterChimeDelay();
        expect(screen.queryByText(/Parlo asked/)).toBeTruthy();
        expect(tone).not.toHaveBeenCalled();
    });

    it("a history read that lands after the last banner went doesn't touch the next one", async () => {
        const first = render(() => <SensitiveBanner />);
        first.unmount();
        render(() => <SensitiveBanner />);
        handlers.get("sensitive:pending")!(pending("r2"));
        handlers.get("sensitive:cleared")!(cleared("r2"));
        // The first banner's history read, answered late, still lists r2 as pending.
        resolveHistory[0]([pending("r2")]);
        resolveHistory[1]([]);
        await flush();
        expect(screen.queryByText(/Parlo asked/)).toBeNull();
    });

    it("a clear that arrives first keeps its countdown from showing", () => {
        render(() => <SensitiveBanner />);
        handlers.get("sensitive:cleared")!(cleared("r1"));
        handlers.get("sensitive:pending")!(pending("r1"));
        expect(screen.queryByText(/Parlo asked/)).toBeNull();
    });

    it("a cleared countdown goes away", () => {
        render(() => <SensitiveBanner />);
        handlers.get("sensitive:pending")!(pending("r1"));
        handlers.get("sensitive:cleared")!(cleared("r1"));
        expect(screen.queryByText(/Parlo asked/)).toBeNull();
    });

    it("a pane opened mid-countdown shows every open countdown from history, without a chime", async () => {
        render(() => <SensitiveBanner />);
        resolveHistory[0]([pending("r1", { summary: "first thing" }), pending("r2", { summary: "second thing" })]);
        resolveHistory[1]([cleared("r2")]);
        await flush();
        expect(screen.queryByText(/first thing/)).toBeTruthy();
        expect(screen.queryByText(/second thing/)).toBeNull();
        expect(tone).not.toHaveBeenCalled();
    });

    it("a live event while history loads doesn't cost the countdowns it didn't mention", async () => {
        render(() => <SensitiveBanner />);
        handlers.get("sensitive:pending")!(pending("r2", { summary: "second thing" }));
        handlers.get("sensitive:cleared")!(cleared("r2"));
        resolveHistory[0]([pending("r1", { summary: "first thing" }), pending("r2", { summary: "second thing" })]);
        resolveHistory[1]([]);
        await flush();
        expect(screen.queryByText(/first thing/)).toBeTruthy();
        expect(screen.queryByText(/second thing/), "cleared live, not brought back by the replay").toBeNull();
    });

    it("Don't upgrade asks srv once, and the row stays in every pane, without buttons, until the veto is recorded", async () => {
        decide.mockResolvedValue({ outcome: "vetoed" });
        render(() => (
            <>
                <SensitiveBanner />
                <SensitiveBanner />
            </>
        ));
        handlers.get("sensitive:pending")!(pending("r1"));
        const button = screen.getAllByText("Don't upgrade")[0];
        fireEvent.click(button);
        fireEvent.click(button);
        expect(decide).toHaveBeenCalledTimes(1);
        expect(decide.mock.calls[0][1]).toEqual({ request_id: "r1", decision: "veto" });
        handlers.get("sensitive:pending")!(pending("r1", { status: "vetoed" }));
        await flush();
        const rows = screen.getAllByText(/^Vetoed by you, being recorded: upgrade AgentMux/);
        expect(rows).toHaveLength(2);
        rows.forEach((row) => expect(row.closest(".pane-row--wrap"), "its words are never cut off").toBeTruthy());
        expect(screen.queryAllByRole("button")).toEqual([]);
        handlers.get("sensitive:cleared")!(cleared("r1"));
        expect(screen.queryByText(/being recorded/)).toBeNull();
    });

    it("while one veto waits for srv, another countdown can be vetoed", async () => {
        decide.mockReturnValue(new Promise(() => {}));
        render(() => <SensitiveBanner />);
        handlers.get("sensitive:pending")!(pending("r1"));
        handlers.get("sensitive:pending")!(pending("r2"));
        // Looked up each time: a press draws the buttons anew.
        const stops = () => screen.getAllByText("Don't upgrade").map((label) => label.closest("button")!);
        fireEvent.click(stops()[0]);
        expect(stops().map((b) => b.disabled)).toEqual([true, false]);
        fireEvent.click(stops()[1]);
        expect(decide.mock.calls.map((c) => c[1])).toEqual([
            { request_id: "r1", decision: "veto" },
            { request_id: "r2", decision: "veto" },
        ]);
    });

    it("a press that comes too late doesn't take away the row of a veto still being recorded", async () => {
        decide.mockResolvedValue({ outcome: "too_late" });
        render(() => <SensitiveBanner />);
        handlers.get("sensitive:pending")!(pending("r1"));
        later();
        fireEvent.click(screen.getByText("Upgrade now"));
        handlers.get("sensitive:pending")!(pending("r1", { status: "vetoed" }));
        await flush();
        expect(screen.queryByText(/being recorded/)).toBeTruthy();
    });

    it("a veto still being recorded outlasts the deadline, makes no sound, and goes when another srv may have taken over", async () => {
        render(() => <SensitiveBanner />);
        handlers.get("sensitive:pending")!(pending("r1", { status: "vetoed", deadline_ms: Date.now() - 60_000 }));
        await afterChimeDelay();
        expect(screen.queryByText(/being recorded/)).toBeTruthy();
        expect(tone).not.toHaveBeenCalled();
        reconnected.forEach((refresh) => refresh());
        expect(screen.queryByText(/being recorded/)).toBeNull();
    });

    it("one that srv says is too late to veto goes", async () => {
        decide.mockResolvedValue({ outcome: "too_late" });
        render(() => <SensitiveBanner />);
        handlers.get("sensitive:pending")!(pending("r1"));
        fireEvent.click(screen.getByText("Don't upgrade"));
        await flush();
        expect(screen.queryByText(/Parlo asked/)).toBeNull();
    });

    it("Upgrade now asks srv to skip the wait and leaves the banner to the clear event", async () => {
        decide.mockResolvedValue({ outcome: "approved_now" });
        render(() => <SensitiveBanner />);
        handlers.get("sensitive:pending")!(pending("r1"));
        later();
        fireEvent.click(screen.getByText("Upgrade now"));
        expect(decide.mock.calls[0][1]).toEqual({ request_id: "r1", decision: "approve_now" });
        await flush();
        expect(screen.queryByText(/Parlo asked/)).toBeTruthy();
    });

    describe("a row that goes or shrinks moves the ones above it under the person's mouse", () => {
        const press = (label: string) => fireEvent.click(screen.getAllByText(label)[0]);
        const asked = () => decide.mock.calls.map((c) => c[1]);

        it("the second click on the lower Upgrade now doesn't press the upper one's, and a later click does", async () => {
            decide.mockResolvedValue({ outcome: "approved_now" });
            render(() => <SensitiveBanner />);
            handlers.get("sensitive:pending")!(pending("upper"));
            handlers.get("sensitive:pending")!(pending("lower"));
            later();
            fireEvent.click(screen.getAllByText("Upgrade now")[1]);
            handlers.get("sensitive:cleared")!(cleared("lower"));
            await flush();
            press("Upgrade now");
            expect(asked()).toEqual([{ request_id: "lower", decision: "approve_now" }]);
            later();
            press("Upgrade now");
            expect(asked()[1]).toEqual({ request_id: "upper", decision: "approve_now" });
        });

        it("Don't upgrade works at once", () => {
            decide.mockResolvedValue({ outcome: "vetoed" });
            render(() => <SensitiveBanner />);
            handlers.get("sensitive:pending")!(pending("upper"));
            handlers.get("sensitive:pending")!(pending("lower"));
            later();
            handlers.get("sensitive:cleared")!(cleared("lower"));
            press("Don't upgrade");
            expect(asked()).toEqual([{ request_id: "upper", decision: "veto" }]);
        });

        it.each([
            ["a countdown is added", () => handlers.get("sensitive:pending")!(pending("lower"))],
            ["one loses its buttons to a veto", () => handlers.get("sensitive:pending")!(pending("other", { status: "vetoed" }))],
            ["a note goes", () => handlers.get("sensitive:unknown")!(unknown("note", false))],
        ])("Upgrade now also waits when %s", (_what, change) => {
            decide.mockResolvedValue({ outcome: "approved_now" });
            render(() => <SensitiveBanner />);
            handlers.get("sensitive:pending")!(pending("upper"));
            handlers.get("sensitive:pending")!(pending("other"));
            handlers.get("sensitive:unknown")!(unknown("note"));
            later();
            change();
            press("Upgrade now");
            expect(asked()).toEqual([]);
        });

        it("srv saying again what is shown doesn't make Upgrade now wait", () => {
            decide.mockResolvedValue({ outcome: "approved_now" });
            render(() => <SensitiveBanner />);
            handlers.get("sensitive:pending")!(pending("r1"));
            later();
            handlers.get("sensitive:pending")!(pending("r1"));
            press("Upgrade now");
            expect(asked()).toHaveLength(1);
        });
    });

    it("an operation that may have happened is said until the person has seen it, and only the person can answer", async () => {
        seen.mockRejectedValueOnce(new Error("offline")).mockResolvedValue(null);
        const quiet = vi.spyOn(console, "error").mockImplementation(() => {});
        const { container } = render(() => <SensitiveBanner />);
        handlers.get("sensitive:unknown")!(unknown("upgrade"));
        expect(container.querySelectorAll(".pane-row[data-operator-only]").length).toBe(1);
        const button = () => screen.getByRole("button", { name: "Don't show this again" });
        expect(button().textContent).toContain("Got it");
        fireEvent.click(button());
        await flush();
        expect(screen.getByText(/can't say whether it happened/), "it stays while srv doesn't know").toBeTruthy();
        fireEvent.click(button());
        await flush();
        expect(seen).toHaveBeenLastCalledWith({}, { request_id: "upgrade" });
        handlers.get("sensitive:unknown")!(unknown("upgrade", false));
        expect(container.querySelectorAll(".pane-row").length).toBe(0);
        expect(tone).not.toHaveBeenCalled();
        quiet.mockRestore();
    });

    it("a pane opened later shows the notes still open, and what came live meanwhile stands", async () => {
        const { container } = render(() => <SensitiveBanner />);
        handlers.get("sensitive:unknown")!(unknown("b", false));
        // The countdowns' two histories are read first, then the notes'.
        resolveHistory[2]([unknown("a"), unknown("b"), unknown("c"), unknown("c", false)]);
        await flush();
        expect([...container.querySelectorAll(".pane-row-title")].map((e) => e.textContent)).toEqual([expect.stringContaining("asked to a.")]);
    });

    it("the subscription ends when the last banner goes", () => {
        const { unmount } = render(() => <SensitiveBanner />);
        expect(handlers.has("sensitive:pending")).toBe(true);
        unmount();
        expect(handlers.has("sensitive:pending")).toBe(false);
    });

    it("a veto that did not get through says so on its row", async () => {
        decide.mockRejectedValue(new Error("the backend went away"));
        render(() => <SensitiveBanner />);
        handlers.get("sensitive:pending")!(pending("r1"));
        fireEvent.click(screen.getByText("Don't upgrade"));
        await flush();
        expect(screen.getByText(/“Don't upgrade” didn't go through\. Press it again\. \(the backend went away\)/)).toBeTruthy();
    });

    it("waits a few seconds for a veto, then says there is no answer yet", async () => {
        decide.mockRejectedValue(new Error("EC-TIME: timeout waiting for response"));
        render(() => <SensitiveBanner />);
        handlers.get("sensitive:pending")!(pending("r1"));
        fireEvent.click(screen.getByText("Don't upgrade"));
        await flush();
        expect(decide.mock.calls[0][2]).toEqual({ timeout: 5_000 });
        expect(screen.getByText(/No answer to “Don't upgrade” yet\. Press it again\./)).toBeTruthy();
    });

    it("drops the lost-press line once the row says the veto is being recorded", async () => {
        decide.mockRejectedValue(new Error("EC-TIME: timeout waiting for response"));
        render(() => <SensitiveBanner />);
        handlers.get("sensitive:pending")!(pending("r1"));
        fireEvent.click(screen.getByText("Don't upgrade"));
        await flush();
        expect(screen.getByText(/Press it again\./)).toBeTruthy();
        handlers.get("sensitive:pending")!(pending("r1", { status: "vetoed" }));
        await flush();
        expect(screen.getByText(/being recorded/)).toBeTruthy();
        expect(screen.queryByText(/Press it again|No answer/)).toBeNull();
    });
});
