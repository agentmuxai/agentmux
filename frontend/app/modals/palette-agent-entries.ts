// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/*
 * The agents as command palette entries: one per agent AgentMux knows, with its seat and state as
 * secondary text. Built from the same rows the Swarm and My Agents read (the runtime store, and the
 * definitions for the seat), so a rename or a new agent shows without a reload. Pure: the live lists and
 * what a selection does are in `palette-agents.ts`.
 */

import type { CommandEntry } from "@/app/store/command-registry";
import { readSeatMeta, SEAT_META_KEY, seatBadgeText } from "@/app/agent-model/seat-format";
import type { RemoteRow } from "@/app/view/swarm/swarm-remote";
import type { AgentRuntime } from "@/types/rpc/AgentRuntime";
import type { AgentRuntimeState } from "@/types/rpc/AgentRuntimeState";
import type { AgentSeat } from "@/types/rpc/AgentSeat";
import { makeIconClass } from "@/util/util";

const AGENT_CATEGORY = "Agent";

/** How each state reads in the palette (the same words as the status chip). */
const STATE_TEXT: Record<AgentRuntimeState, string> = {
    stopped: "stopped",
    starting: "starting",
    idle: "idle",
    working: "working",
    waiting_on_user: "waiting on you",
    limited: "limited",
    signed_out: "signed out",
    error: "error",
};

const stateText = (state: AgentRuntimeState): string => STATE_TEXT[state] ?? state;

/** "Specialist · browser engine" for a seat, "" for an agent with none. */
export function seatText(seat: Pick<AgentSeat, "role" | "qualifier" | "area"> | undefined): string {
    if (!seat) return "";
    const badge = seatBadgeText({ role: seat.role, qualifier: seat.qualifier ?? null });
    const area = seat.area?.trim();
    return area ? `${badge} · ${area}` : badge;
}

/** An icon name makeIconClass draws (plain or solid@/regular@/brands@/custom@), as against a text glyph ("✖", "X", "✦"). */
const isIconName = (icon: string | undefined): icon is string => !!icon && icon.length > 1 && makeIconClass(icon, false) !== null;

/** What the palette shows after an agent's name: its seat and area, then its state. */
export function agentDetail(row: Pick<AgentRuntime, "state">, seat: AgentSeat | undefined): string {
    return [seatText(seat), stateText(row.state)].filter(Boolean).join(" · ");
}

/**
 * One entry per runtime row. `seats` is the seat of each agent by id; `go` is what selecting one does.
 * The words after the name (seat, area, provider, state) are searchable, so "browser" finds the agent
 * that owns it.
 */
export function agentEntries(
    rows: readonly AgentRuntime[],
    seats: ReadonlyMap<string, AgentSeat | undefined>,
    go: (agent: Pick<AgentRuntime, "agent_id" | "name">) => void | Promise<unknown>
): CommandEntry[] {
    return rows.map((row) => {
        const seat = seats.get(row.agent_id);
        return {
            id: `agent:${row.agent_id}`,
            label: row.name,
            category: AGENT_CATEGORY,
            // An agent definition's own icon is an icon-font name when the person chose one; otherwise it holds its provider's
            // text glyph ("✖" for Claude, "X" for Grok), which at row size reads as a close mark or a stray letter. Those rows
            // wear the provider's own logo, as the agent's tab and the Accounts view do.
            icon: isIconName(row.icon) ? row.icon : row.provider ? undefined : "robot",
            provider: row.provider || undefined,
            identity: row.color,
            detail: agentDetail(row, seat),
            keywords: [seatText(seat), row.provider, stateText(row.state)].filter(Boolean).join(" "),
            execute: () => go({ agent_id: row.agent_id, name: row.name }),
        };
    });
}

/** Another computer's agents, the computer first in the detail line so it is never the part cut off. */
export function remoteAgentEntries(rows: readonly RemoteRow[], go: (row: RemoteRow) => void | Promise<unknown>): CommandEntry[] {
    return rows.map((row) => {
        const { agent, section } = row;
        const seat = seatText(readSeatMeta({ [SEAT_META_KEY]: agent.seat }) ?? undefined);
        // The state is that computer's own word: one this build does not know is left out.
        const state = agent.status && STATE_TEXT[agent.status === "waiting" ? "waiting_on_user" : agent.status];
        return {
            id: `agent:remote:${section.key}/${agent.name}`,
            label: agent.name,
            category: AGENT_CATEGORY,
            elsewhere: true,
            icon: agent.provider ? undefined : "robot",
            provider: agent.provider || undefined,
            detail: [section.title, seat, state].filter(Boolean).join(" · "),
            keywords: [section.title, seat, agent.provider, state].filter(Boolean).join(" "),
            execute: () => go(row),
        };
    });
}
