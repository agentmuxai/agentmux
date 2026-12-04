// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The tab that started a Headless upgrade (docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md §4.2, §4.3).
//
// The server stops and comes back as another version, so this page's code is the old version's. For an upgrade this tab
// started it keeps a note in `sessionStorage` (it survives a reload of this tab only): which version it was on, which it
// asked for, and how many connections it had made. When the server answers with the new version the tab reloads itself,
// without asking; when a later connection answers with the version it was on, the new version did not start (the helper
// put the old one back) and the page says so. Any other tab only gets the status bar's offer to reload.

import { createSignal } from "solid-js";
import { srvConnections, srvInfo, srvLinkDown, UI_VERSION } from "./srv-info";

const KEY = "amx-upgrade-started";

/** What the tab remembers of an upgrade it started. */
export type Started = {
    /** The version this page (and the server) was on. */
    from: string;
    /** The version asked for. */
    to: string;
    /** `srvConnections()` when it was started: a later connection is the server after the restart. */
    connections: number;
};

function read(): Started | null {
    try {
        const raw = window.sessionStorage.getItem(KEY);
        if (!raw) return null;
        const s = JSON.parse(raw) as Partial<Started>;
        return typeof s.from === "string" && typeof s.to === "string" && typeof s.connections === "number" ? (s as Started) : null;
    } catch {
        return null;
    }
}

function write(s: Started | null): void {
    try {
        if (s) window.sessionStorage.setItem(KEY, JSON.stringify(s));
        else window.sessionStorage.removeItem(KEY);
    } catch {
        // No tab storage: this tab can't carry the upgrade across a reload, and says nothing more about it.
    }
}

const [started, setStarted] = createSignal<Started | null>(read());

/** This tab started an upgrade to `to` just now (the server is waiting for agents, then restarts). */
export function noteUpgradeStarted(to: string): void {
    const s: Started = { from: srvInfo()?.version ?? UI_VERSION, to, connections: srvConnections() };
    write(s);
    setStarted(s);
}

/** The upgrade this tab started is over or was cancelled: forget it. */
export function clearUpgradeStarted(): void {
    write(null);
    setStarted(null);
}

/** What the page does about an upgrade it started, from what the server says now. */
export type Outcome =
    /** Nothing to do yet: the old server is still there (waiting for agents), or the connection is down. */
    | { kind: "waiting" }
    /** The new version answered: reload the tab. */
    | { kind: "reload" }
    /** A later connection reached the version the tab was on: the new one did not start. */
    | { kind: "rolled-back"; from: string; to: string };

export function outcomeOf(s: Started, serverVersion: string | undefined, connections: number): Outcome {
    if (serverVersion === s.to) return { kind: "reload" };
    if (serverVersion === s.from && connections > s.connections) return { kind: "rolled-back", from: s.from, to: s.to };
    return { kind: "waiting" };
}

/** What the overlay shows; `hidden` when this tab has no upgrade to show. */
export type View =
    | { kind: "hidden" }
    | { kind: "upgrading"; to: string; step: "waiting" | "stopping" | "starting" }
    | { kind: "rolled-back"; from: string; to: string; reason: string | null };

/** The overlay's one line about where the upgrade is, as a key of the dictionary (`headlessUpgrade.step.<this>`). */
export function stepOf(state: string | undefined, linkDown: boolean): "waiting" | "stopping" | "starting" {
    if (state === "waiting") return "waiting";
    if (state === "restarting" && !linkDown) return "stopping";
    return "starting";
}

export function viewOf(s: Started | null, outcome: Outcome | null, state: string | undefined, linkDown: boolean, reason: string | null): View {
    if (!s) return { kind: "hidden" };
    if (outcome?.kind === "rolled-back") return { kind: "rolled-back", from: outcome.from, to: outcome.to, reason };
    // While the server still waits for agents the status bar's panel (with its Cancel) is the place; the page is covered
    // from the moment the server is restarting, or lost.
    if (state === "restarting" || linkDown) return { kind: "upgrading", to: s.to, step: stepOf(state, linkDown) };
    return { kind: "hidden" };
}

/** The overlay's view now, given the download's `state` and its `error` (what the server says about the release). Reads
 *  the signals, so it is called from a component or an effect. */
export function upgradeView(state: string | undefined, reason: string | null): View {
    const s = started();
    const outcome = s ? outcomeOf(s, srvInfo()?.version, srvConnections()) : null;
    return viewOf(s, outcome, state, srvLinkDown(), reason);
}

/** The person closed the "did not start" note. */
export function dismissUpgradeNote(): void {
    clearUpgradeStarted();
}

/** Called when the server's version or connection changes: reload for the new version. Returns what it decided. */
export function actOnServer(reload: () => void): Outcome | null {
    const s = started();
    if (!s) return null;
    const outcome = outcomeOf(s, srvInfo()?.version, srvConnections());
    if (outcome.kind === "reload") {
        clearUpgradeStarted();
        reload();
    }
    return outcome;
}
