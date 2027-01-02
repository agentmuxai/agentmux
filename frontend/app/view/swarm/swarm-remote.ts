// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Swarm's sections for other AgentMux instances: one per host and channel,
 * below this instance's own tree.
 * docs/specs/SPEC_SWARM_OTHER_HOSTS_AND_CHANNELS_2026_10_02.md section 3.
 *
 * The data comes from `swarm.other-instances` (crates/srv-core/src/backend/swarm_remote.rs).
 * It lists this machine's other channels and the LAN hosts (Phases 1 and 2),
 * with each agent's state and summary line where its instance reports them
 * (Phase 4); cloud installs arrive later as more hosts with their own `tier`.
 */

import { t } from "@/app/i18n/i18n";
import { formatAgoPrecise } from "@/util/format-time";
import type { UnavailableReason } from "@/app/store/agent-status";
import type { AgentDisplayStatus } from "./swarm-view";
import { sameValue } from "./swarm-node-identity";
import type { RuntimeKind } from "@/types/rpc/RuntimeKind";
import type { SeatSummary } from "@/types/rpc/SeatSummary";

/** An agent's state as its own instance reports it (srv `agent_state::AgentState`). */
export type RemoteAgentState = "working" | "waiting" | "idle" | "stopped" | "error" | "limited" | "signed_out";

export interface RemoteAgent {
    name: string;
    block_id: string;
    /** Absent when its instance gave no state: a build from before it did. */
    status?: RemoteAgentState;
    /** Its summary line, as its instance shares it (srv `backend::agent_line`).
     *  Absent when that instance shares none. */
    line?: string;
    /** Its provider id (`claude`, `codex`, ...), a known one only; absent from
     *  an older build (docs/specs/SPEC_SWARM_REFINEMENTS_2026_10_17.md §3). */
    provider?: string;
    /** Its seat as its instance reports it (a LAN peer's `agent_seats`; srv
     *  bounds it). Absent when it has none, or its instance shares none
     *  (docs/specs/SPEC_AGENT_SEATS_IN_THE_UI_2026_10_23.md §5). Self-reported:
     *  read it through `readSeatMeta`, which drops an unknown role. */
    seat?: SeatSummary;
    /** The account it runs on, as the id every machine agrees on (srv `identity::stable_account`: a provider
     *  and a hash, never an email). A LAN peer's agents only; absent when its instance reported none. */
    account?: string;
    /** This computer's own label for that account, when the same account is signed in here. */
    account_label?: string;
    /** Where it runs, as its instance reports it (`agent_kinds`). Absent when that instance said
     *  nothing (an older build): show no kind then, never a guess. */
    runtime?: RuntimeKind;
}

export interface RemoteChannel {
    channel: string;
    seen_at_ms: number;
    stale: boolean;
    /** The instance's operating system as it advertised it (`windows`,
     *  `macos`, `linux`). Absent or empty for a peer from before it was
     *  advertised. Display only. */
    os?: string;
    agents: RemoteAgent[];
    /** The computer this one paired with to watch its agents that this instance is (its id), when it is one: set by srv
     *  from the instance's address, name and channel (a pairing is one instance's; a host's name alone can't say). */
    paired_computer?: string;
    /** The install id of one of my own computers, paired or not: what `remotepane.ask` takes. */
    my_computer?: string;
}

export interface RemoteHost {
    host_id: string;
    display_name: string;
    tier: "host" | "lan" | "cloud";
    channels: RemoteChannel[];
    /** Set when this computer's record is of a format this build cannot read (a newer AgentMux wrote it): the host has no
     *  agents then, and nothing it says is verified. `version` is the AgentMux version its record says, empty when none. */
    needs_newer?: { version: string };
}

export interface SwarmOtherInstances {
    hostname: string;
    channel: string;
    hosts: RemoteHost[];
    /** How srv's read of the account's other installs went: `off` (signed out, or the relay has no list), `ok`, or
     *  `unavailable` (the last read failed). Absent from an older srv. */
    cloud?: "off" | "ok" | "unavailable";
}

const withoutSeen = (data: SwarmOtherInstances): unknown => ({
    ...data,
    hosts: data.hosts.map((host) => ({ ...host, channels: host.channels.map((ch) => ({ ...ch, seen_at_ms: 0 })) })),
});

/** Whether `next` shows the same as `previous`: equal but for last-seen times, which move with every answer. Never while
 *  anything in it is stale: that row says how long ago it was seen, as of when it was drawn. */
export function sameAnswer(previous: SwarmOtherInstances | null, next: SwarmOtherInstances | null): boolean {
    if (previous === next) return true;
    if (!previous || !next || next.hosts.some((host) => host.channels.some((ch) => ch.stale))) return false;
    return sameValue(withoutSeen(previous), withoutSeen(next));
}

/** One section the view renders. */
export interface RemoteSection {
    /** Stable across refreshes: the collapse state is keyed on it. */
    key: string;
    /** The host's own name, without the channel the title may add. */
    host: string;
    /** The paired computer this host is (its id), when this computer is paired with it. */
    pairedComputer?: string;
    /** One of my own computers, by install id: asked to offer its agents again when no pairing to watch it is kept. */
    myComputer?: string;
    title: string;
    /** How it was found, shown as a badge: trust and freshness differ. */
    badge: string;
    tier: RemoteHost["tier"];
    /** "Windows", "macOS" or "Linux"; null when unknown (never guessed). */
    platform: string | null;
    stale: boolean;
    seenAtMs: number;
    agents: RemoteAgent[];
}

const PLATFORM_LABELS: Record<string, string> = { windows: "Windows", macos: "macOS", linux: "Linux" };

/** The tag for an advertised platform. Only the three known values get one:
 *  the value is self-reported by a peer, so anything else shows no tag
 *  (docs/specs/SPEC_SWARM_REMOTE_AGENTS_PLATFORM_TAG_AND_SELECTION_2026_10_03.md §3). */
export function platformLabel(os: string | null | undefined): string | null {
    return os && Object.hasOwn(PLATFORM_LABELS, os) ? PLATFORM_LABELS[os] : null;
}

const BADGES: Record<RemoteHost["tier"], string> = {
    get host() {
        return t("swarm.badge.thisMachine");
    },
    lan: "LAN",
    get cloud() {
        return t("swarm.badge.cloud");
    },
};
const TIER_ORDER: Record<RemoteHost["tier"], number> = { host: 0, lan: 1, cloud: 2 };

/**
 * Sections in display order, with the owner's naming rule: a host is named alone
 * when it has one channel, and "host · channel" when it has more than one in
 * total. This machine always counts its own channel, so its other channels are
 * always named. Sections with no agents are left out.
 */
export function remoteSections(data: SwarmOtherInstances | null | undefined): RemoteSection[] {
    if (!data) return [];
    const hosts = [...data.hosts].sort(
        (a, b) => TIER_ORDER[a.tier] - TIER_ORDER[b.tier] || a.display_name.localeCompare(b.display_name)
    );
    const out: RemoteSection[] = [];
    for (const host of hosts) {
        // A computer a newer AgentMux wrote is a note (`newerHostNotes`), never agents: nothing its record says is verified.
        if (host.needs_newer) continue;
        const channelsOnHost = host.channels.length + (host.tier === "host" ? 1 : 0);
        for (const ch of [...host.channels].sort((a, b) => a.channel.localeCompare(b.channel))) {
            if (ch.agents.length === 0) continue;
            out.push({
                key: `${host.host_id}/${ch.channel}`,
                host: host.display_name,
                pairedComputer: ch.paired_computer,
                myComputer: ch.my_computer,
                title: channelsOnHost > 1 ? `${host.display_name} · ${ch.channel}` : host.display_name,
                badge: BADGES[host.tier] ?? host.tier,
                tier: host.tier,
                platform: platformLabel(ch.os),
                stale: ch.stale,
                seenAtMs: ch.seen_at_ms,
                agents: [...ch.agents].sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" })),
            });
        }
    }
    return out;
}

/** A computer whose record this build cannot read because a newer AgentMux wrote it: a note in the list, never agent rows. */
interface NewerHostNote {
    key: string;
    /** The computer's own name, as its record gives it (srv bounds it; the view shows it as text only). */
    host: string;
    /** Its channel and platform, when its record gives them. */
    channel: string;
    platform: string | null;
    /** The AgentMux version its record says, only when it looks like one; empty when none. */
    version: string;
    stale: boolean;
    seenAtMs: number;
}

/** What a version looks like: it is self-reported by a record this build cannot verify, so anything else is not shown. */
const VERSION_SHAPE = /^[0-9][0-9A-Za-z.+-]{0,31}$/;

/** A version a computer says it runs, when it looks like one. */
export function shownVersion(version: unknown): string | undefined {
    return typeof version === "string" && VERSION_SHAPE.test(version) ? version : undefined;
}

/** The computers that need a newer AgentMux, in the host list's order. These are not sections: they have no agents to list,
 *  so they never reach a row, a selection, a broadcast or the Atlas, whatever their record claims. */
export function newerHostNotes(data: SwarmOtherInstances | null | undefined): NewerHostNote[] {
    if (!data) return [];
    const out: NewerHostNote[] = [];
    for (const host of data.hosts) {
        if (!host.needs_newer) continue;
        const version = shownVersion(host.needs_newer.version) ?? "";
        const ch = host.channels[0];
        out.push({
            key: host.host_id,
            host: host.display_name,
            channel: ch?.channel ?? "",
            platform: platformLabel(ch?.os),
            version,
            stale: ch?.stale ?? false,
            seenAtMs: ch?.seen_at_ms ?? 0,
        });
    }
    return out.sort((a, b) => a.host.localeCompare(b.host, undefined, { sensitivity: "base" }));
}

/** One remote agent as a row of the Swarm's single list, with the section it
 *  came from for its "where" tag (docs/specs/SPEC_SWARM_REFINEMENTS_2026_10_17.md §5). */
export interface RemoteRow {
    section: RemoteSection;
    agent: RemoteAgent;
}

/** Every remote agent in the sections' order (this machine's other channels,
 *  then LAN, then cloud; by machine; by name). */
export function remoteRows(sections: RemoteSection[]): RemoteRow[] {
    return sections.flatMap((section) => section.agents.map((agent) => ({ section, agent })));
}

/** A row that can be opened: an agent of a computer on the LAN that was seen lately. */
export function isOpenable(row: RemoteRow): boolean {
    return row.section.tier === "lan" && !row.section.stale;
}

/** What a remote agent's status chip shows, in the chip's own terms. */
interface RemoteChip {
    status: AgentDisplayStatus;
    awaitingUser: boolean;
    /** The exact state, for the tooltip. */
    label: string;
    /** Set when the agent can't start a turn: the chip says out of quota or signed out, not idle. */
    unavailable?: UnavailableReason;
}

const REMOTE_CHIPS: Record<RemoteAgentState, RemoteChip> = {
    working: {
        status: "working",
        awaitingUser: false,
        get label() {
            return t("atlas.state.working");
        },
    },
    waiting: {
        status: "working",
        awaitingUser: true,
        get label() {
            return t("atlas.state.waiting");
        },
    },
    idle: {
        status: "idle",
        awaitingUser: false,
        get label() {
            return t("atlas.state.idle");
        },
    },
    stopped: {
        status: "stopped",
        awaitingUser: false,
        get label() {
            return t("atlas.state.stopped");
        },
    },
    error: {
        status: "crashed",
        awaitingUser: false,
        get label() {
            return t("atlas.state.error");
        },
    },
    limited: {
        status: "idle",
        awaitingUser: false,
        unavailable: "limited",
        get label() {
            return t("atlas.state.limited");
        },
    },
    signed_out: {
        status: "idle",
        awaitingUser: false,
        unavailable: "signed_out",
        get label() {
            return t("atlas.state.signedOut");
        },
    },
};

/**
 * The chip for a remote agent, or null for none: no state reported, a state
 * this build doesn't know (the value is self-reported by its instance), or a
 * stale section, whose last state may be long out of date.
 * docs/specs/SPEC_SWARM_OTHER_HOSTS_AND_CHANNELS_2026_10_02.md §3.2, §3.4 Phase 4.
 */
export function remoteChip(status: string | null | undefined, stale: boolean): RemoteChip | null {
    if (stale || !status || !Object.hasOwn(REMOTE_CHIPS, status)) return null;
    return REMOTE_CHIPS[status as RemoteAgentState];
}

/**
 * The summary line under a remote agent, or null for none: no line shared, or a
 * stale section, whose last line may be long out of date, as with the chip.
 * srv already bounds it to one line; the view shows it as text only.
 */
export function remoteLine(line: string | null | undefined, stale: boolean): string | null {
    if (stale || typeof line !== "string") return null;
    return line.trim() || null;
}

/** "seen 2m ago" for a stale section, from Unix ms. */
export function seenAgo(seenAtMs: number, nowMs: number): string {
    return t("swarm.remote.seen", { ago: formatAgoPrecise(seenAtMs, nowMs) });
}
