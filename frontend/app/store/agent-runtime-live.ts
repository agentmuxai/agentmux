// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The agent runtime store (agent-runtime.ts) on srv: its list, its per-agent event, `agents:changed`
// and a timer. One store serves the window (the status bar, My Agents and the Swarm read it), so
// srv is asked once and each agent's event is followed once.

import { fillingNewTab } from "@/app/store/filling-tab";
import { t } from "@/app/i18n/i18n";
import { deleteLayoutModelForTab } from "@/layout/index";
import { isUnplacedShow, isWorkspaceClosedFailure, revealFailureText, slowShowText } from "@/app/selection/reveal-failure";
import { isFailure } from "@/app/selection/selection-machine";
import { noteOpenedByPerson } from "@/app/store/agent-open-note";
import { reopenParkedWhereItWas, type ParkedReopenDeps } from "@/app/store/agent-parked";
import { atoms, MOS, pushNotification, removeNotificationById, workspace } from "@/app/store/global";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { WorkspaceService } from "@/app/store/services";
import { setActiveTab } from "@/app/store/tab-actions";
import { refusalWords } from "@/app/notification/action-failed";
import { isSharedFolderRefusal, OPEN_ASK_META } from "@/app/store/shared-folder-open";
import type { AgentRuntime } from "@/types/rpc/AgentRuntime";
import { createRoot } from "solid-js";
import { createAgentRuntimeStore, type AgentRuntimeStore } from "./agent-runtime";

/** The store on srv. */
function createLiveAgentRuntimeStore(): AgentRuntimeStore {
    return createAgentRuntimeStore({
        list: () => RpcApi.AgentRuntimeListCommand(TabRpcClient, {}),
        subscribe: (agentId, handler) => onMuxEvent(`agentruntime:changed:${agentId}`, handler),
        onAgentsChanged: (handler) => onMuxEvent(WpsEvent.AgentsChanged, () => handler()),
        every: (ms, tick) => {
            const timer = setInterval(tick, ms);
            return () => clearInterval(timer);
        },
    });
}

let shared: AgentRuntimeStore | undefined;

/** The window's store, made on first use and kept for the life of the window. */
export function sharedAgentRuntime(): AgentRuntimeStore {
    if (!shared) {
        shared = createRoot(() => createLiveAgentRuntimeStore());
        void shared.load();
    }
    return shared;
}

/** How long an open may take before the person is told it is still starting. A normal open answers in well under
 *  this; the wait is a first launch's harness install (`AGENT_OPEN_INSTALL_WAIT_SECS`, agent_open.rs). */
export const STARTING_NOTICE_AFTER_MS = 800;

/** A "Starting …" notice while an open is slow, taken back when it answers. Returns the way to take it back. */
function noteStarting(name: string, agentId: string): () => void {
    const id = `agent-starting:${agentId}`;
    const timer = setTimeout(() => {
        pushNotification({
            id,
            icon: "fa-hourglass-half",
            title: name,
            message: t("agentRuntime.starting", { name }),
            timestamp: new Date().toISOString(),
            type: "info",
            persistent: true,
            history: false,
        });
    }, STARTING_NOTICE_AFTER_MS);
    return () => {
        clearTimeout(timer);
        removeNotificationById(id);
    };
}

/** Open an agent: it attaches if it runs without a pane, starts if it is stopped, and focuses the pane that
 *  shows it, in the active tab. The one path My Agents, the Swarm, the picker, the palette and the attention
 *  list's Open take. A parked agent whose workspace still exists is shown there instead, in a window with its
 *  pane focused (store/agent-parked.ts). Resolves to why srv refused, in words for the caller to say (the
 *  agent is open elsewhere, or its provider can't run here). */
export async function openAgentInActiveTab(
    agent: Pick<AgentRuntime, "agent_id" | "name">
): Promise<string | undefined> {
    // Before the call: the pane can mount before srv answers. The agent opens with its update.
    noteOpenedByPerson(agent.agent_id);
    const stopStartingNotice = noteStarting(agent.name, agent.agent_id);
    try {
        const blockId = sharedAgentRuntime()
            .rows()
            .find((r) => r.agent_id === agent.agent_id)?.block_id;
        const open = (tabId: string) =>
            RpcApi.AgentOpenCommand(TabRpcClient, { agent_id: agent.agent_id, tab_id: tabId, focus: true });
        if (await reopenParkedWhereItWas(blockId, parkedDeps(open, agent.name))) return undefined;
        await open(atoms.activeTabId());
        return undefined;
    } catch (e) {
        const message = e instanceof Error ? e.message : String(e);
        if (isSharedFolderRefusal(message)) return askInAPane(agent, message);
        console.warn(`[agent-runtime] opening ${agent.name} failed`, e);
        return refusalWords(message);
    } finally {
        stopStartingNotice();
    }
}

/** Open an agent in a tab of its own: a tab per agent, the agent starting in it. My Agents and the Swarm use
 *  `openAgentInActiveTab`; this is for a caller arranging several agents (Move in's ready step), where each one
 *  gets the tab the spec asks for. Resolves to why srv refused, as `openAgentInActiveTab` does.
 *
 *  An agent that already has a pane — shown in a tab or parked (`block_id` on its runtime row) — takes the
 *  existing-pane path instead: srv would reuse that pane for the open either way, and a tab created first
 *  would be left empty, one per repeated Open (#50143). A failed open likewise closes the tab it made, so no
 *  empty tab is left behind. */
export function openAgentInNewTab(agent: Pick<AgentRuntime, "agent_id" | "name">): Promise<string | undefined> {
    // Its tab is empty until the agent's pane lands.
    return fillingNewTab(() => agentInNewTab(agent));
}

async function agentInNewTab(agent: Pick<AgentRuntime, "agent_id" | "name">): Promise<string | undefined> {
    const ws = workspace();
    if (!ws) return t("agentRuntime.noWindow");
    const existingBlockId = sharedAgentRuntime()
        .rows()
        .find((r) => r.agent_id === agent.agent_id)?.block_id;
    if (existingBlockId) return openAgentInActiveTab(agent);
    noteOpenedByPerson(agent.agent_id);
    const stopStartingNotice = noteStarting(agent.name, agent.agent_id);
    let tabId: string | undefined;
    try {
        tabId = await WorkspaceService.CreateTab(ws.oid, agent.name, false, false);
        // Show the new tab before the open: a layout update for a tab whose model is not mounted yet is missed,
        // which would leave the agent's pane created on the server and invisible here (see editor-open.ts).
        await setActiveTab(tabId);
        await RpcApi.AgentOpenCommand(TabRpcClient, { agent_id: agent.agent_id, tab_id: tabId, focus: true });
        return undefined;
    } catch (e) {
        const message = e instanceof Error ? e.message : String(e);
        console.warn(`[agent-runtime] opening ${agent.name} in a new tab failed`, e);
        if (tabId) {
            // The tab we made holds nothing: close it (the tab bar's own close path) rather than leave an
            // empty tab per failed Open. Best effort — the refusal above is what the caller shows.
            try {
                await WorkspaceService.CloseTab(ws.oid, tabId);
                deleteLayoutModelForTab(tabId);
            } catch {
                // Nothing more to do: an empty tab remains, but the open's reason still reaches the caller.
            }
        }
        return refusalWords(message);
    } finally {
        stopStartingNotice();
    }
}

/** srv held the open for a shared folder: an agent pane asks the person in place, then opens the agent into itself. */
async function askInAPane(agent: Pick<AgentRuntime, "agent_id" | "name">, refusal: string): Promise<string | undefined> {
    try {
        const { createBlock } = await import("@/app/store/block-layout-actions");
        await createBlock({ meta: { view: "agent", agentName: agent.name, [OPEN_ASK_META]: agent.agent_id } as MetaType });
        return undefined;
    } catch (e) {
        console.warn(`[agent-runtime] asking about ${agent.name} failed`, e);
        return refusalWords(refusal);
    }
}

/** How long the notice for a pane that is open and not yet shown stays. */
const SLOW_SHOW_NOTICE_MS = 8000;

/** One neutral, temporary notice: the pane is open, and the window was too slow to show it. Not an error. */
function noteSlowShow(name: string): void {
    pushNotification({
        id: `slow-show:${name}`,
        icon: "fa-hourglass-half",
        title: name,
        message: slowShowText(name),
        timestamp: new Date().toISOString(),
        type: "info",
        expiration: Date.now() + SLOW_SHOW_NOTICE_MS,
        history: false,
    });
}

/** What reopening a parked agent reads and does; `open` is agent.open for this agent in the given tab. */
const parkedDeps = (open: (tabId: string) => Promise<unknown>, name: string): ParkedReopenDeps => ({
    // A parked agent's block is the one this window is least likely to have: load it rather than read an empty cache.
    blockMeta: async (blockId) => {
        const oref = MOS.makeORef("block", blockId);
        return (MOS.getObjectValue<Block>(oref) ?? (await MOS.reloadMuxObject<Block>(oref)))?.meta;
    },
    tabExists: async (tabId) => {
        const { loadObject } = await import("@/app/util/reveal-block");
        return (await loadObject<Tab>("tab", tabId)) != null;
    },
    // A parked block is in no tab: attaching it to its old tab is what makes it a pane there.
    attach: async (tabId) => {
        await open(tabId);
    },
    // Quiet: the outcome is classified here and reported once by openAgentInActiveTab, in the reveal's own
    // words, never also by the reveal's notice.
    reveal: async (blockId, tabId) => {
        const { revealBlock } = await import("@/app/util/reveal-block");
        // The attach added the block to the tab, and the check above put this window's copy of that tab in
        // the cache without it. Read the tab again, or the reveal misses it here, hands the request to srv
        // and back to this window, and the second request ends the first as superseded while the pane shows.
        try {
            await MOS.reloadMuxObject<Tab>(MOS.makeORef("tab", tabId));
        } catch {
            // srv still has the answer: the reveal reloads what it reads
        }
        // The reopen puts the pane back in its tab in another window: like switching to a pane already there,
        // the other window must actually come to the front, or the open reports that it did not.
        const result = await revealBlock(blockId, { tabId, source: "open", quiet: true, requireRaised: true });
        if (!isFailure(result)) return { ok: true };
        // A newer reveal took over: it shows the pane, and says why itself when it cannot.
        if (result.reason === "superseded") return { ok: false, superseded: true };
        // The attach worked, so the pane is back; this window's copy still says it is parked, so it has no pane to
        // show yet. Not a failure of the open, and not an error on anyone's row: one neutral notice. A reveal that
        // is only slow does not end here: it goes on waiting and says what for, in its own notice.
        if (isUnplacedShow(result)) {
            noteSlowShow(name);
            return { ok: true };
        }
        if (isWorkspaceClosedFailure(result)) return { ok: false, workspaceClosed: true };
        return { ok: false, failure: revealFailureText(result) };
    },
});

/** Start an agent that has no pane, headless: its process runs and its session resumes, and it gets a
 *  row of its own in the Swarm. Resolves to why srv refused (a terminal-tier CLI can't run without a
 *  pane, or the agent can't start now), for the caller to say. */
export async function startAgent(agent: Pick<AgentRuntime, "agent_id" | "name">): Promise<string | undefined> {
    try {
        await RpcApi.AgentStartCommand(TabRpcClient, { agent_id: agent.agent_id });
        return undefined;
    } catch (e) {
        console.warn(`[agent-runtime] starting ${agent.name} failed`, e);
        return refusalWords(e instanceof Error ? e.message : String(e));
    }
}
