// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the pairing panels say, apart from drawing it: which sessions need the person, which machines can be asked, what a pairing is called.

import type { LanInstance } from "@/types/rpc/LanInstance";
import type { LegacyPeer, Pairing, PairingList, PairSession, Refusal } from "./lan-pairing-state";

/** What the person calls a paired machine: their own nickname, else the name that machine shows, else its host. */
export function pairingLabel(p: Pick<Pairing, "nickname" | "name" | "host" | "install_id">): string {
    return p.nickname || p.name || p.host || p.install_id;
}

/** What a session names its other side: the person's name as claimed, else the host. */
export function sessionLabel(s: Pick<PairSession, "name" | "host" | "install_id">): string {
    return s.name || s.host || s.install_id;
}

/** Whether a session is still going (not ended, not failed). */
export function isOpen(s: PairSession): boolean {
    return s.phase !== "failed" && s.phase !== "done";
}

/** Requests from other machines that wait for this person's Pair or Ignore. */
export function incomingRequests(list: PairingList): PairSession[] {
    return list.sessions.filter((s) => s.role === "asked" && s.phase === "hello");
}

/** Sessions the person is in the middle of (everything open except an unanswered request). */
export function activeSessions(list: PairingList): PairSession[] {
    return list.sessions.filter((s) => isOpen(s) && !(s.role === "asked" && s.phase === "hello"));
}

/**
 * Sessions that ended without a pairing: each is a line, so a failed attempt is never silent. One line per machine (the latest), and none for a
 * machine the person is already pairing with again: the old line would sit above the new step and say what is no longer true.
 */
export function failedSessions(list: PairingList): PairSession[] {
    const latest = new Map<string, PairSession>();
    for (const s of list.sessions) {
        if (s.phase !== "failed" || openSessionWith(list, s.install_id)) continue;
        const seen = latest.get(s.install_id);
        if (!seen || s.expires_at >= seen.expires_at) latest.set(s.install_id, s);
    }
    return [...latest.values()];
}

/** A session with the host the network shows for its machine, when the session itself has no name or host yet (the asking side, before the other answers). */
export function withPeerHost(s: PairSession, peers: readonly LanInstance[]): PairSession {
    if (s.name || s.host) return s;
    return { ...s, host: peers.find((p) => !!s.install_id && p.install_id === s.install_id)?.hostname ?? "" };
}

/** Whether a failed pairing ended because a person cancelled it (here or there), which is not a mismatch. */
export function endedByCancel(s: Pick<PairSession, "failed">): boolean {
    return /cancel/i.test(s.failed ?? "");
}

/** What tells two machines of one name apart in the list of machines to pair with: its system, its version and, off the stable channel, its channel. */
export function peerDetail(peer: Pick<LanInstance, "os" | "version" | "channel">): string {
    const parts = [peer.os, peer.version ? `v${peer.version}` : ""];
    if (peer.channel && peer.channel !== "stable") parts.push(peer.channel);
    return parts.filter(Boolean).join(" · ");
}

/** The session with `installId` that is open, if any. */
export function openSessionWith(list: PairingList, installId: string): PairSession | undefined {
    return list.sessions.find((s) => s.install_id === installId && isOpen(s));
}

/**
 * Whether the other computer is signed in to the same account as this one. A person id is `acct:` and a hash of the account's id, the same
 * on every install of one account and never the account's id or email, and each side sends its own in the pairing: so equal `acct:` ids
 * are one account, and nothing about the account is sent beyond what pairing already sends. A signed-out computer's id is `loc:` and
 * matches nothing. It decides only what the screen leads with; the answer is still the person's, and the lower of the two is the one recorded.
 */
export function sameAccount(mine: string | undefined, theirs: string | undefined): boolean {
    return !!mine && mine === theirs && mine.startsWith("acct:");
}

/** The machines on the network the person can ask: they announce an install id and are neither paired nor in a session. */
export function askable(peers: readonly LanInstance[], list: PairingList): LanInstance[] {
    const paired = new Set(list.pairings.map((p) => p.install_id));
    const seen = new Set<string>();
    const out: LanInstance[] = [];
    for (const peer of peers) {
        const id = peer.install_id;
        if (!id || id === list.me.install_id || paired.has(id) || seen.has(id) || openSessionWith(list, id)) continue;
        seen.add(id);
        out.push(peer);
    }
    return out;
}

/** Machines that tried to reach this one and were refused, with a name where the network still shows them. */
export function refusalLines(list: PairingList, peers: readonly LanInstance[]): { refusal: Refusal; host: string }[] {
    return list.refusals
        .filter((r) => r.count > 0)
        .map((refusal) => ({ refusal, host: peers.find((p) => !!refusal.install_id && p.install_id === refusal.install_id)?.hostname ?? "" }));
}

/** Whole seconds left until `endsAt` (epoch seconds), never below zero. */
export function secondsLeft(endsAt: number, nowSecs: number): number {
    return Math.max(0, Math.floor(endsAt - nowSecs));
}

/** "1:05" for sixty-five seconds. */
export function clock(seconds: number): string {
    const m = Math.floor(seconds / 60);
    return `${m}:${String(seconds % 60).padStart(2, "0")}`;
}

/** The code as two groups of three digits, which is how a person reads it out. */
export function groupedCode(code: string): string {
    return code.length === 6 ? `${code.slice(0, 3)} ${code.slice(3)}` : code;
}

/** Whether `code` is six digits once spaces and dashes are taken out, so the button waits until it could be right. */
export function isCodeComplete(typed: string): boolean {
    return typed.replace(/[^0-9]/g, "").length === 6;
}

/** The legacy peers still waiting for the person (all of them, until the list is empty). */
export function legacyWaiting(list: PairingList): LegacyPeer[] {
    return list.legacy;
}

/** How many things need the person now: requests, open sessions and machines waiting to be confirmed. The status bar's pill shows it. */
export function attentionCount(list: PairingList): number {
    return incomingRequests(list).length + activeSessions(list).length + list.legacy.length;
}

/** Epoch seconds of a day's end as a short date for "its grace ends on ..." */
export function dayOf(epochSecs: number, locale?: string): string {
    return new Date(epochSecs * 1000).toLocaleDateString(locale, { month: "short", day: "numeric" });
}

/** A reason from the backend as the start of a sentence: it arrives in lower case. */
export function sentence(text: string): string {
    const t = text.trim();
    return t === "" ? "" : t[0].toUpperCase() + t.slice(1);
}
