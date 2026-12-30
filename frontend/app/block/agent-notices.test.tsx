// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent starting an agent is a card with a countdown in its own pane, or a one-line notice that
 * goes by itself; the person's choice goes to srv through `agent.notice.decide`
 * (docs/specs/SPEC_AGENT_SPAWN_NOTICE_IN_THE_PANE_2026_11_08.md §2).
 */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, type Component } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const decide = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { AgentNoticeDecideCommand: (...a: unknown[]) => decide(...a) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/agent-grants", () => ({ startAgentGrants: () => {} }));
const openConnectors = vi.fn();
vi.mock("@/app/store/section-panes", () => ({ openConnectors: (...a: unknown[]) => openConnectors(...a) }));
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

import { __resetPaneRequests, paneRequests } from "@/app/store/pane-requests";
import type { NoticeView } from "@/types/rpc/NoticeView";
import { __resetAgentNotices, LINE_SHOWN_MS, startAgentNotices } from "./agent-notices";

const NOW = 1_700_000_000_000;
const CARD: NoticeView = {
    id: "n1",
    kind: "spawn",
    block_id: "b1",
    agent: "Posa",
    headline: "Posa is starting a new agent, Korp-2",
    body: "Korp-2 on sonnet. It spends tokens until it is stopped.",
    quote: "Implement SPEC_X.",
    always_label: "Always allow Posa to start agents",
    deadline_ms: NOW + 30_000,
    opened_ms: NOW,
    status: "pending",
    outcome: "",
};
const LINE: NoticeView = { ...CARD, id: "l1", status: "line", deadline_ms: 0, always_label: "" };

const requestOf = (source: string, blockId = "b1") => paneRequests.of(blockId).find((r) => r.source === source);

beforeEach(() => {
    vi.useFakeTimers({ toFake: ["Date", "setInterval", "clearInterval", "setTimeout", "clearTimeout"] });
    vi.setSystemTime(NOW);
    __resetAgentNotices();
    __resetPaneRequests();
    startAgentNotices();
});

afterEach(() => {
    cleanup();
    decide.mockReset();
    openConnectors.mockReset();
    vi.useRealTimers();
});

describe("a card with a countdown", () => {
    it("is one card in the agent's pane, and the same event twice is still one", () => {
        onEvent!(CARD);
        onEvent!(CARD);
        expect(paneRequests.of("b1").filter((r) => r.source === "agent-notice")).toHaveLength(1);
        const r = requestOf("agent-notice")!;
        expect(r.presentation).toBe("card");
        expect(r.deadlineMs).toBe(CARD.deadline_ms);
        expect(r.summary).toBe(CARD.headline);
    });

    it("shows a new countdown when srv starts one for the same notice", () => {
        onEvent!(CARD);
        const r = requestOf("agent-notice")!;
        const Card = r.Component;
        render(() => <Card {...r.props} close={vi.fn()} />);
        vi.advanceTimersByTime(30_000);
        expect(screen.getByRole("timer").textContent).toContain("0:00");
        // srv stood still through the end of it, and counts again.
        onEvent!({ ...CARD, deadline_ms: Date.now() + 15_000 });
        vi.advanceTimersByTime(250);
        expect(screen.getByRole("timer").textContent).toContain("0:15");
        expect(paneRequests.of("b1").filter((x) => x.source === "agent-notice")).toHaveLength(1);
    });

    it("shows who, what, the quoted brief and the time left", () => {
        onEvent!(CARD);
        const r = requestOf("agent-notice")!;
        const Card = r.Component;
        render(() => <Card {...r.props} close={vi.fn()} />);
        expect(screen.getByLabelText(CARD.headline)).toBeTruthy();
        expect(screen.getByText(CARD.body)).toBeTruthy();
        expect(screen.getByText("Implement SPEC_X.")).toBeTruthy();
        expect(screen.getByRole("timer").textContent).toContain("Starts in 0:30");
        vi.setSystemTime(NOW + 12_400);
        vi.advanceTimersByTime(250);
        expect(screen.getByRole("timer").textContent).toContain("Starts in 0:18");
        // On Stop too, which a pane with room for nothing else still shows; not in the button's name.
        expect(screen.getByRole("button", { name: "Stop it" }).textContent).toBe("Stop it 0:18");
    });

    it.each([
        ["Stop it", "veto"],
        ["Always allow Posa to start agents", "always"],
        ["Start now", "now"],
    ])("%s goes to srv as %s, and the card closes", async (label, choice) => {
        onEvent!(CARD);
        const r = requestOf("agent-notice")!;
        const close = vi.fn();
        const Card = r.Component;
        render(() => <Card {...r.props} close={close} />);
        decide.mockResolvedValue({ outcome: "ok" });
        fireEvent.click(screen.getByRole("button", { name: label }));
        await vi.waitFor(() => expect(decide).toHaveBeenLastCalledWith({}, { request_id: "n1", choice }));
        await vi.waitFor(() => expect(close).toHaveBeenCalledTimes(1));
    });

    it("offers no Always when srv offers none, and says Allow now for anything but a start", () => {
        onEvent!({ ...CARD, id: "n2", kind: "ssh", always_label: "" });
        const r = requestOf("agent-notice")!;
        const Card = r.Component;
        render(() => <Card {...r.props} close={vi.fn()} />);
        expect(screen.queryByRole("button", { name: /Always/ })).toBeNull();
        expect(screen.getByRole("button", { name: "Allow now" })).toBeTruthy();
        expect(screen.getByRole("timer").textContent).toContain("Goes ahead in");
    });

    it("an import card does not say something starts: nothing does", () => {
        onEvent!({ ...CARD, id: "n5", kind: "import", headline: "Posa is importing an agent, Wanderer" });
        const r = requestOf("agent-notice")!;
        const Card = r.Component;
        render(() => <Card {...r.props} close={vi.fn()} />);
        expect(screen.getByRole("button", { name: "Allow now" })).toBeTruthy();
        expect(screen.queryByRole("button", { name: "Start now" })).toBeNull();
        expect(screen.getByRole("timer").textContent).toContain("Goes ahead in");
    });

    it("a Move in card waits for an answer: no Always, no 'goes ahead' on a timeout", () => {
        onEvent!({ ...CARD, id: "n3", kind: "move_in", headline: "Move in: import 3 sessions", always_label: "" });
        const r = requestOf("agent-notice")!;
        const Card = r.Component;
        render(() => <Card {...r.props} close={vi.fn()} />);
        expect(screen.queryByRole("button", { name: /Always/ })).toBeNull();
        const timer = screen.getByRole("timer").textContent!;
        expect(timer).toContain("Needs your answer within 0:30");
        expect(timer).toContain("silence is a no");
        expect(timer).not.toContain("Goes ahead in");
    });

    it("a send-mail card waits for an answer too: silence is a no", () => {
        onEvent!({ ...CARD, id: "n4", kind: "google_send", headline: "Posa wants to send an email", always_label: "" });
        const r = requestOf("agent-notice")!;
        const Card = r.Component;
        render(() => <Card {...r.props} close={vi.fn()} />);
        expect(screen.queryByRole("button", { name: /Always/ })).toBeNull();
        const timer = screen.getByRole("timer").textContent!;
        expect(timer).toContain("silence is a no");
        expect(timer).not.toContain("Goes ahead in");
        // The buttons say what they do to the mail.
        expect(screen.getByRole("button", { name: "Send" })).toBeTruthy();
        expect(screen.getByRole("button", { name: "Don't send" })).toBeTruthy();
    });

    it("shows a failed answer and stays", async () => {
        onEvent!(CARD);
        const r = requestOf("agent-notice")!;
        const close = vi.fn();
        const Card = r.Component;
        render(() => <Card {...r.props} close={close} />);
        decide.mockRejectedValue(new Error("FORBIDDEN: not the window"));
        fireEvent.click(screen.getByRole("button", { name: "Stop it" }));
        expect(await screen.findByText("FORBIDDEN: not the window")).toBeTruthy();
        // Not in the text, which scrolls and may show one line only.
        expect(screen.getByRole("alert").closest(".agent-notice-body")).toBeNull();
        expect(close).not.toHaveBeenCalled();
    });

    it("goes when srv says it ended, whoever ended it", () => {
        onEvent!(CARD);
        expect(requestOf("agent-notice")).toBeTruthy();
        onEvent!({ ...CARD, status: "cleared", outcome: "deadline" });
        expect(requestOf("agent-notice")).toBeUndefined();
    });

    it("is a veto when the pane is closed with it open", async () => {
        onEvent!(CARD);
        decide.mockResolvedValue({ outcome: "stopped" });
        pane("b1")[1](undefined);
        await Promise.resolve();
        await Promise.resolve();
        expect(requestOf("agent-notice")).toBeUndefined();
        expect(decide).toHaveBeenCalledWith({}, { request_id: "n1", choice: "veto" });
        pane("b1")[1]({ oid: "b1" });
    });

    it("adds no wait of its own: srv's attention event gives the pane its tone", () => {
        onEvent!(CARD);
        expect(requestOf("agent-notice")!.waits).toBe(false);
    });
});

describe("a one-line notice", () => {
    it("says what started and goes by itself", () => {
        onEvent!(LINE);
        const r = requestOf("agent-notice-line")!;
        const Line = r.Component;
        render(() => <Line {...r.props} close={vi.fn()} />);
        expect(screen.getByText(/Posa is starting a new agent, Korp-2/)).toBeTruthy();
        expect(screen.queryByRole("button", { name: "Stop it" })).toBeNull();
        expect(r.waits).toBe(false);
        vi.advanceTimersByTime(LINE_SHOWN_MS + 10);
        expect(requestOf("agent-notice-line")).toBeUndefined();
    });

    it("has the whole text on hover, each part ending in one full stop", () => {
        onEvent!({ ...LINE, body: "Korp-2 on sonnet. It spends tokens until it is stopped." });
        const r = requestOf("agent-notice-line")!;
        const Line = r.Component;
        render(() => <Line {...r.props} close={vi.fn()} />);
        const text = document.querySelector(".agent-notice-line-text")!.getAttribute("data-hover-tip")!;
        expect(text).toBe(
            'Posa is starting a new agent, Korp-2. Korp-2 on sonnet. It spends tokens until it is stopped. "Implement SPEC_X."',
        );
        expect(text).not.toContain("..");
    });

    it("can be dismissed", () => {
        onEvent!(LINE);
        const r = requestOf("agent-notice-line")!;
        const Line = r.Component;
        const close = vi.fn();
        render(() => <Line {...r.props} close={close} />);
        fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
        expect(close).toHaveBeenCalledTimes(1);
    });
});

describe("a container agent refused a credential", () => {
    const REFUSED: NoticeView = {
        ...LINE,
        id: "c1",
        kind: "github",
        headline: "GitHub isn't connected on this AgentMux account: connect it in Connectors → Accounts",
        body: "",
        quote: "",
    };

    it("stays in the pane until srv says the credential works again", () => {
        onEvent!(REFUSED);
        expect(requestOf("agent-notice-line")).toBeTruthy();
        vi.advanceTimersByTime(LINE_SHOWN_MS * 10);
        expect(requestOf("agent-notice-line"), "a one-line notice goes by, this one doesn't").toBeTruthy();
        onEvent!({ ...REFUSED, status: "cleared" });
        expect(requestOf("agent-notice-line")).toBeUndefined();
    });

    it("is named by what it is about in the dock's \"N more\" row, not by its whole sentence", () => {
        onEvent!(REFUSED);
        onEvent!({ ...REFUSED, id: "c3", kind: "aws", headline: "The host's AWS login for 'dev' has lapsed." });
        const summaries = paneRequests.of("b1").map((r) => r.summary);
        expect(summaries).toEqual(["GitHub access refused", "AWS access refused"]);
    });

    it("says srv's sentence, with no countdown and no choice, and a way to Connectors for GitHub", () => {
        onEvent!(REFUSED);
        const r = requestOf("agent-notice-line")!;
        const Line = r.Component;
        render(() => <Line {...r.props} close={vi.fn()} />);
        expect(screen.getByText(REFUSED.headline)).toBeTruthy();
        expect(screen.queryByRole("timer")).toBeNull();
        expect(screen.queryByRole("button", { name: "Stop it" })).toBeNull();
        expect(r.waits).toBe(false);
        fireEvent.click(screen.getByRole("button", { name: "Open Connectors" }));
        expect(openConnectors).toHaveBeenCalledWith("accounts");
    });

    it("has no Connectors link for AWS, whose login the person renews on the host", () => {
        onEvent!({ ...REFUSED, id: "c2", kind: "aws", headline: "The host's AWS login for 'dev' has lapsed." });
        const r = requestOf("agent-notice-line")!;
        const Line = r.Component;
        render(() => <Line {...r.props} close={vi.fn()} />);
        expect(screen.getByText(/AWS login for 'dev' has lapsed/)).toBeTruthy();
        expect(screen.queryByRole("button", { name: "Open Connectors" })).toBeNull();
        expect(screen.getByRole("button", { name: "Dismiss" })).toBeTruthy();
    });
});

describe("an agent at its memory limit", () => {
    const LIMIT: NoticeView = {
        ...LINE,
        id: "m1",
        kind: "memorylimit",
        headline: "Posa's processes reached their memory limit (11.0 of 11.0 GB). Raise `agent:jobmemorylimitgb` in Settings.",
        body: "",
        quote: "",
    };

    it("stays in the pane, named by what it is about in the dock's \"N more\" row", () => {
        onEvent!(LIMIT);
        vi.advanceTimersByTime(LINE_SHOWN_MS * 10);
        expect(requestOf("agent-notice-line"), "a sentence to read, not a note that goes by").toBeTruthy();
        expect(paneRequests.of("b1").map((r) => r.summary)).toEqual(["Memory limit reached"]);
    });

    it("says srv's sentence with no Connectors link, and can be dismissed", () => {
        onEvent!(LIMIT);
        const r = requestOf("agent-notice-line")!;
        const Line = r.Component;
        render(() => <Line {...r.props} close={vi.fn()} />);
        expect(screen.getByText(/reached their memory limit/)).toBeTruthy();
        expect(screen.queryByRole("button", { name: "Open Connectors" })).toBeNull();
        expect(screen.getByRole("button", { name: "Dismiss" })).toBeTruthy();
    });
});

describe("two agents stopped from messaging each other with nobody to tell", () => {
    const STOPPED: NoticeView = {
        ...LINE,
        id: "x1",
        kind: "exchangelimit",
        headline: "Quen and Loap have sent each other 12 messages in 15 min with nobody else in between, so their next message to each other is refused.",
        body: "",
        quote: "",
    };

    it("stays in the pane, named by what it is about in the dock's \"N more\" row", () => {
        onEvent!(STOPPED);
        vi.advanceTimersByTime(LINE_SHOWN_MS * 10);
        expect(requestOf("agent-notice-line"), "a sentence to read, not a note that goes by").toBeTruthy();
        expect(paneRequests.of("b1").map((r) => r.summary)).toEqual(["Messages between two agents stopped"]);
    });

    it("says srv's sentence and can be dismissed", () => {
        onEvent!(STOPPED);
        const r = requestOf("agent-notice-line")!;
        const Line = r.Component;
        render(() => <Line {...r.props} close={vi.fn()} />);
        expect(screen.getByText(/sent each other 12 messages/)).toBeTruthy();
        expect(screen.getByRole("button", { name: "Dismiss" })).toBeTruthy();
    });
});

describe("a saved sign-in that could not be read at launch", () => {
    it("stays in the pane, named by what it is about, and goes when a later launch reads it", () => {
        const shut: NoticeView = { ...LINE, id: "signin-b1-a1", kind: "signin", headline: "AgentMux could not read the saved key of work", body: "", quote: "" };
        onEvent!(shut);
        vi.advanceTimersByTime(LINE_SHOWN_MS * 10);
        expect(paneRequests.of("b1").map((r) => r.summary)).toEqual(["Saved sign-in not read"]);
        onEvent!({ ...shut, status: "cleared" });
        expect(paneRequests.of("b1")).toEqual([]);
    });
});

describe("an event with no pane", () => {
    it("shows nothing: there is no pane to put it in", () => {
        onEvent!({ ...CARD, id: "n9", block_id: "" });
        expect(paneRequests.of("")).toEqual([]);
    });
});

describe("the class of an agent notice", () => {
    const classOf = (source: string, notice: NoticeView): string | null => {
        onEvent!(notice);
        const r = requestOf(source)!;
        const View = r.Component;
        const { container } = render(() => <View {...r.props} close={vi.fn()} />);
        return container.querySelector("[data-prompt-class]")?.getAttribute("data-prompt-class") ?? null;
    };

    it("is Allow for a start that goes ahead unless stopped, with its label", () => {
        expect(classOf("agent-notice", CARD)).toBe("allow");
        expect(document.body.querySelector(".prompt-frame__label")?.textContent).toBe("Allow?");
    });

    it("is Blocked for a refused credential, and a Notice for a start that needed no answer", () => {
        const refused: NoticeView = { ...LINE, id: "c9", kind: "github", headline: "GitHub isn't connected", body: "", quote: "" };
        expect(classOf("agent-notice-line", refused)).toBe("blocked");
        cleanup();
        onEvent!({ ...refused, status: "cleared" });
        expect(classOf("agent-notice-line", { ...LINE, id: "l9" })).toBe("notice");
    });
});
