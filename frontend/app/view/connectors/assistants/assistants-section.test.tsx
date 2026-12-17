// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Connectors, Assistants: the rows, the confirm panel, the scope switches and the person's consent to widen. */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { AssistantList } from "@/types/rpc/AssistantList";
import type { AssistantRow } from "@/types/rpc/AssistantRow";

const { list, act, scopes } = vi.hoisted(() => ({ list: vi.fn(), act: vi.fn(), scopes: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { ListAssistantsCommand: list, AssistantActCommand: act, AssistantScopesCommand: scopes },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { ageOf, permissionsLine, plainError, scopesWith } from "./assistants-model";
import { AssistantsSection } from "./assistants-section";
import { vendorName } from "./assistants-vendors";

const row = (over: Partial<AssistantRow> = {}): AssistantRow => ({
    id: "conn_AbCdEf123456",
    name: "Claude",
    vendor: "claude",
    status: "active",
    scopes: ["tasks", "status"],
    created_at: 1_797_000_000,
    last_used_at: null,
    leader: null,
    paused_for: null,
    paused_until: null,
    board: "assistant-ef123456",
    wanted: [],
    public_only: false,
    public: false,
    ...over,
});
const answer = (rows: AssistantRow[]): AssistantList => ({ mcp_url: "https://cloud.example.test/api/assistant/mcp", assistants: rows });

beforeEach(() => {
    list.mockResolvedValue(answer([row()]));
    act.mockResolvedValue({ by: "operator" });
    scopes.mockResolvedValue({ by: "operator" });
});
afterEach(() => {
    cleanup();
    list.mockReset();
    act.mockReset();
    scopes.mockReset();
});

describe("the words and the arithmetic", () => {
    it("switches a scope on or off, keeps the shown order and what this build does not know", () => {
        expect(scopesWith(["status", "tasks"], "tasks:write", true)).toEqual(["tasks", "tasks:write", "status"]);
        expect(scopesWith(["tasks", "status"], "tasks", false)).toEqual(["status"]);
        expect(scopesWith(["tasks", "later:thing"], "status", true)).toEqual(["tasks", "status", "later:thing"]);
    });

    it("reads how long ago in the shortest unit", () => {
        const now = 1_800_000_000_000;
        const at = (secAgo: number) => ageOf(now / 1000 - secAgo, now);
        expect([at(5), at(300), at(7200), at(3 * 86400)]).toEqual(["5s", "5m", "2h", "3d"]);
        expect(ageOf(now / 1000 + 50, now)).toBe("0s");
    });

    it("shows srv's reason without its code", () => {
        expect(plainError(new Error("UNAVAILABLE: sign in to AgentMux Cloud"))).toBe("sign in to AgentMux Cloud");
        expect(plainError("Error: NOT_FOUND: gone")).toBe("gone");
    });

    it("names a known vendor and shows an unknown id as itself", () => {
        expect(vendorName("claude")).toBe("Claude");
        expect(vendorName("muse")).toBe("Meta Muse");
        expect(vendorName("custom-bot")).toBe("custom-bot");
    });

    it("lists what a connection can do, in the switch order, and an unknown scope as itself", () => {
        expect(permissionsLine(["status", "tasks"])).toBe("Allowed: See its tasks, Set its status line");
        expect(permissionsLine(["tasks", "later:thing"])).toBe("Allowed: See its tasks, later:thing");
        expect(permissionsLine([])).toBe("Nothing allowed yet");
    });
});

describe("the section", () => {
    it("lists a connection with its status and the address to connect more", async () => {
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText("Claude", { selector: ".assistants-name" })).toBeTruthy();
        expect(screen.getByText("Claude", { selector: ".assistants-vendor" })).toBeTruthy();
        expect(screen.getByText("Allowed: See its tasks, Set its status line")).toBeTruthy();
        expect(screen.getAllByText("Connected").length).toBeGreaterThan(0);
        expect(screen.getByText("Not used yet")).toBeTruthy();
        expect(screen.getByText("https://cloud.example.test/api/assistant/mcp")).toBeTruthy();
    });

    it("says what an assistant is when none is connected, and still shows the address", async () => {
        list.mockResolvedValue(answer([]));
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText("No assistant connected")).toBeTruthy();
        expect(screen.getByText("https://cloud.example.test/api/assistant/mcp")).toBeTruthy();
    });

    it("shows what srv says when the person is not signed in to Cloud", async () => {
        list.mockRejectedValue(new Error("UNAVAILABLE: sign in to AgentMux Cloud to see your connected assistants"));
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText("sign in to AgentMux Cloud to see your connected assistants")).toBeTruthy();
    });

    it("reads nothing while the section is not shown", async () => {
        render(() => <AssistantsSection visible={() => false} />);
        await Promise.resolve();
        expect(list).not.toHaveBeenCalled();
    });

    it("pauses a connection, and a paused one is resumed", async () => {
        render(() => <AssistantsSection visible={() => true} />);
        const pause = await screen.findByRole("button", { name: "Pause" });
        // What Cloud lists after the change is what the row then shows.
        list.mockResolvedValue(answer([row({ status: "paused" })]));
        fireEvent.click(pause);
        await waitFor(() => expect(act).toHaveBeenCalledWith({}, { id: "conn_AbCdEf123456", action: "pause" }));
        fireEvent.click(await screen.findByRole("button", { name: "Resume" }));
        await waitFor(() => expect(act).toHaveBeenCalledWith({}, { id: "conn_AbCdEf123456", action: "resume" }));
    });

    it("asks before it ends a connection, in a panel under the row, and ends it only on confirm", async () => {
        render(() => <AssistantsSection visible={() => true} />);
        fireEvent.click(await screen.findByRole("button", { name: "End connection" }));
        expect(await screen.findByText("End the connection to Claude?")).toBeTruthy();
        expect(act).not.toHaveBeenCalled();
        // Cancel puts it away and changes nothing.
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        await waitFor(() => expect(screen.queryByText("End the connection to Claude?")).toBeNull());
        expect(act).not.toHaveBeenCalled();
        fireEvent.click(screen.getByRole("button", { name: "End connection" }));
        const panel = await screen.findByRole("group", { name: "End the connection to Claude?" });
        fireEvent.click(Array.from(panel.querySelectorAll("button")).find((b) => b.textContent === "End connection")!);
        await waitFor(() => expect(act).toHaveBeenCalledWith({}, { id: "conn_AbCdEf123456", action: "revoke" }));
    });

    it("shows an unknown vendor id on the row as itself", async () => {
        list.mockResolvedValue(answer([row({ name: "Helper", vendor: "custom-bot" })]));
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText("Helper", { selector: ".assistants-name" })).toBeTruthy();
        expect(screen.getByText("custom-bot", { selector: ".assistants-vendor" })).toBeTruthy();
    });

    it("shows a public-only assistant that sees nothing until the person marks its board, and marks it on their word", async () => {
        list.mockResolvedValue(answer([row({ name: "Grok", vendor: "grok", public_only: true, public: false })]));
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText("Grok sees no task until you turn this on.")).toBeTruthy();
        fireEvent.click(await screen.findByRole("switch", { name: "Its board holds public work only" }));
        await waitFor(() => expect(act).toHaveBeenCalledWith({}, { id: "conn_AbCdEf123456", action: "public" }));
        // Marked: the switch is on and the note is gone; turning it off sends private.
        list.mockResolvedValue(answer([row({ name: "Grok", vendor: "grok", public_only: true, public: true })]));
        fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
        await waitFor(() => expect(screen.queryByText("Grok sees no task until you turn this on.")).toBeNull());
        fireEvent.click(screen.getByRole("switch", { name: "Its board holds public work only" }));
        await waitFor(() => expect(act).toHaveBeenCalledWith({}, { id: "conn_AbCdEf123456", action: "private" }));
    });

    it("shows no public-only switch for an assistant that is not limited", async () => {
        render(() => <AssistantsSection visible={() => true} />);
        await screen.findByText("Claude", { selector: ".assistants-name" });
        expect(screen.queryByRole("switch", { name: "Its board holds public work only" })).toBeNull();
    });

    it("sets the scopes from the switches, and the last one cannot be switched off", async () => {
        render(() => <AssistantsSection visible={() => true} />);
        fireEvent.click(await screen.findByRole("button", { name: "What it can do" }));
        fireEvent.click(await screen.findByRole("switch", { name: "Work on its tasks" }));
        await waitFor(() => expect(scopes).toHaveBeenCalledWith({}, { id: "conn_AbCdEf123456", scopes: ["tasks", "tasks:write", "status"] }));
        list.mockResolvedValue(answer([row({ scopes: ["status"] })]));
        fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
        await waitFor(() => expect((screen.getByRole("switch", { name: "Set its status line" }) as HTMLButtonElement).disabled).toBe(true));
        expect(screen.getByText(/keeps at least one thing/)).toBeTruthy();
    });

    it("shows what an agent asked for and widens only when the person allows it", async () => {
        list.mockResolvedValue(answer([row({ wanted: ["tasks:write"] })]));
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText("Claude asks for more")).toBeTruthy();
        expect(screen.getByText(/Work on its tasks/)).toBeTruthy();
        expect(scopes).not.toHaveBeenCalled();
        fireEvent.click(screen.getByRole("button", { name: "Allow" }));
        await waitFor(() => expect(scopes).toHaveBeenCalledWith({}, { id: "conn_AbCdEf123456", scopes: ["tasks", "tasks:write", "status"] }));
    });

    it("puts a request away on Dismiss without changing the scopes", async () => {
        list.mockResolvedValue(answer([row({ wanted: ["tasks:write"] })]));
        render(() => <AssistantsSection visible={() => true} />);
        fireEvent.click(await screen.findByRole("button", { name: "Dismiss" }));
        await waitFor(() => expect(act).toHaveBeenCalledWith({}, { id: "conn_AbCdEf123456", action: "dismiss" }));
        expect(scopes).not.toHaveBeenCalled();
    });
});

describe("connecting an assistant", () => {
    it("opens a card that names the steps, the marks and the address, and closes on Cancel", async () => {
        list.mockResolvedValue(answer([]));
        render(() => <AssistantsSection visible={() => true} />);
        fireEvent.click(await screen.findByRole("button", { name: "Connect an assistant" }));
        const card = await screen.findByRole("region", { name: "Connect an assistant" });
        expect(card.textContent).toContain("In Claude, open Settings");
        expect(card.textContent).toContain("May not work yet");
        expect(card.textContent).toContain("https://cloud.example.test/api/assistant/mcp");
        // Another assistant: its own words, and the public-only mark for the ones whose terms are unread.
        fireEvent.click(screen.getByRole("radio", { name: "Grok" }));
        await waitFor(() => expect(card.textContent).toContain("In Grok on the web"));
        expect(card.textContent).toContain("Public work only");
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        await waitFor(() => expect(screen.queryByRole("region", { name: "Connect an assistant" })).toBeNull());
    });

    it("closes by itself when the assistant's sign-in arrives and its row shows", async () => {
        vi.useFakeTimers({ shouldAdvanceTime: true });
        try {
            list.mockResolvedValue(answer([]));
            render(() => <AssistantsSection visible={() => true} />);
            fireEvent.click(await screen.findByRole("button", { name: "Connect an assistant" }));
            expect(await screen.findByRole("region", { name: "Connect an assistant" })).toBeTruthy();
            list.mockResolvedValue(answer([row()]));
            // The card reads the list quickly while it waits.
            await vi.advanceTimersByTimeAsync(3_100);
            await waitFor(() => expect(screen.queryByRole("region", { name: "Connect an assistant" })).toBeNull());
            expect(screen.getByText("Claude", { selector: ".assistants-name" })).toBeTruthy();
        } finally {
            vi.useRealTimers();
        }
    });
});

describe("a change that fails", () => {
    it("shows why after the list is read again, and does not clear it", async () => {
        act.mockRejectedValue(new Error("NOT_FOUND: that connection is gone (ended, or not yours)"));
        render(() => <AssistantsSection visible={() => true} />);
        fireEvent.click(await screen.findByRole("button", { name: "Pause" }));
        expect(await screen.findByText("that connection is gone (ended, or not yours)")).toBeTruthy();
        // The read that followed the change succeeded: it must not have put the error away.
        await waitFor(() => expect(list.mock.calls.length).toBeGreaterThan(1));
        expect(screen.getByText("that connection is gone (ended, or not yours)")).toBeTruthy();
    });

    it("keeps the end-connection panel open when the connection could not be ended", async () => {
        act.mockRejectedValue(new Error("UNAVAILABLE: AgentMux Cloud refused the change; nothing was changed"));
        render(() => <AssistantsSection visible={() => true} />);
        fireEvent.click(await screen.findByRole("button", { name: "End connection" }));
        const panel = await screen.findByRole("group", { name: "End the connection to Claude?" });
        fireEvent.click(Array.from(panel.querySelectorAll("button")).find((b) => b.textContent === "End connection")!);
        expect(await screen.findByText("AgentMux Cloud refused the change; nothing was changed")).toBeTruthy();
        expect(screen.getByRole("group", { name: "End the connection to Claude?" })).toBeTruthy();
    });
});
