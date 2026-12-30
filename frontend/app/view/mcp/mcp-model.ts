// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * McpCatalogModel — view model for Connectors → MCP servers: the MCP
 * adapter of the shared {@link CatalogModel} (`catalog/catalog-model.ts`),
 * driving list + create/edit/delete plus binding a global server to an
 * agent, over the window-scoped `mcp.catalog.*` MuxAPI
 * (crates/srv/src/server/app_api/mcp.rs). Every row here is global by
 * construction; per-agent private servers are not built.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { WpsEvent } from "@/app/store/mps-events";
import type { McpPreloadEntry } from "./mcp-preload-catalog";
import type { McpServer } from "@/types/rpc/McpServer";
import type { McpServerCatalogItem } from "@/types/rpc/McpServerCatalogItem";
import { CatalogModel } from "@/app/view/catalog/catalog-model";

// Named so the mux-events gate sees the typed subscription plumbing.
const mcpChanged = WpsEvent.McpChanged;

/** An agent a server is bound to, with who bound it (an actor label) and when (epoch ms, 0 when not recorded). */
export interface BoundAgent {
    id: string;
    name: string;
    bound_by: string;
    bound_at: number;
}

export interface McpDraft {
    id?: string;
    name: string;
    transport: string;
    config: string;
    /** The preset it was started from: the form shows that preset's notes,
     *  its risk above all, before Save (saving starts probing the server). */
    presetId?: string;
}

function emptyMcpDraft(): McpDraft {
    return { id: undefined, name: "", transport: "stdio", config: "{}" };
}

function draftFromServer(s: McpServer): McpDraft {
    return { id: s.id, name: s.name, transport: s.transport, config: s.config };
}

/** Who a catalog server reaches, in a few words: everyone, or how many
 *  agents it is bound to. */
export function reachLabel(server: McpServerCatalogItem): string {
    if (server.all_agents) return "All agents";
    return `${server.bound_count} ${server.bound_count === 1 ? "agent" : "agents"}`;
}

/** A card's subtitle: the transport and what it runs or reaches ("stdio ·
 *  uvx", "http · mcp.example.com/sse"). Only the command's name, or the
 *  URL's host and path: arguments, env, headers and a URL's query or
 *  user info can hold secrets. */
export function connectionSummary(transport: string, config: string): string {
    let target = "";
    try {
        const c = JSON.parse(config || "{}") as { command?: unknown; url?: unknown };
        if (typeof c?.command === "string") target = commandName(c.command);
        else if (typeof c?.url === "string") target = urlSummary(c.url);
    } catch {
        // Not JSON: the transport alone.
    }
    return [transport || "stdio", target].filter(Boolean).join(" · ");
}

function commandName(command: string): string {
    // Up to the first flag or assignment, then the program's file name.
    const cmd = command.trim().split(/\s+(?=-|\S*=)/)[0];
    const isPath = /^([a-zA-Z]:)?[\\/]/.test(cmd);
    const name = cmd.split(/[\\/]/).pop() || cmd;
    return isPath ? name : name.split(/\s+/)[0];
}

function urlSummary(url: string): string {
    try {
        const u = new URL(url);
        return u.host + (u.pathname === "/" ? "" : u.pathname);
    } catch {
        return "";
    }
}

export class McpCatalogModel extends CatalogModel<McpServerCatalogItem, McpDraft, McpServer> {
    serversAtom = this.itemsAtom;

    constructor() {
        super({
            changedEvent: mcpChanged,
            loadFailedPrefix: "Failed to load MCP servers",
            list: () => RpcApi.McpCatalogListCommand(TabRpcClient, {}),
            upsert: (draft) =>
                RpcApi.McpCatalogUpsertCommand(TabRpcClient, {
                    id: draft.id,
                    name: draft.name.trim(),
                    transport: draft.transport || "stdio",
                    config: draft.config || "{}",
                }),
            remove: async (id) => {
                await RpcApi.McpCatalogDeleteCommand(TabRpcClient, { id });
            },
            bind: async (serverId, agentId) => {
                await RpcApi.McpCatalogBindCommand(TabRpcClient, { agent_id: agentId, mcp_id: serverId });
            },
            unbind: async (serverId, agentId) => {
                await RpcApi.McpCatalogUnbindCommand(TabRpcClient, { agent_id: agentId, mcp_id: serverId });
            },
            emptyDraft: emptyMcpDraft,
            draftFrom: draftFromServer,
            validateDraft: (draft) => {
                try {
                    JSON.parse(draft.config || "{}");
                    return null;
                } catch {
                    return "Config must be valid JSON.";
                }
            },
            isBoundTo: async (server, agentId) => {
                const list = await RpcApi.McpCatalogListForAgentCommand(TabRpcClient, { agent_id: agentId });
                return list.some((s) => s.id === server.id && s.bound_to_agent);
            },
        });
    }

    /** A preset chip in the Add gallery — pre-fill the normal draft form, name included
     *  (unlike a from-scratch draft, the name is meaningful and rarely
     *  needs editing) — and drop straight into it, same form as "+ New". */
    startFromCatalog(entry: McpPreloadEntry): void {
        this.setError(null);
        this.setSelectedId(null);
        this.openDraft({
            id: undefined,
            name: entry.name,
            transport: entry.transport,
            config: JSON.stringify(entry.config, null, 2),
            presetId: entry.id,
        });
    }

    /** Who a catalog server reaches beyond its binds: every agent, and
     *  container agents too (SPEC_CONNECTORS_MCP_WHAT_AGENTS_RUN_2026_10_10.md §2.3). */
    async setReach(serverId: string, reach: { all_agents: boolean; in_containers: boolean }): Promise<void> {
        this.setError(null);
        try {
            await RpcApi.McpCatalogSetReachCommand(TabRpcClient, { id: serverId, ...reach });
            await this.refresh();
        } catch (e) {
            this.setError(`Saving who gets it failed: ${(e as Error).message ?? e}`);
        }
    }

    /** The agents a server is bound to, with who bound each one. */
    async boundAgents(server: McpServerCatalogItem): Promise<BoundAgent[]> {
        const bound = await this.probeBoundAgents(server);
        return bound.map((agent) => {
            const binding = server.bindings.find((b) => b.agent_id === agent.id);
            return { ...agent, bound_by: binding?.bound_by ?? "unknown", bound_at: binding?.bound_at ?? 0 };
        });
    }

    /** The same, by name, for the delete confirmation. */
    async boundAgentNames(server: McpServerCatalogItem): Promise<string[]> {
        return (await this.boundAgents(server)).map((a) => a.name);
    }

    async deleteServer(id: string): Promise<void> {
        return this.deleteItem(id);
    }
}
