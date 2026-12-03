// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A remote pane writes nothing to the host it shows, nor to this computer's agents
 * (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §7.1).
 *
 * A remote pane is an ordinary agent pane over another computer's agent: its block carries
 * `remote:computer` and `remote:agent`, and an agent id of its own, `remote:<computer>:<agent>`, that no agent
 * here has. The pane's live path would otherwise make the calls a local pane makes for its agent: a tool's
 * dock status, an ambient narration, a background task's completion, a memory re-injection, a snapshot every
 * 30 s, a controller launch, a PTY resize, the input history and draft, the activity summary and the next
 * prompt's suggestion, an answer or a send.
 *
 * So every RPC the window makes passes [remotePaneRefusal] first (`RpcClient.rpcCall`): a call that names a
 * remote pane's block, or an agent id of the `remote:` form, is refused unless it is one of
 * [REMOTE_PANE_CALLS], the calls a remote pane may make. One place, and one list a test holds.
 */

/** The agent id a remote pane's block carries: never an agent of this computer. */
export const REMOTE_AGENT_PREFIX = "remote:";

/** The block meta keys that make a pane remote. */
export const REMOTE_COMPUTER_KEY = "remote:computer";
export const REMOTE_AGENT_KEY = "remote:agent";

/** The calls a remote pane may make for its block: its own feed, and the pane's own view state. */
export const REMOTE_PANE_CALLS: ReadonlySet<string> = new Set([
    "remotepane.open",
    "remotepane.range",
    "remotepane.older",
    "remotepane.close",
    // A person's message, from the pane's own composer once they have clicked Drive (remote-pane-drive.ts).
    "remotepane.send",
    // The pane's own block: its zoom, its scroll and its other view state, kept on this computer.
    "setmeta",
    "getmeta",
]);

/** The computer and agent a remote pane shows. */
export interface RemoteTarget {
    computer: string;
    agent: string;
}

/** The agent id a remote pane's block carries for `target`. */
export function remoteAgentId(target: RemoteTarget): string {
    return `${REMOTE_AGENT_PREFIX}${target.computer}:${target.agent}`;
}

/** The remote agent a block's meta names, or null for a local pane. */
export function remoteTargetOf(meta: Record<string, unknown> | null | undefined): RemoteTarget | null {
    const computer = meta?.[REMOTE_COMPUTER_KEY];
    const agent = meta?.[REMOTE_AGENT_KEY];
    if (typeof computer !== "string" || typeof agent !== "string" || !computer || !agent) return null;
    return { computer, agent };
}

const remoteBlocks = new Set<string>();

/** The pane `blockId` shows a remote agent (true), or no longer does (false). The pane says so as it mounts. */
export function markRemotePane(blockId: string, remote: boolean): void {
    if (remote) remoteBlocks.add(blockId);
    else remoteBlocks.delete(blockId);
}

/** Whether the pane `blockId` shows another computer's agent. */
export function isRemotePane(blockId: string | null | undefined): boolean {
    return !!blockId && remoteBlocks.has(blockId);
}

const BLOCK_FIELDS = ["blockid", "blockId", "block_id"] as const;
const AGENT_FIELDS = ["agent_id", "agentId", "agentid", "definition_id", "definitionId"] as const;

/** The block a call is about, from its usual fields (an `oref` of a block too). */
function blocksOf(data: Record<string, unknown>): string[] {
    const out: string[] = [];
    for (const f of BLOCK_FIELDS) if (typeof data[f] === "string") out.push(data[f] as string);
    const oref = data.oref;
    if (typeof oref === "string" && oref.startsWith("block:")) out.push(oref.slice("block:".length));
    return out;
}

/**
 * Why `command` with `data` may not be sent, or null when it may: it names a remote pane's block or a
 * `remote:` agent id and is not one of [REMOTE_PANE_CALLS].
 */
export function remotePaneRefusal(command: string, data: unknown): string | null {
    if (REMOTE_PANE_CALLS.has(command) || data == null || typeof data !== "object") return null;
    const d = data as Record<string, unknown>;
    const block = blocksOf(d).find((b) => remoteBlocks.has(b));
    const agent = AGENT_FIELDS.map((f) => d[f]).find((v) => typeof v === "string" && v.startsWith(REMOTE_AGENT_PREFIX));
    if (block == null && agent == null) return null;
    return `a remote pane makes no "${command}" call: it shows another computer's agent and writes nothing for it here or there`;
}
