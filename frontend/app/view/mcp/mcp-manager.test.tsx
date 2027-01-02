// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Connectors → MCP servers as cards (docs/specs/SPEC_CONNECTORS_CARDS_2026_10_13.md
// §3.5, §5): the Add gallery, the two groups, a card's status from what agents
// report, details below the card with the probe running only while it's open,
// and a delete that asks first.

import { cleanup, fireEvent, render, screen, waitFor, within } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { McpObservedAgent } from "@/types/rpc/McpObservedAgent";
import type { McpServerCatalogItem } from "@/types/rpc/McpServerCatalogItem";

const rpc = vi.hoisted(() => ({
    McpCatalogListCommand: vi.fn(),
    ListAgentDefinitionsCommand: vi.fn(),
    McpObservedListCommand: vi.fn(),
    McpCatalogDeleteCommand: vi.fn(),
    McpCatalogListForAgentCommand: vi.fn(),
    McpCatalogSetReachCommand: vi.fn(),
    McpCatalogBindCommand: vi.fn(),
    McpCatalogUnbindCommand: vi.fn(),
    McpCatalogUpsertCommand: vi.fn(),
}));
const probe = vi.hoisted(() => ({ watch: vi.fn(), stop: vi.fn() }));
const menu = vi.hoisted(() => ({ show: vi.fn() }));

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: vi.fn(() => () => {}), muxEventSubscribe: vi.fn(() => () => {}) }));
vi.mock("@/app/store/ws", () => ({ addWSReconnectHandler: vi.fn() }));
vi.mock("@/app/store/mcp-capabilities", () => ({
    watchMcpCapability: (id: string) => {
        probe.watch(id);
        return () => probe.stop(id);
    },
    getMcpCapability: () => ({ status: "connected", toolCount: 3 }),
}));
vi.mock("@/app/element/ui/open-menu-at", async (original) => ({ ...(await original<typeof import("@/app/element/ui/open-menu-at")>()), openMenuAt: menu.show }));
vi.mock("@/app/store/contextmenu", () => ({ showTextInputContextMenu: vi.fn() }));

import { MENU_ICON } from "@/app/util/menu-icons";
import { recycleBlockers } from "@/app/store/recycle-blockers";
import { unsavedBlocks } from "@/app/view/editor/editor-unsaved";
import { McpManager } from "./mcp-manager";
import { MCP_PRELOAD_CATALOG } from "./mcp-preload-catalog";

function server(id: string, name: string, over: Partial<McpServerCatalogItem> = {}): McpServerCatalogItem {
    return {
        id,
        name,
        transport: "stdio",
        config: "{}",
        is_global: true,
        created_at: 1,
        updated_at: 1,
        added_by: "operator",
        changed_by: "operator",
        bindings: [],
        bound_count: 0,
        all_agents: false,
        in_containers: false,
        ...over,
    };
}

const SERVERS = [
    server("s1", "Ableton Live", {
        config: '{"command":"uvx","args":["ableton-mcp"]}',
        bound_count: 2,
        bindings: [{ agent_id: "a1", bound_by: "operator", bound_at: 0 }],
    }),
    server("s2", "git", {
        config: '{"command":"npx","args":["-y","git-mcp"],"env":{"GITHUB_TOKEN":"ghp_secret123"}}',
        all_agents: true,
        in_containers: true,
    }),
    server("s3", "linear", { transport: "http", config: '{"url":"https://mcp.linear.app/sse?token=abc123"}' }),
    server("s4", "notes"),
    server("s5", "fetch"),
];

function agent(label: string, servers: [string, string, string][], missing: string[] = []): McpObservedAgent {
    return {
        block_id: `blk-${label}`,
        label,
        at_ms: 1,
        servers: servers.map(([name, source, status]) => ({ name, source, status, tools: 2 })),
        missing,
    };
}

const OBSERVED = [
    agent("Korp", [
        ["agentmux", "builtin", "connected"],
        ["Ableton Live", "catalog", "connected"],
        ["git", "catalog", "connected"],
        ["linear", "catalog", "failed"],
    ]),
    agent(
        "AgentY",
        [
            ["git", "catalog", "needs-auth"],
            ["github", "claudeai", "pending"],
        ],
        ["fetch"],
    ),
];

const AGENTS = [
    // The bind picker lists the most recently used agent first.
    { id: "a1", name: "Korp", updated_at: 200 },
    { id: "a2", name: "AgentY", updated_at: 100 },
];

async function renderManager() {
    const result = render(() => <McpManager />);
    await screen.findByRole("button", { name: "git" });
    return result;
}

const card = (name: string) => screen.getByRole("button", { name });
const dotOf = (name: string) => card(name).querySelector(".ui-status-dot")!;

beforeEach(() => {
    Object.values(rpc).forEach((f) => f.mockReset().mockResolvedValue(undefined));
    rpc.McpCatalogListCommand.mockResolvedValue(SERVERS);
    rpc.ListAgentDefinitionsCommand.mockResolvedValue(AGENTS);
    rpc.McpObservedListCommand.mockResolvedValue(OBSERVED);
    rpc.McpCatalogListForAgentCommand.mockImplementation((_c: unknown, { agent_id }: { agent_id: string }) =>
        Promise.resolve(agent_id === "a1" ? [{ ...SERVERS[0], bound_to_agent: true }] : []),
    );
    probe.watch.mockReset();
    probe.stop.mockReset();
    menu.show.mockReset();
});
afterEach(() => cleanup());

describe("McpManager", () => {
    it("offers each preset as a chip, saying Added for one already in the catalog", async () => {
        await renderManager();
        const gallery = screen.getByRole("group", { name: "Add an MCP server" });
        const ableton = within(gallery).getByRole("button", { name: "Ableton Live, added: open it" });
        expect(ableton.textContent).toContain("Added");
        const td = within(gallery).getByRole("button", { name: "Add TouchDesigner" });
        expect(td.textContent).not.toContain("Added");
        expect(within(gallery).getByRole("button", { name: "Add a custom server" })).toBeTruthy();

        // An added preset opens its card rather than adding it twice.
        fireEvent.click(ableton);
        expect(card("Ableton Live").getAttribute("aria-expanded")).toBe("true");

        // A new one opens the form, filled in, as the first card of the group.
        fireEvent.click(td);
        const form = await screen.findByRole("form", { name: "New MCP server" });
        expect((within(form).getByLabelText("Name") as HTMLInputElement).value).toBe("TouchDesigner");
        const grid = screen.getByRole("group", { name: "Your servers" });
        expect(grid.querySelector(".ui-card-cell")?.textContent).toContain("TouchDesigner");
    });

    it("shows a preset's risk and setup notes in the form, before Save", async () => {
        await renderManager();
        const entry = MCP_PRELOAD_CATALOG.find((e) => e.name === "TouchDesigner")!;
        expect(entry.riskNote).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Add TouchDesigner" }));
        const form = await screen.findByRole("form", { name: "New MCP server" });
        expect(within(form).getByRole("note").textContent).toContain(entry.riskNote!);
        expect(form.textContent).toContain(entry.prereqNote);
        expect(rpc.McpCatalogUpsertCommand).not.toHaveBeenCalled();
        expect(probe.watch).not.toHaveBeenCalled();
    });

    it("shows the catalog under Your servers and the rest under Also in use", async () => {
        await renderManager();
        const headings = [...document.querySelectorAll(".ui-card-group-heading")].map((h) => h.textContent);
        expect(headings).toEqual(["Your servers", "Also in use"]);
        const names = (group: string) =>
            [...screen.getByRole("group", { name: group }).querySelectorAll(".ui-card-title")].map((t) => t.textContent);
        expect(names("Your servers")).toEqual(["Ableton Live", "git", "linear", "notes", "fetch"]);
        expect(names("Also in use")).toEqual(["agentmux", "github"]);
        expect(card("github").textContent).toContain("claude.ai connector");
        expect(card("github").textContent).toContain("1 agent, 1 not connected");
        expect(card("git").textContent).toContain("All agents");
        expect(card("git").textContent).toContain("Containers too");
    });

    it("shows the command or URL, never args, env or a query", async () => {
        await renderManager();
        expect(card("git").querySelector(".ui-card-subtitle")?.textContent).toBe("stdio · npx");
        expect(card("linear").querySelector(".ui-card-subtitle")?.textContent).toBe("http · mcp.linear.app/sse");
        const cards = screen.getByRole("group", { name: "Your servers" }).textContent ?? "";
        expect(cards).not.toContain("ghp_secret123");
        expect(cards).not.toContain("abc123");
    });

    it("takes a card's status from what agents report", async () => {
        await renderManager();
        expect(dotOf("Ableton Live").classList.contains("ui-status-dot--ok")).toBe(true);
        expect(dotOf("git").classList.contains("ui-status-dot--warn")).toBe(true);
        expect(dotOf("git").getAttribute("title")).toContain("Needs sign-in for AgentY");
        expect(dotOf("linear").classList.contains("ui-status-dot--error")).toBe(true);
        expect(card("linear").classList.contains("is-attention")).toBe(true);
        expect(dotOf("notes").classList.contains("ui-status-dot--idle")).toBe(true);
        // Not loaded by an agent that should have it: a warning, saying who.
        expect(dotOf("fetch").classList.contains("ui-status-dot--warn")).toBe(true);
        expect(dotOf("fetch").getAttribute("title")).toContain("Not loaded by AgentY. Restart it to apply.");
    });

    it("opens the details below the card's row, probing only while open", async () => {
        const width = vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (this: HTMLElement) {
            return this.classList.contains("ui-card-grid") && !this.classList.contains("ui-card-grid--chip") ? 406 : 0;
        });
        try {
            await renderManager();
            expect(probe.watch).not.toHaveBeenCalled();

            fireEvent.click(card("Ableton Live"));
            expect(probe.watch).toHaveBeenCalledWith("s1");
            const grid = screen.getByRole("group", { name: "Your servers" });
            const order = [...grid.children].map((el) =>
                el.classList.contains("ui-card-detail") ? "D" : el.getAttribute("data-card-key"),
            );
            // Two columns: the details follow the row, after git.
            expect(order).toEqual(["s1", "s2", "D", "s3", "s4", "s5"]);
            const detail = grid.querySelector(".ui-card-detail")!;
            expect(within(detail as HTMLElement).getByRole("img", { name: "Connected" })).toBeTruthy();
            expect(detail.textContent).toContain("3 tools");
            expect(within(detail as HTMLElement).getByRole("switch", { name: "All agents" })).toBeTruthy();

            fireEvent.click(card("Ableton Live"));
            expect(probe.stop).toHaveBeenCalledWith("s1");
            expect(grid.querySelector(".ui-card-detail")).toBeNull();
        } finally {
            width.mockRestore();
        }
    });

    it("shows who reports a server it doesn't manage, read-only", async () => {
        await renderManager();
        fireEvent.click(card("github"));
        const detail = screen.getByRole("group", { name: "Also in use" }).querySelector(".ui-card-detail") as HTMLElement;
        expect(within(detail).getByText("AgentY")).toBeTruthy();
        expect(within(detail).getByRole("img", { name: "starting" })).toBeTruthy();
        expect(within(detail).queryByRole("button", { name: /Delete|Edit/ })).toBeNull();
        expect(probe.watch).not.toHaveBeenCalled();
    });

    it("asks before deleting, naming the agents it's bound to", async () => {
        await renderManager();
        fireEvent.click(card("Ableton Live"));
        fireEvent.click(screen.getByRole("button", { name: "Delete…" }));

        const dialog = await screen.findByRole("dialog");
        expect(rpc.McpCatalogDeleteCommand).not.toHaveBeenCalled();
        await waitFor(() => expect(dialog.textContent).toContain("Bound to Korp."));
        expect(dialog.textContent).toContain("Running now in Korp");

        fireEvent.click(within(dialog).getByRole("button", { name: "Delete server" }));
        await waitFor(() => expect(rpc.McpCatalogDeleteCommand).toHaveBeenCalledWith({}, { id: "s1" }));
    });

    it("lists the agents a server is bound to, and Unbind removes one", async () => {
        await renderManager();
        fireEvent.click(card("Ableton Live"));
        const list = await screen.findByRole("list", { name: "Agents it is bound to" });
        expect(within(list).getAllByRole("listitem").map((li) => li.textContent?.replace("Unbind", ""))).toEqual(["KorpBound by you"]);

        // Once unbound, the catalog and the per-agent lists no longer show the bind.
        rpc.McpCatalogUnbindCommand.mockResolvedValue({ unbound: true });
        rpc.McpCatalogListCommand.mockResolvedValue([{ ...SERVERS[0], bound_count: 0 }, ...SERVERS.slice(1)]);
        rpc.McpCatalogListForAgentCommand.mockResolvedValue([]);
        fireEvent.click(within(list).getByRole("button", { name: "Unbind Korp" }));

        await waitFor(() =>
            expect(rpc.McpCatalogUnbindCommand).toHaveBeenCalledWith({}, { agent_id: "a1", mcp_id: "s1" }),
        );
        await waitFor(() => expect(screen.queryByRole("list", { name: "Agents it is bound to" })).toBeNull());
        expect(card("Ableton Live").textContent).toContain("0 agents");
    });

    it("says who added the server, who last changed it, and who bound each agent, and when", async () => {
        const at = new Date(2026, 10, 8, 15, 46, 12).getTime();
        const changed = server("s1", "Ableton Live", {
            added_by: "agent:a2",
            changed_by: "operator",
            created_at: at,
            updated_at: at + 60_000,
            bound_count: 2,
            bindings: [
                { agent_id: "a1", bound_by: "agent:a1", bound_at: at },
                { agent_id: "a2", bound_by: "unknown", bound_at: 0 },
            ],
        });
        rpc.McpCatalogListCommand.mockResolvedValue([changed, ...SERVERS.slice(1)]);
        rpc.McpCatalogListForAgentCommand.mockImplementation(() => Promise.resolve([{ ...changed, bound_to_agent: true }]));
        await renderManager();
        fireEvent.click(card("Ableton Live"));
        const list = await screen.findByRole("list", { name: "Agents it is bound to" });
        const detail = list.parentElement!;
        expect(detail.textContent).toMatch(/Added by AgentY, .*3:46:12 PM/);
        expect(detail.textContent).toMatch(/Last changed by you, .*3:47:12 PM/);
        const rows = within(list).getAllByRole("listitem").map((li) => li.textContent?.replace("Unbind", ""));
        // Listed by name: AgentY, then Korp.
        expect(rows[0]).toBe("AgentYBound by unknown (made before this was recorded)");
        expect(rows[1]).toMatch(/^KorpBound by Korp, .*3:46:12 PM$/);
    });

    it("shows a failed unbind and keeps the agent listed", async () => {
        await renderManager();
        fireEvent.click(card("Ableton Live"));
        const unbind = await screen.findByRole("button", { name: "Unbind Korp" });
        rpc.McpCatalogUnbindCommand.mockRejectedValue(new Error("nope"));
        fireEvent.click(unbind);
        expect((await screen.findByRole("alert")).textContent).toContain("Unbind failed: nope");
        expect(screen.getByRole("button", { name: "Unbind Korp" })).toBeTruthy();
    });

    it("offers Edit, Bind to agent and Delete on right-click", async () => {
        await renderManager();
        fireEvent.contextMenu(card("git"));
        const items = menu.show.mock.calls[0][0] as ContextMenuItem[];
        expect(items.map((i) => i.label ?? i.type)).toEqual(["Edit", "Bind to agent", "separator", "Delete…"]);
        expect(items[1].submenu?.map((i) => i.label)).toEqual(["Korp", "AgentY"]);
        expect([items[0].icon, items[1].icon, items[3].icon]).toEqual([MENU_ICON.rename, MENU_ICON.bind, MENU_ICON.delete]);

        items[0].click?.();
        expect(await screen.findByRole("form", { name: "Edit git" })).toBeTruthy();
    });

    it("filters cards by every word", async () => {
        await renderManager();
        fireEvent.input(screen.getByLabelText("Filter servers"), { target: { value: "http linear" } });
        const titles = [...document.querySelectorAll(".ui-card-grid:not(.ui-card-grid--chip) .ui-card-title")].map(
            (t) => t.textContent,
        );
        expect(titles).toEqual(["linear"]);
    });

    it("says what goes here when there is nothing", async () => {
        rpc.McpCatalogListCommand.mockResolvedValue([]);
        rpc.McpObservedListCommand.mockResolvedValue([]);
        render(() => <McpManager />);
        expect(await screen.findByText(/No MCP servers yet/)).toBeTruthy();
        expect(document.querySelector(".ui-card-group-heading")).toBeNull();
    });
});

describe("an MCP server form left unsaved", () => {
    it("is unsaved text of its pane while it differs from what it opened with", async () => {
        render(() => (
            <div data-blockid="pane-mcp">
                <McpManager />
            </div>
        ));
        fireEvent.contextMenu(await screen.findByRole("button", { name: "git" }));
        (menu.show.mock.calls[0][0] as ContextMenuItem[])[0].click?.();
        const name = (await screen.findByRole("form", { name: "Edit git" })).querySelector("input")!;
        expect(unsavedBlocks()).toEqual([]);
        fireEvent.input(name, { target: { value: "git 2" } });
        expect(unsavedBlocks()).toEqual(["pane-mcp"]);
        fireEvent.input(name, { target: { value: "git" } });
        expect(unsavedBlocks()).toEqual([]);
    });

    it("holds back the reload a window does by itself when nobody uses it", async () => {
        render(() => (
            <div data-blockid="pane-mcp">
                <McpManager />
            </div>
        ));
        fireEvent.contextMenu(await screen.findByRole("button", { name: "git" }));
        (menu.show.mock.calls.at(-1)![0] as ContextMenuItem[])[0].click?.();
        const name = (await screen.findByRole("form", { name: "Edit git" })).querySelector("input")!;
        expect(recycleBlockers()).toEqual([]);
        fireEvent.input(name, { target: { value: "git 2" } });
        expect(recycleBlockers()).toEqual(["there are unsaved changes in this MCP server"]);
        fireEvent.input(name, { target: { value: "git" } });
        expect(recycleBlockers()).toEqual([]);
    });
});
