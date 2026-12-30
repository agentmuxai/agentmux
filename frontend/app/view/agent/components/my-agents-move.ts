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
    /** What `Agents move` is asked for: a name that reaches this instance and no other (`hostFor`). */
    host: string;
    /** What the person reads: the computer's name, its channel when that is not the usual one, and what tells it from one like it. */
    label: string;
    /** The peer's operating system, for the icon's tooltip; empty when it does not say. */
    os: string;
}

const same = (a: string, b: string): boolean => a.trim().toLowerCase() === b.trim().toLowerCase();

/**
 * Whether two entries are one running AgentMux, as srv's `one_per_instance` tells it: the same address and port, or one install's one
 * channel on one computer. Never by `instance_id`, which is the version: every computer on one release has the same. A peer from before
 * `install_id` was advertised says nothing about which install it is, so it is only itself.
 */
function sameInstance(a: LanInstance, b: LanInstance): boolean {
    if (a.address && a.address === b.address && a.port === b.port) return true;
    return !!a.install_id && a.install_id === b.install_id && same(a.hostname, b.hostname) && same(a.channel ?? "", b.channel ?? "");
}

/**
 * The shortest name that reaches `peer` and no other of `named` (the instances that share its computer's name), as srv's `resolve_peer`
 * reads it: `name`, `name/channel`, `name/channel/install`, then the last of those with `:port`. Two computers alike even in that (one
 * name, one port) are told apart by the install's id.
 */
function hostFor(peer: LanInstance, named: readonly LanInstance[]): { host: string; alike: boolean } {
    const channel = (peer.channel ?? "").trim();
    const install = (peer.install ?? "").trim();
    let host = peer.hostname.trim();
    let reached = named;
    if (reached.length > 1 && channel !== "") {
        host += `/${channel}`;
        reached = reached.filter((q) => same(q.channel ?? "", channel));
        if (reached.length > 1 && install !== "") {
            host += `/${install}`;
            reached = reached.filter((q) => same(q.install ?? "", install));
        }
    }
    if (reached.length <= 1) return { host, alike: false };
    if (reached.filter((q) => q.port === peer.port).length > 1 && peer.install_id) return { host: peer.install_id, alike: true };
    return { host: `${host}:${peer.port}`, alike: true };
}

/** The computers other than this one on the LAN, one per running AgentMux, each with the name that reaches exactly it. */
export function computerChoices(peers: readonly LanInstance[], localName: string): ComputerChoice[] {
    const others: LanInstance[] = [];
    for (const p of peers) {
        if (p.hostname.trim() === "" || same(p.hostname, localName) || others.some((q) => sameInstance(q, p))) continue;
        others.push(p);
    }
    const choices = others.map((p): ComputerChoice => {
        const name = p.hostname.trim();
        const channel = (p.channel ?? "").trim();
        const install = (p.install ?? "").trim();
        const named = others.filter((q) => same(q.hostname, name));
        const { host, alike } = hostFor(p, named);
        const sameChannel = named.some((q) => q !== p && same(q.channel ?? "", channel));
        const extra = [channel.toLowerCase() !== "stable" ? channel : "", sameChannel ? install : "", alike ? `${p.address}:${p.port}` : ""].filter((x) => x !== "");
        return { host, label: extra.length > 0 ? `${name} (${extra.join(", ")})` : name, os: p.os };
    });
    return choices.sort((a, b) => a.label.localeCompare(b.label));
}

/** What a finished move says to the person: where the agent is now. */
export function movedLine(answer: Record<string, unknown>, computer: string): string {
    const note = typeof answer.note === "string" ? answer.note : "";
    const warnings = Array.isArray(answer.warnings) ? answer.warnings.filter((w): w is string => typeof w === "string") : [];
    const left = warnings.length > 0 ? ` ${t("agentMove.movedWarnings", { list: warnings.join("; ") })}` : "";
    return `${t("agentMove.moved", { computer })}${note ? ` ${note}` : ""}${left}`;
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
