// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What each agent has saved for its backdrop, as this window last heard. It is asked for when a pane's colour menu
 * opens, so that a pick in it changes the backdrop without waiting for srv.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { AGENT_BACKDROP_CONTENT } from "./agent-backdrop";

export interface SavedBackdrop {
    choice: string | undefined;
    /** A template saves no choice and has no backdrop. */
    template: boolean;
}

const known = new Map<string, SavedBackdrop>();
const asking = new Map<string, Promise<SavedBackdrop | undefined>>();

async function read(agentId: string): Promise<SavedBackdrop> {
    const stored = await RpcApi.GetAgentContentCommand(TabRpcClient, { agent_id: agentId, content_type: AGENT_BACKDROP_CONTENT });
    const choice = stored?.content?.trim() || undefined;
    if (choice) return { choice, template: false };
    const agents = await RpcApi.ListAgentDefinitionsCommand(TabRpcClient, { is_seeded: 0 });
    return { choice, template: !agents?.some((a) => a.id === agentId) };
}

/** Ask srv again. Resolves to the newest thing known, or undefined when nothing is. */
export function askSavedBackdrop(agentId: string): Promise<SavedBackdrop | undefined> {
    const running = asking.get(agentId);
    if (running) return running;
    // An answer to a question a pick has since overtaken is older than what the pick noted.
    const answered = (saved?: SavedBackdrop) => {
        if (asking.get(agentId) === ask) {
            asking.delete(agentId);
            if (saved) known.set(agentId, saved);
        }
        return known.get(agentId);
    };
    const ask: Promise<SavedBackdrop | undefined> = read(agentId).then(answered, () => answered());
    asking.set(agentId, ask);
    return ask;
}

/** Run `use` with what is saved: at once when it is known, else when srv answers; not at all when it can't be read. */
export function withSavedBackdrop(agentId: string, use: (saved: SavedBackdrop) => void): void {
    const saved = known.get(agentId);
    if (saved) use(saved);
    else void askSavedBackdrop(agentId).then((answer) => answer && use(answer));
}

/** The person just picked one on a pane of this agent. */
export function noteSavedBackdrop(agentId: string, choice: string): void {
    asking.delete(agentId);
    known.set(agentId, { choice, template: false });
}

/** What is known may be wrong: ask again next time. */
export function forgetSavedBackdrop(agentId: string): void {
    asking.delete(agentId);
    known.delete(agentId);
}
