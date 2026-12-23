// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What the "Move to computer" panel of My Agents works from (docs/specs/SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24.md §3 and
// §6): the computers it may offer, the name each is asked for, and what a move's answer says. Pure, so the panel only draws it.

import { t } from "@/app/i18n/i18n";
import type { LanInstance } from "@/types/rpc/LanInstance";

/**
 * The person at the other computer has five minutes to decide, then the agent is carried, which for a very large history takes most of
 * an hour: a move's call waits for the whole of it.
 */
export const MOVE_TIMEOUT_MS = 90 * 60 * 1000;

/** One computer the person may move an agent to. */
export interface ComputerChoice {
    /** What `Agents move` is asked for: the computer's name, or `name/channel` when two instances share a name. */
    host: string;
    /** What the person reads: the computer's name, and its channel when that is not the usual one. */
    label: string;
    /** The peer's operating system, for the icon's tooltip; empty when it does not say. */
    os: string;
}

const same = (a: string, b: string): boolean => a.trim().toLowerCase() === b.trim().toLowerCase();

/** The computers other than this one on the LAN, one per running AgentMux, each with the name that reaches exactly it. */
export function computerChoices(peers: readonly LanInstance[], localName: string): ComputerChoice[] {
    const others = peers.filter((p) => p.hostname.trim() !== "" && !same(p.hostname, localName));
    const seen = new Set<string>();
    const choices: ComputerChoice[] = [];
    for (const p of others) {
        if (seen.has(p.instance_id)) continue;
        seen.add(p.instance_id);
        const name = p.hostname.trim();
        const channel = (p.channel ?? "").trim();
        const install = (p.install ?? "").trim();
        const sameName = others.filter((q) => q.instance_id !== p.instance_id && same(q.hostname, name));
        // `name` reaches it alone; else `name/channel`; else, for two of one channel (a Store and a standalone build), `name/channel/install`.
        const sameChannel = sameName.some((q) => same(q.channel ?? "", channel));
        const host = sameName.length === 0 || channel === "" ? name : sameChannel && install !== "" ? `${name}/${channel}/${install}` : `${name}/${channel}`;
        const extra = [channel !== "" && channel.toLowerCase() !== "stable" ? channel : "", sameChannel ? install : ""].filter((x) => x !== "");
        choices.push({ host, label: extra.length > 0 ? `${name} (${extra.join(", ")})` : name, os: p.os });
    }
    return choices.sort((a, b) => a.label.localeCompare(b.label));
}

/** What a finished move says to the person: where the agent is now. */
export function movedLine(answer: Record<string, unknown>, computer: string): string {
    const note = typeof answer.note === "string" ? answer.note : "";
    return `${t("agentMove.moved", { computer })}${note ? ` ${note}` : ""}`;
}

/** What a bring-back says: the agent starts here again, or there was nothing to bring back. */
export function broughtBackLine(answer: Record<string, unknown>): string {
    if (answer.brought_back === true) return t("agentMove.broughtBack");
    return typeof answer.note === "string" && answer.note !== "" ? answer.note : t("agentMove.nothingToBringBack");
}

/** The two things a handed-over or moved agent needs said to the person before they bring it back. */
export function bringBackKind(state: string): "moved" | "handed_over" {
    return state === "moved" ? "moved" : "handed_over";
}
