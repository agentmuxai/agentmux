// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Connectors, Assistants: the rows, the confirm panel, the scope switches and the person's consent to widen. */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { AssistantList } from "@/types/rpc/AssistantList";
import type { AssistantRow } from "@/types/rpc/AssistantRow";

const { list, act, scopes, mint, activity, openTask } = vi.hoisted(() => ({
    list: vi.fn(),
    act: vi.fn(),
    scopes: vi.fn(),
    mint: vi.fn(),
    activity: vi.fn(),
    openTask: vi.fn(),
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListAssistantsCommand: list,
        AssistantActCommand: act,
        AssistantScopesCommand: scopes,
        AssistantMintCommand: mint,
        AssistantActivityCommand: activity,
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
const signInOffered = vi.hoisted(() => ({ now: true }));
vi.mock("@/app/store/server-caps", () => ({ accountSignInOffered: () => signInOffered.now }));
vi.mock("@/app/util/open-kanban-task", () => ({ openKanbanTask: openTask }));
const sayIfNotOpened = vi.hoisted(() => vi.fn());
vi.mock("@/app/element/link-failed", () => ({ sayIfNotOpened }));

import { ACTIVITY_CACHE_MS, ACTIVITY_WINDOW, callTallies, taskHref, taskNum } from "./assistants-activity";
import { ageOf, clockOf, permissionsLine, plainError, scopesWith } from "./assistants-model";
import { AssistantsSection } from "./assistants-section";
import { tokenExpiresOn } from "./assistants-token";
import { resetUnshownTokens } from "./assistants-unshown";
import { ASSISTANT_VENDORS, connectWay, vendorName } from "./assistants-vendors";

const row = (over: Partial<AssistantRow> = {}): AssistantRow => ({
    id: "conn_AbCdEf123456",
    name: "Claude",
    vendor: "claude",
    status: "active",
    scopes: ["tasks", "status"],
    created_at: 1_797_000_000,
    last_used_at: null,
    leader: null,
    leaders: [],
    paused_for: null,
    paused_until: null,
    board: "assistant-ef123456",
    wanted: [],
    public_only: false,
    public: false,
    expires_at: null,
    answers: "here",
    answers_on: "",
    ...over,
});
const answer = (rows: AssistantRow[], brief: AssistantList["brief"] = { changed_at: null, served: true, why_not: null }): AssistantList => ({ mcp_url: "https://cloud.example.test/api/assistant/mcp", assistants: rows, ended: [], brief });

beforeEach(() => {
    resetUnshownTokens();
    list.mockResolvedValue(answer([row()]));
    act.mockResolvedValue({ by: "operator" });
    scopes.mockResolvedValue({ by: "operator" });
    activity.mockResolvedValue({ calls: [] });
});
afterEach(() => {
    cleanup();
    list.mockReset();
    act.mockReset();
    scopes.mockReset();
    mint.mockReset();
    activity.mockReset();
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

    it("reads a clock time from seconds since 1970, in the local zone", () => {
        expect(clockOf(0)).toMatch(/^(1969-12-31|1970-01-01) \d{2}:\d{2}$/);
        expect(clockOf(1_797_000_000)).toMatch(/^\d{4}-\d{2}-\d{2} \d{2}:\d{2}$/);
    });

    it("counts reads and changes per tool, and keeps the first spelling and the newest call that succeeded", () => {
        const lines = callTallies([
            { at: 1_800_000_000_000, tool: "Tasks", action: "claim", object: "14995", ok: false },
            { at: 1_797_500_000_000, tool: "Tasks", action: "update", object: "", ok: true },
            { at: 1_797_000_000_000, tool: "tasks", action: "LIST", object: "", ok: true },
            { at: 1_796_000_000_000, tool: "Tasks", action: "get", object: "12", ok: true },
            { at: 1_799_000_000_000, tool: "Memory", action: "read", object: "brief.md", ok: true },
            { at: 1_798_000_000_000, tool: "Message", action: "send", object: "", ok: true },
            { at: 1_795_000_000_000, tool: "Memory", action: "inbox", object: "", ok: true },
            { at: 1_794_000_000_000, tool: "Presence", action: "get", object: "", ok: false },
        ]);
        expect(lines.map((line) => [line.tool, line.reads, line.changes, line.at])).toEqual([
            ["Memory", 2, 0, 1_799_000_000_000],
            ["Message", 0, 1, 1_798_000_000_000],
            ["Tasks", 2, 1, 1_797_500_000_000],
        ]);
    });

    it("links a Tasks call that names a task number, and nothing else", () => {
        expect(taskNum({ tool: "Tasks", object: "14995" })).toBe(14995);
        expect(taskNum({ tool: "tasks", object: "12" })).toBe(12);
        expect(taskNum({ tool: "Tasks", object: "" })).toBeNull();
        expect(taskNum({ tool: "Tasks", object: "0" })).toBeNull();
        expect(taskNum({ tool: "Memory", object: "12" })).toBeNull();
        expect(taskNum({ tool: "Tasks", object: "brief.md" })).toBeNull();
        expect(taskHref("assistant-ef123456", 14995)).toBe("agentmux://kanban/board/assistant-ef123456/task/14995");
        expect(taskHref("", 12)).toBe("agentmux://task/12");
        expect(taskHref("Not A Board", 12)).toBe("agentmux://task/12");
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
        expect(permissionsLine(["dreams:propose", "tasks"])).toBe("Allowed: See its tasks, Take memory passes");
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
        expect(screen.getAllByText("Waiting for the assistant").length).toBeGreaterThan(0);
        expect(screen.queryByText("Connected")).toBeNull();
        expect(screen.queryByText("Not used yet")).toBeNull();
        expect(screen.getByText("https://cloud.example.test/api/assistant/mcp")).toBeTruthy();
        await waitFor(() => expect(activity).toHaveBeenCalledTimes(1));
        expect(activity).toHaveBeenCalledWith({}, { id: "conn_AbCdEf123456" });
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
        expect(activity).not.toHaveBeenCalled();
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

    it("keeps the switches off until the list has been read again, so a second switch never sends the old list", async () => {
        render(() => <AssistantsSection visible={() => true} />);
        fireEvent.click(await screen.findByRole("button", { name: "What it can do" }));
        let landed: (a: AssistantList) => void = () => {};
        list.mockImplementation(() => new Promise<AssistantList>((resolve) => (landed = resolve)));
        fireEvent.click(await screen.findByRole("switch", { name: "Work on its tasks" }));
        await waitFor(() => expect(scopes).toHaveBeenCalledTimes(1));
        await waitFor(() => expect(list).toHaveBeenCalled());
        const other = screen.getByRole("switch", { name: "Take memory passes" }) as HTMLButtonElement;
        expect(other.disabled).toBe(true);
        fireEvent.click(other);
        expect(scopes).toHaveBeenCalledTimes(1);
        landed(answer([row({ scopes: ["tasks", "tasks:write", "status"] })]));
        await waitFor(() => expect((screen.getByRole("switch", { name: "Take memory passes" }) as HTMLButtonElement).disabled).toBe(false));
        fireEvent.click(screen.getByRole("switch", { name: "Take memory passes" }));
        await waitFor(() => expect(scopes).toHaveBeenLastCalledWith({}, { id: "conn_AbCdEf123456", scopes: ["tasks", "tasks:write", "status", "dreams:propose"] }));
    });

    it("drops a list read that began before a change and lands after it", async () => {
        vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
        try {
            render(() => <AssistantsSection visible={() => true} />);
            fireEvent.click(await screen.findByRole("button", { name: "What it can do" }));
            const old = row();
            let staleLanded: (a: AssistantList) => void = () => {};
            list.mockImplementationOnce(() => new Promise<AssistantList>((resolve) => (staleLanded = resolve)));
            await vi.advanceTimersByTimeAsync(20_000);
            list.mockResolvedValue(answer([row({ scopes: ["tasks", "tasks:write", "status"] })]));
            fireEvent.click(await screen.findByRole("switch", { name: "Work on its tasks" }));
            await waitFor(() => expect((screen.getByRole("switch", { name: "Work on its tasks" }) as HTMLButtonElement).getAttribute("aria-checked")).toBe("true"));
            staleLanded(answer([old]));
            await Promise.resolve();
            await Promise.resolve();
            expect(screen.getByRole("switch", { name: "Work on its tasks" }).getAttribute("aria-checked")).toBe("true");
        } finally {
            vi.useRealTimers();
        }
    });

    it("does not poll the list while a change is running", async () => {
        vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
        try {
            render(() => <AssistantsSection visible={() => true} />);
            fireEvent.click(await screen.findByRole("button", { name: "What it can do" }));
            let finish: (v: unknown) => void = () => {};
            scopes.mockImplementationOnce(() => new Promise((resolve) => (finish = resolve)));
            fireEvent.click(await screen.findByRole("switch", { name: "Work on its tasks" }));
            await waitFor(() => expect(scopes).toHaveBeenCalledTimes(1));
            const before = list.mock.calls.length;
            await vi.advanceTimersByTimeAsync(40_000);
            expect(list.mock.calls.length).toBe(before);
            finish({ by: "operator" });
            await waitFor(() => expect(list.mock.calls.length).toBe(before + 1));
            await vi.advanceTimersByTimeAsync(20_000);
            await waitFor(() => expect(list.mock.calls.length).toBe(before + 2));
        } finally {
            vi.useRealTimers();
        }
    });

    it("keeps a row's switches off when the read after its change failed, until a read succeeds, and still lets the person stop it", async () => {
        render(() => <AssistantsSection visible={() => true} />);
        fireEvent.click(await screen.findByRole("button", { name: "What it can do" }));
        list.mockRejectedValue(new Error("the list could not be read"));
        fireEvent.click(await screen.findByRole("switch", { name: "Work on its tasks" }));
        await waitFor(() => expect(scopes).toHaveBeenCalledTimes(1));
        await screen.findByText("the list could not be read");
        const other = () => screen.getByRole("switch", { name: "Take memory passes" }) as HTMLButtonElement;
        expect(other().disabled).toBe(true);
        fireEvent.click(other());
        expect(scopes).toHaveBeenCalledTimes(1);
        // The person can always stop an assistant, also while the list cannot be read.
        expect((screen.getByRole("button", { name: "End connection" }) as HTMLButtonElement).disabled).toBe(false);
        const pause = screen.getByRole("button", { name: "Pause" }) as HTMLButtonElement;
        expect(pause.disabled).toBe(false);
        fireEvent.click(pause);
        await waitFor(() => expect(act).toHaveBeenCalledWith({}, { id: "conn_AbCdEf123456", action: "pause" }));
        await waitFor(() => expect((screen.getByRole("button", { name: "Pause" }) as HTMLButtonElement).disabled).toBe(false));
        expect(other().disabled).toBe(true);
        list.mockResolvedValue(answer([row({ scopes: ["tasks", "tasks:write", "status"] })]));
        fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
        await waitFor(() => expect(other().disabled).toBe(false));
    });

    it("lets the person choose the leader when this computer has more than one", async () => {
        list.mockResolvedValue(answer([row({ leader: "agentx", leaders: ["agentx", "agenty"] })]));
        render(() => <AssistantsSection visible={() => true} />);
        const select = (await screen.findByRole("combobox", { name: "Leader" })) as HTMLSelectElement;
        expect(select.value).toBe("agentx");
        fireEvent.change(select, { target: { value: "agenty" } });
        await waitFor(() => expect(act).toHaveBeenCalledWith({}, { id: "conn_AbCdEf123456", action: "leader", leader: "agenty" }));
    });

    it("shows a recorded leader that lost the leader seat, and lets the person pick the one that holds it", async () => {
        list.mockResolvedValue(answer([row({ leader: "agentx", leaders: ["agenty"] })]));
        render(() => <AssistantsSection visible={() => true} />);
        const select = (await screen.findByRole("combobox", { name: "Leader" })) as HTMLSelectElement;
        expect(select.value).toBe("agentx");
        expect(select.selectedOptions[0].textContent).toBe("agentx (no longer a leader)");
        fireEvent.change(select, { target: { value: "agenty" } });
        await waitFor(() => expect(act).toHaveBeenCalledWith({}, { id: "conn_AbCdEf123456", action: "leader", leader: "agenty" }));
    });

    it("only names the leader when there is one to choose", async () => {
        list.mockResolvedValue(answer([row({ leader: "agenty", leaders: ["agenty"] })]));
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText("Leader: agenty")).toBeTruthy();
        expect(screen.queryByRole("combobox", { name: "Leader" })).toBeNull();
    });

    it("offers the memory-pass switch for Claude only, off until the person switches it on", async () => {
        render(() => <AssistantsSection visible={() => true} />);
        fireEvent.click(await screen.findByRole("button", { name: "What it can do" }));
        const dreams = await screen.findByRole("switch", { name: "Take memory passes" });
        expect(dreams.getAttribute("aria-checked")).toBe("false");
        fireEvent.click(dreams);
        await waitFor(() => expect(scopes).toHaveBeenCalledWith({}, { id: "conn_AbCdEf123456", scopes: ["tasks", "status", "dreams:propose"] }));
        cleanup();
        list.mockResolvedValue(answer([row({ name: "Grok", vendor: "grok", public_only: true, public: true })]));
        render(() => <AssistantsSection visible={() => true} />);
        fireEvent.click(await screen.findByRole("button", { name: "What it can do" }));
        await screen.findByRole("switch", { name: "Set its status line" });
        expect(screen.queryByRole("switch", { name: "Take memory passes" })).toBeNull();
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

    it("shows the leader and when it was last used, once the assistant has called", async () => {
        const used = Math.floor(Date.now() / 1000) - 300;
        list.mockResolvedValue(answer([row({ last_used_at: used, leader: "Loap" })]));
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText("Connected")).toBeTruthy();
        expect(screen.getByText("Last used 5m ago")).toBeTruthy();
        expect(screen.getByText("Leader: Loap")).toBeTruthy();
        expect(screen.queryByText("Waiting for the assistant")).toBeNull();
    });

    it("says when AgentMux paused a connection for refused calls, and a pause the person made does not", async () => {
        const until = Math.floor(Date.now() / 1000) + 600;
        list.mockResolvedValue(answer([row({ status: "paused", paused_for: "abuse", paused_until: until, last_used_at: until })]));
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText(`Paused by AgentMux for repeated refused calls, until ${clockOf(until)}.`)).toBeTruthy();
        expect(screen.getByRole("button", { name: "Resume" })).toBeTruthy();
        cleanup();
        list.mockResolvedValue(answer([row({ status: "paused" })]));
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText("Paused")).toBeTruthy();
        expect(screen.getByText("Not used yet")).toBeTruthy();
        expect(screen.queryByText("Waiting for the assistant")).toBeNull();
        expect(screen.queryByText(/Paused by AgentMux/)).toBeNull();
        cleanup();
        list.mockResolvedValue(answer([row({ status: "paused", paused_for: "abuse", paused_until: null })]));
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText("Paused by AgentMux for repeated refused calls.")).toBeTruthy();
    });

    it("reads the pause note from a refreshed row and shows it only while the row is paused", async () => {
        const until = Math.floor(Date.now() / 1000) + 600;
        const later = until + 300;
        list.mockResolvedValue(answer([row({ status: "paused", paused_for: "abuse", paused_until: until, last_used_at: until })]));
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText(`Paused by AgentMux for repeated refused calls, until ${clockOf(until)}.`)).toBeTruthy();
        list.mockResolvedValue(answer([row({ status: "paused", paused_for: "abuse", paused_until: later, last_used_at: later })]));
        fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
        expect(await screen.findByText(`Paused by AgentMux for repeated refused calls, until ${clockOf(later)}.`)).toBeTruthy();
        cleanup();

        list.mockResolvedValue(answer([row({ status: "active", paused_for: "abuse", paused_until: until })]));
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText("Claude", { selector: ".assistants-name" })).toBeTruthy();
        expect(screen.queryByText(/Paused by AgentMux/)).toBeNull();
    });

    it("counts reads and changes on the row, and a Tasks call in Activity opens that task", async () => {
        activity.mockResolvedValue({
            calls: [
                { at: 1_800_000_000_000, tool: "Tasks", action: "claim", object: "14995", ok: false },
                { at: 1_799_000_000_000, tool: "Memory", action: "read", object: "brief.md", ok: true },
                { at: 1_798_000_000_000, tool: "Message", action: "send", object: "", ok: true },
                { at: 1_797_000_000_000, tool: "Tasks", action: "list", object: "", ok: true },
            ],
        });
        render(() => <AssistantsSection visible={() => true} />);
        const tasksWhen = clockOf(Math.floor(1_797_000_000_000 / 1000));
        expect(await screen.findByText(`Tasks: 1 read, 0 changes; last ${tasksWhen}`)).toBeTruthy();
        expect(screen.queryByText(/newest 200/)).toBeNull();
        expect(screen.getByText(`Memory: 1 read, 0 changes; last ${clockOf(Math.floor(1_799_000_000_000 / 1000))}`)).toBeTruthy();
        expect(screen.getByText(`Message: 0 reads, 1 change; last ${clockOf(Math.floor(1_798_000_000_000 / 1000))}`)).toBeTruthy();
        expect(screen.queryByText("brief.md")).toBeNull();
        expect(screen.queryByText("14995")).toBeNull();
        expect(activity).toHaveBeenCalledTimes(1);
        fireEvent.click(screen.getByRole("button", { name: "Activity" }));
        // Opening Activity shares the tally's read: the same list is not fetched a second time.
        await waitFor(() => expect(screen.getByText("brief.md")).toBeTruthy());
        expect(activity).toHaveBeenCalledTimes(1);
        expect(activity).toHaveBeenCalledWith({}, { id: "conn_AbCdEf123456" });
        expect(await screen.findByText("Refused")).toBeTruthy();
        const link = screen.getByRole("link", { name: "Open task 14995" });
        expect(link.getAttribute("href")).toBe("agentmux://kanban/board/assistant-ef123456/task/14995");
        fireEvent.click(link);
        expect(openTask).toHaveBeenCalledWith({ number: 14995, board: "assistant-ef123456" }, { floating: false });
        // Refused or not, what the open answers goes to the notice that says why.
        expect(sayIfNotOpened).toHaveBeenCalledTimes(1);
        expect(screen.getByText("brief.md")).toBeTruthy();
        expect(screen.getByText("Message send")).toBeTruthy();
        expect(screen.queryByRole("link", { name: /brief/ })).toBeNull();
        fireEvent.input(screen.getByRole("textbox", { name: "Filter" }), { target: { value: "memory" } });
        expect(screen.queryByText("Refused")).toBeNull();
        expect(screen.getByText("brief.md")).toBeTruthy();
        fireEvent.input(screen.getByRole("textbox", { name: "Filter" }), { target: { value: "no-such-call" } });
        expect(screen.getByText("Nothing matches")).toBeTruthy();
    });

    it("says the counts are the newest calls when the list is full, and leaves a refused call out", async () => {
        const calls = Array.from({ length: ACTIVITY_WINDOW }, (_, i) => ({
            at: 1_800_000_000_000 - i * 1000,
            tool: "Tasks",
            action: i % 2 === 0 ? "list" : "claim",
            object: "",
            ok: true,
        }));
        calls.push({ at: 1_800_000_001_000, tool: "Tasks", action: "claim", object: "14995", ok: false });
        activity.mockResolvedValue({ calls });
        render(() => <AssistantsSection visible={() => true} />);
        const when = clockOf(Math.floor(1_800_000_000_000 / 1000));
        expect(await screen.findByText(`Tasks: 100 reads, 100 changes in the newest 200 calls; last ${when}`)).toBeTruthy();
        expect(screen.queryByText("14995")).toBeNull();
    });

    it("reads the tally again when the section is shown again", async () => {
        const [shown, setShown] = createSignal(true);
        const at = (s: number) => ({ at: s * 1000, tool: "Tasks", action: "list", object: "", ok: true });
        activity
            .mockResolvedValueOnce({ calls: [at(1_797_000_000)] })
            .mockResolvedValue({ calls: [at(1_798_000_000), at(1_797_000_000)] });
        render(() => <AssistantsSection visible={shown} />);
        expect(await screen.findByText(`Tasks: 1 read, 0 changes; last ${clockOf(1_797_000_000)}`)).toBeTruthy();
        expect(activity).toHaveBeenCalledTimes(1);
        setShown(false);
        await waitFor(() => expect(activity).toHaveBeenCalledTimes(1));
        setShown(true);
        expect(await screen.findByText(`Tasks: 2 reads, 0 changes; last ${clockOf(1_798_000_000)}`)).toBeTruthy();
        await waitFor(() => expect(activity).toHaveBeenCalledTimes(2));
    });

    it("reads the tally again when Refresh is pressed", async () => {
        const read = { at: 1_797_000_000_000, tool: "Tasks", action: "list", object: "", ok: true };
        const change = { at: 1_798_000_000_000, tool: "Tasks", action: "claim", object: "", ok: true };
        activity.mockResolvedValueOnce({ calls: [read] }).mockResolvedValue({ calls: [change, read] });
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText(`Tasks: 1 read, 0 changes; last ${clockOf(1_797_000_000)}`)).toBeTruthy();
        expect(activity).toHaveBeenCalledTimes(1);
        fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
        expect(await screen.findByText(`Tasks: 1 read, 1 change; last ${clockOf(1_798_000_000)}`)).toBeTruthy();
        await waitFor(() => expect(activity).toHaveBeenCalledTimes(2));
    });

    it("re-reads activity when the shared read has gone stale before Activity opens", async () => {
        const oldCall = { at: 1_797_000_000_000, tool: "Tasks", action: "list", object: "old.md", ok: true };
        const newCall = { at: 1_798_000_000_000, tool: "Tasks", action: "list", object: "new.md", ok: true };
        activity.mockResolvedValueOnce({ calls: [oldCall] }).mockResolvedValue({ calls: [newCall, oldCall] });
        vi.useFakeTimers({ toFake: ["Date"] });
        try {
            vi.setSystemTime(1_800_000_000_000);
            render(() => <AssistantsSection visible={() => true} />);
            expect(await screen.findByText(`Tasks: 1 read, 0 changes; last ${clockOf(1_797_000_000)}`)).toBeTruthy();
            expect(activity).toHaveBeenCalledTimes(1);
            vi.setSystemTime(Date.now() + ACTIVITY_CACHE_MS + 1);
            fireEvent.click(screen.getByRole("button", { name: "Activity" }));
            expect(await screen.findByText("new.md")).toBeTruthy();
            expect(activity).toHaveBeenCalledTimes(2);
        } finally {
            vi.useRealTimers();
        }
    });

    it("updates an open Activity panel when Refresh is pressed", async () => {
        const first = { at: 1_797_000_000_000, tool: "Tasks", action: "list", object: "first.md", ok: true };
        const second = { at: 1_798_000_000_000, tool: "Tasks", action: "list", object: "second.md", ok: true };
        activity.mockResolvedValueOnce({ calls: [first] }).mockResolvedValue({ calls: [second, first] });
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText(`Tasks: 1 read, 0 changes; last ${clockOf(1_797_000_000)}`)).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Activity" }));
        expect(await screen.findByText("first.md")).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
        expect(await screen.findByText("second.md")).toBeTruthy();
        await waitFor(() => expect(activity).toHaveBeenCalledTimes(2));
    });

    it("clears a failed refresh's warning when a later refresh succeeds", async () => {
        const first = { at: 1_797_000_000_000, tool: "Tasks", action: "list", object: "first.md", ok: true };
        const second = { at: 1_798_000_000_000, tool: "Tasks", action: "list", object: "second.md", ok: true };
        activity.mockResolvedValueOnce({ calls: [first] }).mockRejectedValueOnce(new Error("srv unavailable")).mockResolvedValue({ calls: [second, first] });
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText(`Tasks: 1 read, 0 changes; last ${clockOf(1_797_000_000)}`)).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Activity" }));
        expect(await screen.findByText("first.md")).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
        expect(await screen.findByText(/srv unavailable/)).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
        expect(await screen.findByText("second.md")).toBeTruthy();
        await waitFor(() => expect(screen.queryByText(/srv unavailable/)).toBeNull());
    });

    it("says when a connection has made no calls, and shows the reason a read failed", async () => {
        render(() => <AssistantsSection visible={() => true} />);
        const open = await screen.findByRole("button", { name: "Activity" });
        await waitFor(() => expect(activity).toHaveBeenCalledTimes(1));
        expect(screen.queryByText("No calls yet")).toBeNull();
        fireEvent.click(open);
        expect(await screen.findByText("No calls yet")).toBeTruthy();
        cleanup();
        activity.mockRejectedValue(new Error("UNAVAILABLE: sign in to AgentMux Cloud"));
        render(() => <AssistantsSection visible={() => true} />);
        const again = await screen.findByRole("button", { name: "Activity" });
        await waitFor(() => expect(activity).toHaveBeenCalled());
        expect(screen.queryByText("sign in to AgentMux Cloud")).toBeNull();
        fireEvent.click(again);
        expect(await screen.findByText("sign in to AgentMux Cloud")).toBeTruthy();
        expect(screen.queryByText("No calls yet")).toBeNull();
    });

    it("puts a request away on Dismiss without changing the scopes", async () => {
        list.mockResolvedValue(answer([row({ wanted: ["tasks:write"] })]));
        render(() => <AssistantsSection visible={() => true} />);
        fireEvent.click(await screen.findByRole("button", { name: "Dismiss" }));
        await waitFor(() => expect(act).toHaveBeenCalledWith({}, { id: "conn_AbCdEf123456", action: "dismiss" }));
        expect(scopes).not.toHaveBeenCalled();
    });
});

describe("in a workspace that gets its account from AgentMux Cloud", () => {
    afterEach(() => {
        signInOffered.now = true;
    });

    it("points to the desktop app, asks for no sign-in and reads no list", async () => {
        signInOffered.now = false;
        list.mockRejectedValue(new Error("UNAVAILABLE: sign in to AgentMux Cloud to see your connected assistants"));
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText("Connect assistants from the AgentMux desktop app")).toBeTruthy();
        await Promise.resolve();
        expect(document.body.textContent).not.toContain("sign in to AgentMux Cloud");
        expect(screen.queryByRole("button", { name: "Connect an assistant" })).toBeNull();
        expect(list).not.toHaveBeenCalled();
    });
});

describe("connecting an assistant", () => {
    it("opens a card that names the steps, the marks and the address, and closes on Cancel", async () => {
        list.mockResolvedValue(answer([]));
        render(() => <AssistantsSection visible={() => true} />);
        fireEvent.click(await screen.findByRole("button", { name: "Connect an assistant" }));
        const card = await screen.findByRole("region", { name: "Connect an assistant" });
        expect(card.textContent).toContain("In Claude, open Plugins");
        // Each field of Claude's "Add custom connector" dialog is named, so a person can match it to what they see.
        for (const field of ["Server URL", "Name:", "Sign-in method", "OAuth client", "Other options", "Confirm and add"]) expect(card.textContent).toContain(field);
        expect(card.textContent).toContain("May not work yet");
        expect(card.textContent).toContain("https://cloud.example.test/api/assistant/mcp");
        expect(card.textContent).toContain("Waiting for Claude to sign in");
        // Another assistant: the public-only mark for the ones whose terms are unread.
        fireEvent.click(screen.getByRole("radio", { name: "Grok" }));
        await waitFor(() => expect(card.textContent).toContain("Public work only"));
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        await waitFor(() => expect(screen.queryByRole("region", { name: "Connect an assistant" })).toBeNull());
    });

    it("shows sign-in steps only for an assistant whose sign-in AgentMux accepts", async () => {
        list.mockResolvedValue(answer([]));
        render(() => <AssistantsSection visible={() => true} />);
        fireEvent.click(await screen.findByRole("button", { name: "Connect an assistant" }));
        const card = await screen.findByRole("region", { name: "Connect an assistant" });
        for (const vendor of ASSISTANT_VENDORS) {
            fireEvent.click(screen.getByRole("radio", { name: vendor.name() }));
            await waitFor(() => expect(card.textContent?.includes(vendor.steps()), vendor.id).toBe(vendor.id === "claude"));
            expect(card.textContent?.includes(`Waiting for ${vendor.name()} to sign in`), vendor.id).toBe(vendor.id === "claude");
        }
    });

    it("says an assistant with no way in is not supported yet, with no address to paste", async () => {
        list.mockResolvedValue(answer([]));
        render(() => <AssistantsSection visible={() => true} />);
        fireEvent.click(await screen.findByRole("button", { name: "Connect an assistant" }));
        const card = await screen.findByRole("region", { name: "Connect an assistant" });
        for (const [name, words] of [
            ["ChatGPT", "ChatGPT can't connect to AgentMux yet."],
            ["Gemini", "Gemini can't connect to AgentMux yet."],
            ["Other", "Other assistants can't connect to AgentMux yet."],
        ]) {
            fireEvent.click(screen.getByRole("radio", { name }));
            await waitFor(() => expect(card.textContent).toContain(words));
            expect(card.textContent).toContain("Not supported yet");
            expect(card.textContent).not.toContain("https://cloud.example.test");
            expect(screen.queryByRole("button", { name: "Create a connection token" })).toBeNull();
        }
        expect(screen.getByRole("button", { name: "Cancel" })).toBeTruthy();
    });

    it("keeps the connection token for Grok, and says its sign-in is not supported yet", async () => {
        list.mockResolvedValue(answer([]));
        render(() => <AssistantsSection visible={() => true} />);
        fireEvent.click(await screen.findByRole("button", { name: "Connect an assistant" }));
        const card = await screen.findByRole("region", { name: "Connect an assistant" });
        fireEvent.click(screen.getByRole("radio", { name: "Grok" }));
        expect(await screen.findByRole("button", { name: "Create a connection token" })).toBeTruthy();
        expect(card.textContent).toContain("Sign-in not supported yet");
        expect(card.textContent).toContain("https://cloud.example.test/api/assistant/mcp");
        expect(ASSISTANT_VENDORS.map((v) => [v.id, connectWay(v)])).toEqual([
            ["claude", "sign-in"],
            ["chatgpt", "none"],
            ["gemini", "none"],
            ["grok", "token"],
            ["muse", "token"],
            ["other", "none"],
        ]);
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

    it("keeps a minted token on screen when that connection appears in the list", async () => {
        vi.useFakeTimers({ shouldAdvanceTime: true });
        try {
            const token = "amct_fake_shown_once";
            list.mockResolvedValue(answer([]));
            mint.mockResolvedValue({ id: "conn_NewMint1234", token, expires_at: 1_800_000_000 });
            render(() => <AssistantsSection visible={() => true} />);
            fireEvent.click(await screen.findByRole("button", { name: "Connect an assistant" }));
            fireEvent.click(await screen.findByRole("radio", { name: "Grok" }));
            fireEvent.input(screen.getByLabelText("Name"), { target: { value: "Desk Grok" } });
            fireEvent.click(screen.getByRole("button", { name: "Create a connection token" }));
            expect(await screen.findByText(token)).toBeTruthy();
            list.mockResolvedValue(answer([row({ id: "conn_NewMint1234", name: "Desk Grok", vendor: "grok" })]));
            await vi.advanceTimersByTimeAsync(3_100);
            expect(screen.getByText(token)).toBeTruthy();
            expect(screen.getByRole("region", { name: "Connect an assistant" })).toBeTruthy();
            expect(screen.getByText("Desk Grok", { selector: ".assistants-name" })).toBeTruthy();
            fireEvent.click(screen.getByRole("button", { name: "Done" }));
            await waitFor(() => expect(screen.queryByRole("region", { name: "Connect an assistant" })).toBeNull());
            expect(screen.queryByText(token)).toBeNull();
        } finally {
            vi.useRealTimers();
        }
    });

    it("keeps the card up when the new connection appears before the mint answer", async () => {
        vi.useFakeTimers({ shouldAdvanceTime: true });
        try {
            const token = "amct_fake_shown_once";
            let finish: (value: unknown) => void = () => {};
            list.mockResolvedValue(answer([]));
            mint.mockReturnValue(new Promise((resolve) => { finish = resolve; }));
            render(() => <AssistantsSection visible={() => true} />);
            fireEvent.click(await screen.findByRole("button", { name: "Connect an assistant" }));
            fireEvent.click(await screen.findByRole("radio", { name: "Grok" }));
            fireEvent.input(screen.getByLabelText("Name"), { target: { value: "Desk Grok" } });
            fireEvent.click(screen.getByRole("button", { name: "Create a connection token" }));
            await waitFor(() => expect(mint).toHaveBeenCalled());
            expect(screen.queryByText(token)).toBeNull();
            list.mockResolvedValue(answer([row({ id: "conn_NewMint1234", name: "Desk Grok", vendor: "grok" })]));
            await vi.advanceTimersByTimeAsync(3_100);
            expect(screen.getByRole("region", { name: "Connect an assistant" })).toBeTruthy();
            finish({ id: "conn_NewMint1234", token, expires_at: 1_800_000_000 });
            expect(await screen.findByText(token)).toBeTruthy();
            expect(screen.getByRole("region", { name: "Connect an assistant" })).toBeTruthy();
        } finally {
            vi.useRealTimers();
        }
    });

    it("closes for a later sign-in when a mint is refused, and after a mint is cancelled", async () => {
        vi.useFakeTimers({ shouldAdvanceTime: true });
        try {
            list.mockResolvedValue(answer([]));
            mint.mockRejectedValue(new Error("CONFLICT: five connections made with a token are already live; revoke one first"));
            render(() => <AssistantsSection visible={() => true} />);
            fireEvent.click(await screen.findByRole("button", { name: "Connect an assistant" }));
            fireEvent.click(await screen.findByRole("radio", { name: "Grok" }));
            fireEvent.input(screen.getByLabelText("Name"), { target: { value: "Desk Grok" } });
            fireEvent.click(screen.getByRole("button", { name: "Create a connection token" }));
            expect(await screen.findByText("five connections made with a token are already live; revoke one first")).toBeTruthy();
            list.mockResolvedValue(answer([row()]));
            await vi.advanceTimersByTimeAsync(3_100);
            await waitFor(() => expect(screen.queryByRole("region", { name: "Connect an assistant" })).toBeNull());

            let finish: (value: unknown) => void = () => {};
            list.mockResolvedValue(answer([]));
            mint.mockReturnValue(new Promise((resolve) => { finish = resolve; }));
            fireEvent.click(await screen.findByRole("button", { name: "Connect an assistant" }));
            fireEvent.click(await screen.findByRole("radio", { name: "Grok" }));
            fireEvent.input(screen.getByLabelText("Name"), { target: { value: "Desk Grok" } });
            fireEvent.click(screen.getByRole("button", { name: "Create a connection token" }));
            await waitFor(() => expect(mint).toHaveBeenCalled());
            fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
            await waitFor(() => expect(screen.queryByRole("region", { name: "Connect an assistant" })).toBeNull());
            const reads = list.mock.calls.length;
            finish({ id: "conn_LateMint1234", token: "amct_fake_shown_once", expires_at: 1_800_000_000 });
            // The dropped answer reads the list again. That read must finish before the next sign-in is staged.
            await waitFor(() => expect(list.mock.calls.length).toBeGreaterThan(reads));
            expect(screen.queryByText("amct_fake_shown_once")).toBeNull();
            list.mockResolvedValue(answer([row({ id: "conn_OAuth9876" })]));
            fireEvent.click(await screen.findByRole("button", { name: "Connect an assistant" }));
            expect(await screen.findByRole("region", { name: "Connect an assistant" })).toBeTruthy();
            await vi.advanceTimersByTimeAsync(3_100);
            await waitFor(() => expect(screen.queryByRole("region", { name: "Connect an assistant" })).toBeNull());
        } finally {
            vi.useRealTimers();
        }
    });

    it("says the token was not shown when the card closes before the mint answers", async () => {
        const token = "amct_fake_never_shown";
        let finish: (value: unknown) => void = () => {};
        list.mockResolvedValue(answer([]));
        mint.mockReturnValue(new Promise((resolve) => { finish = resolve; }));
        render(() => <AssistantsSection visible={() => true} />);
        fireEvent.click(await screen.findByRole("button", { name: "Connect an assistant" }));
        fireEvent.click(await screen.findByRole("radio", { name: "Grok" }));
        fireEvent.input(screen.getByLabelText("Name"), { target: { value: "Desk Grok" } });
        fireEvent.click(screen.getByRole("button", { name: "Create a connection token" }));
        await waitFor(() => expect(mint).toHaveBeenCalled());
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        await waitFor(() => expect(screen.queryByRole("region", { name: "Connect an assistant" })).toBeNull());
        list.mockResolvedValue(answer([row({ id: "conn_Dropped1234", name: "Desk Grok", vendor: "grok" })]));
        finish({ id: "conn_Dropped1234", token, expires_at: 1_800_000_000 });
        expect(await screen.findByText("The token was not shown. End this connection and make another.")).toBeTruthy();
        expect(screen.queryByText(token)).toBeNull();
        expect(document.body.innerHTML).not.toContain(token);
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

describe("the assistant brief", () => {
    const at = 1_797_000_000_000;
    const when = () => clockOf(Math.floor(at / 1000));

    it("says when the brief changed, and the reason it was not served, sentence-cased with a period, and nothing otherwise", async () => {
        list.mockResolvedValue(answer([row()], { changed_at: at, served: true, why_not: "the brief body stays hidden" }));
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText(`The brief changed ${when()}.`)).toBeTruthy();
        expect(screen.queryByText(/brief body/)).toBeNull();
        cleanup();

        list.mockResolvedValue(answer([row()], { changed_at: null, served: false, why_not: "the brief for outside assistants is not set up on this computer yet" }));
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText("The brief for outside assistants is not set up on this computer yet.")).toBeTruthy();
        expect(screen.queryByText(/The brief changed/)).toBeNull();
        cleanup();

        list.mockResolvedValue(answer([row()], { changed_at: at, served: false, why_not: "the workspace was offline" }));
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText(`The brief changed ${when()}. The workspace was offline.`)).toBeTruthy();
        cleanup();

        list.mockResolvedValue(answer([row()], { changed_at: at, served: false, why_not: "The workspace was offline." }));
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText(`The brief changed ${when()}. The workspace was offline.`)).toBeTruthy();
        cleanup();

        list.mockResolvedValue(answer([row()]));
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText("Claude", { selector: ".assistants-name" })).toBeTruthy();
        expect(screen.queryByText(/The brief changed/)).toBeNull();
        expect(screen.queryByText("The workspace was offline.")).toBeNull();
    });
});

describe("a connection made with a token", () => {
    const day = 1_800_000_000;

    it("says the day it ends", async () => {
        list.mockResolvedValue(answer([row({ expires_at: day })]));
        render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText(`Ends on ${tokenExpiresOn(day)}.`)).toBeTruthy();
    });

    it("stays listed once it ran out, with no controls", async () => {
        list.mockResolvedValue({ ...answer([]), ended: [{ id: "conn_Gone", name: "Grok on my phone", vendor: "grok", ended_at: day }] });
        const { container } = render(() => <AssistantsSection visible={() => true} />);
        expect(await screen.findByText(`It ended on ${tokenExpiresOn(day)}. Connect it again to go on.`)).toBeTruthy();
        expect(container.querySelector('[data-status="ended"] button')).toBeNull();
    });
});

describe("which computer answers", () => {
    const button = () => screen.queryByRole("button", { name: "Answer on this computer" });

    it("says this computer does, and offers nothing to change", async () => {
        render(() => <AssistantsSection visible={() => true} />);
        await waitFor(() => expect(screen.getByText("Answers on this computer.")).toBeTruthy());
        expect(button()).toBeNull();
    });

    it("names another computer, and the person can move the answering here", async () => {
        list.mockResolvedValue(answer([row({ answers: "elsewhere", answers_on: "desk" })]));
        render(() => <AssistantsSection visible={() => true} />);
        await waitFor(() => expect(screen.getByText("Answers on desk.")).toBeTruthy());
        fireEvent.click(button()!);
        await waitFor(() => expect(act).toHaveBeenCalledWith({}, { id: "conn_AbCdEf123456", action: "answer_here" }));
    });

    it("says so when it is another AgentMux here, one with no name, or none yet", async () => {
        for (const [over, line] of [
            [{ answers: "this_computer" }, "Answers in another AgentMux on this computer."],
            [{ answers: "elsewhere" }, "Answers on another computer."],
            [{ answers: "none" }, "No computer answers it yet: the first one a call reaches will."],
        ] as const) {
            list.mockResolvedValue(answer([row(over)]));
            render(() => <AssistantsSection visible={() => true} />);
            await waitFor(() => expect(screen.getByText(line)).toBeTruthy());
            expect(button()).toBeTruthy();
            cleanup();
        }
    });

    it("shows no line and no button when AgentMux Cloud says nothing about it", async () => {
        list.mockResolvedValue(answer([row({ answers: "" })]));
        render(() => <AssistantsSection visible={() => true} />);
        await waitFor(() => expect(screen.getByText(/^Works from the board/)).toBeTruthy());
        expect(document.querySelector("[data-answers]")).toBeNull();
        expect(button()).toBeNull();
    });
});

describe("the name the Claude steps give the connector", () => {
    const claude = () => ASSISTANT_VENDORS.find((v) => v.id === "claude")!;

    it("is AgentMux, and AgentMux Staging only for a staging address", () => {
        expect(claude().steps("https://cloud.example.test/api/assistant/mcp")).toContain("Name: AgentMux. ");
        expect(claude().steps("https://muxbus.staging.agentmux.ai/api/assistant/mcp")).toContain("Name: AgentMux Staging. ");
        expect(claude().steps()).not.toContain("Staging");
    });
});
