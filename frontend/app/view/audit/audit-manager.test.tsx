// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { AuditEntry } from "@/types/rpc/AuditEntry";
import type { AuditQueryReq } from "@/types/rpc/AuditQueryReq";
import type { AuditQueryResult } from "@/types/rpc/AuditQueryResult";

const query = vi.fn<(req: AuditQueryReq) => Promise<AuditQueryResult>>();
const archives = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AuditQueryCommand: (_c: unknown, req: AuditQueryReq) => query(req),
        HistoryAgentsCommand: () => Promise.resolve({ agents: [{ definition_id: "uid-korp", provider: "codex" }] }),
        AgentSessionListArchivesCommand: () => archives(),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/view/vault/vault-secrets", () => ({ VaultSecrets: () => null }));

const settings: Record<string, unknown> = {};
vi.mock("@/app/store/global", () => ({ getSettingsKeyAtom: (key: string) => () => settings[key] }));

const eventHandlers = new Map<string, (data: unknown) => void>();
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (name: string, handler: (data: unknown) => void) => {
        eventHandlers.set(name, handler);
        return () => eventHandlers.delete(name);
    },
}));
const reconnectHandlers: Array<() => void> = [];
vi.mock("@/app/store/ws", () => ({ addWSReconnectHandler: (h: () => void) => reconnectHandlers.push(h) }));
const srvWroteARow = () => eventHandlers.get("audit:changed")?.(undefined);

const runtimeRows: Array<{ block_id: string; name: string }> = [];
vi.mock("@/app/store/agent-runtime-live", () => ({ sharedAgentRuntime: () => ({ rows: () => runtimeRows }) }));

const revealBlock = vi.fn();
vi.mock("@/app/util/reveal-block", () => ({ revealBlock: (...a: unknown[]) => revealBlock(...a) }));
const openOrFocusHistoryTab = vi.fn();
vi.mock("@/app/view/agent/open-history-tab", () => ({ openOrFocusHistoryTab: (...a: unknown[]) => openOrFocusHistoryTab(...a) }));
vi.mock("@/layout/index", () => ({ getLayoutModelForStaticTab: () => ({ getNodeByBlockId: (id: string) => ({ id: `pane of ${id}` }) }) }));

import { __resetPlayedSounds, noteSound } from "@/app/notification/sound/sound-history";
import { AuditManager } from "./audit-manager";
import { encodeSoundRef, parseSoundRef } from "./audit-sound";

const flush = () => new Promise((r) => setTimeout(r, 0));

afterEach(() => {
    cleanup();
    __resetPlayedSounds();
    runtimeRows.length = 0;
    for (const key of Object.keys(settings)) delete settings[key];
    vi.clearAllMocks();
});

function entry(over: Partial<AuditEntry>): AuditEntry {
    return { id: "e1", ts_ms: Date.now(), kind: "jekt", summary: "korp → loap: delivered, 40 bytes", links: {}, ...over };
}

const page = (entries: AuditEntry[], over: Partial<AuditQueryResult> = {}): AuditQueryResult => ({ entries, not_recorded: [], ...over });

describe("AuditManager", () => {
    it("lists what audit.query answers with the totals, a fleet action's reason included", async () => {
        query.mockResolvedValue(
            page([entry({ kind: "action", summary: "agent5 close_pane on loap", reason: "closing a pane stuck in a broken render state" })], {
                totals: { entries: 1, input: 10, cache_read: 0, output: 0, estimated: true },
            })
        );
        render(() => <AuditManager paneBlockId="pane-1" />);

        await waitFor(() => expect(screen.getByText("agent5 close_pane on loap")).toBeInTheDocument());
        expect(screen.getByText(/closing a pane stuck in a broken render state/)).toBeInTheDocument();
        expect(screen.getByText("1 entry · ~10 tokens")).toBeInTheDocument();
        expect(query.mock.calls[0][0]).toMatchObject({ limit: 50, totals: true });
    });

    it("asks again with the filter when a kind is ticked, and says what is not recorded", async () => {
        query.mockResolvedValue(page([entry({})]));
        render(() => <AuditManager paneBlockId="pane-1" />);
        await waitFor(() => expect(screen.getByText(/korp → loap/)).toBeInTheDocument());

        query.mockResolvedValue(page([entry({})], { not_recorded: ["tool"] }));
        fireEvent.click(screen.getByRole("button", { name: "Tool calls" }));

        await waitFor(() => expect(screen.getByText("Not recorded yet: tool calls.")).toBeInTheDocument());
        expect(query.mock.calls.at(-1)![0].kinds).toContain("tool");
    });

    it("starts filtered to the agent the pane names", async () => {
        query.mockResolvedValue(page([]));
        render(() => <AuditManager paneBlockId="pane-1" agent="korp" />);
        await waitFor(() => expect(query).toHaveBeenCalled());
        expect(query.mock.calls[0][0].agent_id).toBe("korp");
    });

    it("asks once for a word typed in a few keystrokes, after typing pauses", async () => {
        query.mockResolvedValue(page([entry({})]));
        render(() => <AuditManager paneBlockId="pane-1" />);
        await waitFor(() => expect(screen.getByText(/korp → loap/)).toBeInTheDocument());
        const before = query.mock.calls.length;
        const box = screen.getByLabelText("Search the entries' summary, agents and reason") as HTMLInputElement;
        for (const text of ["d", "de", "del"]) fireEvent.input(box, { target: { value: text } });
        expect(box.value).toBe("del");
        expect(query.mock.calls.length).toBe(before);
        await waitFor(() => expect(query.mock.calls.length).toBe(before + 1));
        expect(query.mock.calls.at(-1)![0].text).toBe("del");
    });

    it("pages with the cursor and adds the older entries below, without repeating one", async () => {
        query.mockResolvedValueOnce(page([entry({ id: "a", summary: "first one" })], { next_cursor: "c1" }));
        render(() => <AuditManager paneBlockId="pane-1" />);
        await waitFor(() => expect(screen.getByText("first one")).toBeInTheDocument());

        query.mockResolvedValueOnce(page([entry({ id: "a", summary: "first one" }), entry({ id: "b", summary: "second one" })]));
        fireEvent.click(screen.getByRole("button", { name: /Show older/ }));

        await waitFor(() => expect(screen.getByText("second one")).toBeInTheDocument());
        expect(screen.getAllByText("first one")).toHaveLength(1);
        expect(query.mock.calls.at(-1)![0].cursor).toBe("c1");
    });

    it("does not let a refresh that is already in flight overwrite the older page being added", async () => {
        let finishRefresh!: (r: AuditQueryResult) => void;
        query.mockResolvedValueOnce(page([entry({ id: "a", summary: "first one" })], { next_cursor: "c1" }));
        const [visible, setVisible] = createSignal(true);
        render(() => <AuditManager paneBlockId="pane-1" visible={visible()} />);
        await waitFor(() => expect(screen.getByText("first one")).toBeInTheDocument());

        // A refresh begins and is slow; meanwhile the person asks for older entries, which answer first.
        query.mockImplementationOnce(() => new Promise<AuditQueryResult>((r) => (finishRefresh = r)));
        setVisible(false);
        setVisible(true);
        await flush();
        query.mockResolvedValueOnce(page([entry({ id: "b", summary: "second one" })]));
        fireEvent.click(screen.getByRole("button", { name: /Show older/ }));
        await waitFor(() => expect(screen.getByText("second one")).toBeInTheDocument());

        finishRefresh(page([entry({ id: "a", summary: "first one" })], { next_cursor: "c1" }));
        await flush();
        expect(screen.getByText("second one")).toBeInTheDocument();
    });

    it("opens the sender's history at the entry's time and reveals the receiver's pane", async () => {
        query.mockResolvedValue(
            page([
                entry({
                    from: { agent_id: "korp", links: { history: { agent_id: "korp", definition_id: "uid-korp", at_ms: 1234 } } },
                    to: { agent_id: "loap", links: { pane: { block_id: "blk-loap" } } },
                }),
            ])
        );
        render(() => <AuditManager paneBlockId="pane-1" />);
        await waitFor(() => expect(screen.getByRole("button", { name: "Sender's history" })).toBeInTheDocument());

        // The agent's provider comes from the history list, and the time falls before this archive.
        archives.mockResolvedValue([{ archive_zoneid: "agent:uid-korp:archive:5000", archived_at_ms: 5000 }]);
        fireEvent.click(screen.getByRole("button", { name: "Sender's history" }));
        await waitFor(() => expect(openOrFocusHistoryTab).toHaveBeenCalled());
        expect(openOrFocusHistoryTab).toHaveBeenCalledWith(
            expect.objectContaining({
                currentBlockId: "pane-1",
                agentId: "uid-korp",
                provider: "codex",
                at: expect.objectContaining({ at_ms: 1234, zone: "agent:uid-korp:archive:5000" }),
            })
        );

        fireEvent.click(screen.getByRole("button", { name: "Receiver's pane" }));
        expect(revealBlock).toHaveBeenCalledWith("blk-loap", { source: "audit" });
    });

    it("reloads a filter changed while the pane was hidden once it is shown, instead of paging the old list", async () => {
        const [visible, setVisible] = createSignal(true);
        const [agent, setAgent] = createSignal<string | undefined>(undefined);
        query.mockResolvedValue(page([entry({ summary: "old agent's" })], { next_cursor: "old" }));
        render(() => <AuditManager paneBlockId="pane-1" visible={visible()} agent={agent()} />);
        await waitFor(() => expect(screen.getByText("old agent's")).toBeInTheDocument());

        setVisible(false);
        await flush();
        query.mockResolvedValue(page([entry({ summary: "new agent's" })]));
        setAgent("loap");
        await flush();
        expect(screen.queryByRole("button", { name: /Show older/ })).toBeNull();

        setVisible(true);
        await waitFor(() => expect(screen.getByText("new agent's")).toBeInTheDocument());
        expect(query.mock.calls.at(-1)![0]).toMatchObject({ agent_id: "loap" });
        expect(query.mock.calls.at(-1)![0].cursor).toBeUndefined();
    });

    it("takes a new entry when srv says a row was written, without waiting for a poll", async () => {
        query.mockResolvedValue(page([entry({ id: "a", summary: "first one" })]));
        render(() => <AuditManager paneBlockId="pane-1" />);
        await waitFor(() => expect(screen.getByText("first one")).toBeInTheDocument());

        query.mockResolvedValue(page([entry({ id: "b", summary: "just written" }), entry({ id: "a", summary: "first one" })]));
        srvWroteARow();
        srvWroteARow();
        await waitFor(() => expect(screen.getByText("just written")).toBeInTheDocument(), { timeout: 3000 });
        // A burst of events is one request.
        expect(query).toHaveBeenCalledTimes(2);
    });

    it("holds the list while paused and counts what is new, then shows it on Resume", async () => {
        query.mockResolvedValue(page([entry({ id: "a", summary: "first one" })]));
        render(() => <AuditManager paneBlockId="pane-1" />);
        await waitFor(() => expect(screen.getByText("first one")).toBeInTheDocument());

        fireEvent.click(screen.getByRole("button", { name: "Pause" }));
        query.mockResolvedValue(page([entry({ id: "b", summary: "written while paused" }), entry({ id: "a", summary: "first one" })]));
        srvWroteARow();
        await waitFor(() => expect(screen.getByRole("button", { name: "1 new" })).toBeInTheDocument(), { timeout: 3000 });
        expect(screen.queryByText("written while paused")).toBeNull();

        // The jump scrolls the pane's body to the top, not the list into view (which would hide the filters and the bar).
        const scrollTo = vi.fn();
        HTMLElement.prototype.scrollTo = scrollTo as unknown as typeof HTMLElement.prototype.scrollTo;
        fireEvent.click(screen.getByRole("button", { name: "Resume" }));
        delete (HTMLElement.prototype as { scrollTo?: unknown }).scrollTo;
        expect(scrollTo).toHaveBeenCalledWith({ top: 0 });
        expect(screen.getByText("written while paused")).toBeInTheDocument();
        expect(screen.queryByRole("button", { name: "1 new" })).toBeNull();
        expect(screen.getByRole("button", { name: "Pause" })).toBeInTheDocument();
    });

    it("does not change the list when a refresh already on its way lands after Pause, and counts it as new", async () => {
        query.mockResolvedValue(page([entry({ id: "a", summary: "first one" })]));
        render(() => <AuditManager paneBlockId="pane-1" />);
        await waitFor(() => expect(screen.getByText("first one")).toBeInTheDocument());

        let land!: (r: AuditQueryResult) => void;
        query.mockImplementationOnce(() => new Promise<AuditQueryResult>((r) => (land = r)));
        const before = query.mock.calls.length;
        srvWroteARow();
        await waitFor(() => expect(query.mock.calls.length).toBe(before + 1), { timeout: 3000 });

        fireEvent.click(screen.getByRole("button", { name: "Pause" }));
        land(page([entry({ id: "b", summary: "landed after pause" }), entry({ id: "a", summary: "first one" })]));
        await waitFor(() => expect(screen.getByRole("button", { name: "1 new" })).toBeInTheDocument());
        expect(screen.queryByText("landed after pause")).toBeNull();
    });

    it("clears an error from a failed look at the newest entries once a later one works, while paused", async () => {
        query.mockResolvedValue(page([entry({ id: "a", summary: "first one" })]));
        render(() => <AuditManager paneBlockId="pane-1" />);
        await waitFor(() => expect(screen.getByText("first one")).toBeInTheDocument());
        fireEvent.click(screen.getByRole("button", { name: "Pause" }));

        query.mockRejectedValueOnce(new Error("audit.query: store busy"));
        srvWroteARow();
        await waitFor(() => expect(screen.getByText(/store busy/)).toBeInTheDocument(), { timeout: 3000 });

        query.mockResolvedValue(page([entry({ id: "b", summary: "newer" }), entry({ id: "a", summary: "first one" })]));
        srvWroteARow();
        await waitFor(() => expect(screen.queryByText(/store busy/)).toBeNull(), { timeout: 3000 });
        expect(screen.getByRole("button", { name: "1 new" })).toBeInTheDocument();
    });

    it("stops following once older entries are loaded, and the pill jumps back to the newest", async () => {
        query.mockResolvedValueOnce(page([entry({ id: "a", summary: "first one" })], { next_cursor: "c1" }));
        render(() => <AuditManager paneBlockId="pane-1" />);
        await waitFor(() => expect(screen.getByText("first one")).toBeInTheDocument());
        query.mockResolvedValueOnce(page([entry({ id: "z", summary: "an old one" })]));
        fireEvent.click(screen.getByRole("button", { name: /Show older/ }));
        await waitFor(() => expect(screen.getByText("an old one")).toBeInTheDocument());

        query.mockResolvedValue(page([entry({ id: "n1", summary: "new one" }), entry({ id: "a", summary: "first one" })]));
        srvWroteARow();
        await waitFor(() => expect(screen.getByRole("button", { name: "1 new" })).toBeInTheDocument(), { timeout: 3000 });
        expect(screen.queryByText("new one")).toBeNull();
        expect(screen.getByText("an old one")).toBeInTheDocument();

        fireEvent.click(screen.getByRole("button", { name: "1 new" }));
        expect(screen.getByText("new one")).toBeInTheDocument();
        expect(screen.queryByText("an old one")).toBeNull();
    });

    it("asks again after the websocket reconnects", async () => {
        query.mockResolvedValue(page([entry({ id: "a", summary: "first one" })]));
        render(() => <AuditManager paneBlockId="pane-1" />);
        await waitFor(() => expect(screen.getByText("first one")).toBeInTheDocument());
        const before = query.mock.calls.length;

        query.mockResolvedValue(page([entry({ id: "c", summary: "missed while down" })]));
        for (const reconnected of reconnectHandlers) reconnected();
        await waitFor(() => expect(screen.getByText("missed while down")).toBeInTheDocument());
        expect(query.mock.calls.length).toBeGreaterThan(before);
    });

    it("asks for this channel's entries first, and for every channel's, in a section each, when This machine is picked", async () => {
        query.mockResolvedValue(page([entry({ id: "a", summary: "dev one", provenance: { channel: "dev" } })], { channel: "dev" }));
        render(() => <AuditManager paneBlockId="pane-1" />);
        await waitFor(() => expect(screen.getByText("dev one")).toBeInTheDocument());
        expect(query.mock.calls[0][0].scope).toBe("channel");
        expect(screen.queryByRole("heading", { level: 3 })).toBeNull();

        query.mockResolvedValue(
            page([entry({ id: "b", summary: "stable one", provenance: { channel: "stable", host: "niche" } }), entry({ id: "a", summary: "dev one", provenance: { channel: "dev" } })], {
                channel: "dev",
            })
        );
        fireEvent.click(screen.getByRole("radio", { name: "This machine" }));
        await waitFor(() => expect(screen.getByText("stable one")).toBeInTheDocument());
        expect(query.mock.calls.at(-1)![0].scope).toBe("machine");
        expect(screen.getAllByRole("heading", { level: 3 }).map((h) => h.textContent)).toEqual(["niche · stable", "dev"]);
    });

    it("shows a speaker on a row that makes a sound, lights the row a sound just came from and names who made it", async () => {
        const tool = entry({ id: "t", kind: "tool", summary: "Bash ls", agent_id: "korp", links: { pane: { block_id: "blk-korp" } } });
        query.mockResolvedValue(page([tool, entry({ id: "a", kind: "action", summary: "operator setconfig" })]));
        render(() => <AuditManager paneBlockId="pane-1" />);
        await waitFor(() => expect(screen.getByText("Bash ls")).toBeInTheDocument());
        expect(screen.getAllByRole("img", { name: "Plays a sound" })).toHaveLength(1);
        expect(document.querySelector('[data-lit="true"]')).toBeNull();

        noteSound({ blockId: "blk-korp", event: "tool", tool: "Bash", at: Date.now() });
        await waitFor(() => expect(document.querySelector('[data-lit="true"]')?.textContent).toContain("Bash ls"));
        const last = screen.getByRole("button", { name: /^korp · Bash · / });
        fireEvent.click(last);
        expect(revealBlock).toHaveBeenCalledWith("blk-korp", { source: "audit" });
    });

    it("names who made the last sound when its row is not in the list (#47844)", async () => {
        // The list as it first opens: tool calls are filtered out, so the sound's row is not there.
        runtimeRows.push({ block_id: "blk-korp", name: "Korp" });
        query.mockResolvedValue(page([entry({ id: "a", kind: "action", summary: "operator setconfig" })]));
        render(() => <AuditManager paneBlockId="pane-1" />);
        await waitFor(() => expect(screen.getByText("operator setconfig")).toBeInTheDocument());

        noteSound({ blockId: "blk-korp", event: "tool", tool: "Bash", at: Date.now() });
        const last = await screen.findByRole("button", { name: /^Korp · Bash · / });
        fireEvent.click(last);
        expect(revealBlock).toHaveBeenCalledWith("blk-korp", { source: "audit" });
    });

    it("opens at the row a sound came from: shows its kind, scrolls to the row and marks it as a link's place", async () => {
        const tool = entry({ id: "t", kind: "tool", summary: "Bash ls", agent_id: "korp", links: { pane: { block_id: "blk-korp" } } });
        query.mockImplementation((req) => Promise.resolve(page(req.kinds?.includes("tool") ? [tool, entry({ id: "a", kind: "action", summary: "operator setconfig" })] : [entry({ id: "a", kind: "action", summary: "operator setconfig" })])));
        const scrolled = vi.fn();
        const proto = Element.prototype as { scrollIntoView?: unknown };
        const before = proto.scrollIntoView;
        proto.scrollIntoView = scrolled;
        try {
            const sound = parseSoundRef(encodeSoundRef({ blockId: "blk-korp", event: "tool", tool: "Bash", at: Date.now() }));
            render(() => <AuditManager paneBlockId="pane-1" sound={sound} />);
            await waitFor(() => expect(document.querySelector(".deeplink-place-mark")?.textContent).toContain("Bash ls"));
            expect(query.mock.calls.some(([req]) => req.kinds?.includes("tool"))).toBe(true);
            expect(screen.getByRole("button", { name: "Tool calls" })).toHaveAttribute("aria-pressed", "true");
            expect(scrolled).toHaveBeenCalledWith({ block: "center" });
        } finally {
            proto.scrollIntoView = before;
        }
    });

    it("gives the row a person's own ask names the focus, never the agent filter (SPEC_DEEP_LINK_FOCUS step 4)", async () => {
        const tool = entry({ id: "t", kind: "tool", summary: "Bash ls", agent_id: "korp", links: { pane: { block_id: "blk-korp" } } });
        query.mockImplementation((req) => Promise.resolve(page(req.kinds?.includes("tool") ? [tool] : [])));
        const sound = parseSoundRef(encodeSoundRef({ blockId: "blk-korp", event: "tool", tool: "Bash", at: Date.now() }));
        render(() => (
            <div data-blockid="pane-1">
                <AuditManager paneBlockId="pane-1" sound={sound} placeFocus />
            </div>
        ));
        const row = await waitFor(() => {
            const el = document.querySelector<HTMLElement>(".deeplink-place-mark");
            expect(el?.textContent).toContain("Bash ls");
            return el!;
        });
        expect(document.activeElement).toBe(row);
        expect(document.activeElement).not.toBe(screen.getByRole("textbox", { name: "Only entries of this agent" }));
        fireEvent.keyDown(document.body, { key: "a" });
    });

    it("pages back to the row of a sound when a page or more of entries came after it", async () => {
        const soundAt = Date.now() - 30_000;
        const newer = (n: number, from: number) =>
            Array.from({ length: n }, (_, i) =>
                entry({ id: `n${from + i}`, kind: "tool", summary: `Read ${from + i}`, agent_id: "loap", ts_ms: Date.now() - i, links: { pane: { block_id: "blk-loap" } } })
            );
        const tool = entry({ id: "t", kind: "tool", summary: "Bash ls", agent_id: "korp", ts_ms: soundAt, links: { pane: { block_id: "blk-korp" } } });
        query.mockImplementation((req) =>
            Promise.resolve(
                req.cursor === "c2" ? page([tool]) : req.cursor === "c1" ? page(newer(50, 50), { next_cursor: "c2" }) : page(newer(50, 0), { next_cursor: "c1" })
            )
        );
        const scrolled = vi.fn();
        const proto = Element.prototype as { scrollIntoView?: unknown };
        const before = proto.scrollIntoView;
        proto.scrollIntoView = scrolled;
        try {
            const sound = parseSoundRef(encodeSoundRef({ blockId: "blk-korp", event: "tool", tool: "Bash", at: soundAt }));
            render(() => <AuditManager paneBlockId="pane-1" sound={sound} />);
            await waitFor(() => expect(document.querySelector(".deeplink-place-mark")?.textContent).toContain("Bash ls"));
            expect(query.mock.calls.filter(([req]) => req.cursor).map(([req]) => req.cursor)).toEqual(["c1", "c2"]);
            expect(scrolled).toHaveBeenCalledWith({ block: "center" });
        } finally {
            proto.scrollIntoView = before;
        }
    });

    it("stops paging back once the list reaches past the sound, though its row is not there", async () => {
        const soundAt = Date.now() - 30_000;
        const old = entry({ id: "o", kind: "action", summary: "operator setconfig", ts_ms: soundAt - 10_000 });
        query.mockImplementation((req) =>
            Promise.resolve(req.cursor ? page([old], { next_cursor: "c9" }) : page([entry({ id: "n", kind: "tool", summary: "Read 1" })], { next_cursor: "c1" }))
        );
        const sound = parseSoundRef(encodeSoundRef({ blockId: "blk-korp", event: "tool", tool: "Bash", at: soundAt }));
        render(() => <AuditManager paneBlockId="pane-1" sound={sound} />);
        await waitFor(() => expect(screen.getByText("operator setconfig")).toBeInTheDocument());
        await flush();
        expect(query.mock.calls.filter(([req]) => req.cursor)).toHaveLength(1);
        expect(document.querySelector('[data-lit="true"]')).toBeNull();
    });

    it("drops an agent filter and a search that would leave the sound's row out, and resumes a paused list", async () => {
        const tool = entry({ id: "t", kind: "tool", summary: "Bash ls", agent_id: "korp", links: { pane: { block_id: "blk-korp" } } });
        const other = entry({ id: "a", kind: "action", summary: "operator setconfig" });
        query.mockImplementation((req) => Promise.resolve(page(req.agent_id || req.text ? [other] : req.kinds?.includes("tool") ? [tool, other] : [other])));
        const [sound, setSound] = createSignal<ReturnType<typeof parseSoundRef>>();
        render(() => <AuditManager paneBlockId="pane-1" agent="loap" sound={sound()} />);
        await waitFor(() => expect(screen.getByText("operator setconfig")).toBeInTheDocument());
        expect(query.mock.calls.at(-1)![0].agent_id).toBe("loap");
        fireEvent.click(screen.getByRole("button", { name: "Pause" }));

        setSound(parseSoundRef(encodeSoundRef({ blockId: "blk-korp", event: "tool", tool: "Bash", at: Date.now() })));
        await waitFor(() => expect(document.querySelector(".deeplink-place-mark")?.textContent).toContain("Bash ls"));
        expect(screen.getByRole("textbox", { name: "Only entries of this agent" })).toHaveValue("");
        expect(query.mock.calls.at(-1)![0].agent_id).toBeUndefined();
        expect(screen.getByRole("button", { name: "Pause" })).toBeInTheDocument();
    });

    it("does not look for the row of a sound asked for long ago", async () => {
        query.mockResolvedValue(page([entry({ id: "a", kind: "action", summary: "operator setconfig" })]));
        const sound = parseSoundRef(encodeSoundRef({ blockId: "blk-korp", event: "tool", tool: "Bash", at: Date.now() }, Date.now() - 60_000));
        render(() => <AuditManager paneBlockId="pane-1" sound={sound} />);
        await waitFor(() => expect(screen.getByText("operator setconfig")).toBeInTheDocument());
        expect(screen.getByRole("button", { name: "Tool calls" })).toHaveAttribute("aria-pressed", "false");
    });

    it("shows no speaker for a sound the person muted", async () => {
        settings["notify:tooltones:enabled"] = false;
        query.mockResolvedValue(page([entry({ id: "t", kind: "tool", summary: "Bash ls", agent_id: "korp", links: { pane: { block_id: "blk-korp" } } })]));
        render(() => <AuditManager paneBlockId="pane-1" />);
        await waitFor(() => expect(screen.getByText("Bash ls")).toBeInTheDocument());
        expect(screen.queryByRole("img", { name: "Plays a sound" })).toBeNull();
    });

    it("shows an error from the query", async () => {
        query.mockRejectedValue(new Error("audit.query: unknown kind"));
        render(() => <AuditManager paneBlockId="pane-1" />);
        await waitFor(() => expect(screen.getByText(/unknown kind/)).toBeInTheDocument());
    });
});
