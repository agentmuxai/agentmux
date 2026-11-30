// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A link that names the computer its place is on (`host=machine[/channel]`, build 4d of
 * docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md). This app opens only its own places: for another computer it
 * opens nothing, and says which computer and how it stands on this network, with the link to open there. It never
 * reads from the peer or asks it to open anything. A link that names this computer opens here.
 */

import { formatLink, type ParsedDeepLink } from "./parse";
import type { OpenOutcome } from "./open-types";

/** A computer this app sees on the network (srv's LAN peers). */
export interface PeerSighting {
    hostname: string;
    channel: string;
    /** Unix ms it was last seen. */
    seenAtMs: number;
}

/** A peer not seen for this long is offline (the Swarm's rule, `swarm_remote.rs` `STALE_AFTER_MS`). */
export const PEER_STALE_AFTER_MS = 60_000;

/**
 * Whether `host` is this computer, srv's machine `self` (names compare case-insensitively). Only a bare machine name
 * is: with a channel it names one AgentMux of several on that computer, and this app doesn't know its own channel.
 */
export function namesThisComputer(host: string, self: string): boolean {
    return !!self && !host.includes("/") && host === self.toLowerCase();
}

/** The peers `host` names: by machine, and by channel when it gives one. */
function sightings(host: string, peers: PeerSighting[]): PeerSighting[] {
    const [machine, channel] = host.split("/");
    return peers.filter((p) => p.hostname.toLowerCase() === machine && (channel === undefined || p.channel.toLowerCase() === channel));
}

function minutes(ms: number): string {
    const m = Math.max(1, Math.round(ms / 60_000));
    return m === 1 ? "a minute" : `${m} minutes`;
}

/** The answer for a link whose place is on `link.host`: refused, saying where it is and how that computer stands. */
export function onAnotherComputer(link: ParsedDeepLink & { host: string }, label: string, peers: PeerSighting[], now: number): OpenOutcome {
    const host = link.host;
    const seen = sightings(host, peers);
    const latest = Math.max(0, ...seen.map((p) => p.seenAtMs));
    const there = formatLink({ ...link, host: null });
    let text: string;
    if (seen.length === 0) text = `That place is on ${host}, and no computer of that name is on your network.`;
    else if (now - latest > PEER_STALE_AFTER_MS) text = `That place is on ${host}, which hasn't been seen on your network for ${minutes(now - latest)}.`;
    else text = `That place is on ${host}. AgentMux opens a place only on the computer it is on.`;
    return {
        outcome: "refused",
        label,
        reason: { code: "on_another_computer", text },
        remedy: { text: `Open ${there} on ${host}.`, link: there },
    };
}

/** srv's LAN peers as sightings (`LanInstance`: unix seconds; seen is the later of a sighting and an answered poll). */
export function peersOf(instances: { hostname: string; channel?: string; last_seen: number; last_polled_ok?: number }[]): PeerSighting[] {
    return instances.map((i) => ({ hostname: i.hostname, channel: i.channel ?? "", seenAtMs: Math.max(i.last_seen, i.last_polled_ok ?? 0) * 1000 }));
}
