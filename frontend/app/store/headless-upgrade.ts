// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The tab that started a Headless upgrade (docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md §4.2, §4.3).
//
// The server stops and comes back as another version, so this page's code is the old version's. For an upgrade this tab
// started it keeps a note in `sessionStorage` (it survives a reload of this tab only): the version it was on, the version
// asked for, and how far the restart has been seen to go (`phase`). When the server answers with the new version the tab
// reloads itself, without asking. When the server answers with the version the tab was on *after the tab saw it go down
// while restarting*, the new version did not start (the helper put the old one back) and the page says so. A connection that
// drops and comes back while the old server is still waiting for agents is not that: the phase never got past `asked`.
// Any other tab only gets the status bar's offer to reload.

import { createSignal, untrack } from "solid-js";
import { probeServerVersion, type Probe } from "./headless-upgrade-probe";
import { freshSrvVersion, srvInfo, srvLinkDown, srvLinkDownAt, UI_VERSION } from "./srv-info";

const KEY = "amx-upgrade-started";
/** The new server version this tab already reloaded into, so a page that comes back as the old version does not reload in a loop. */
const VERSION_RELOAD_KEY = "amx-version-reload";

/** How far this tab has seen the restart go: it asked; the server said it is restarting; and then the connection went down. */
export type Phase = "asked" | "restarting" | "down";

/** What the tab remembers of an upgrade it started. */
export type Started = {
    /** The version this page (and the server) was on. */
    from: string;
    /** The version asked for. */
    to: string;
    phase: Phase;
};

const PHASES: readonly string[] = ["asked", "restarting", "down"];

function read(): Started | null {
    try {
        const raw = window.sessionStorage.getItem(KEY);
        if (!raw) return null;
        const s = JSON.parse(raw) as Partial<Started>;
        return typeof s.from === "string" && typeof s.to === "string" && PHASES.includes(String(s.phase)) ? (s as Started) : null;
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

function keep(s: Started | null): void {
    write(s);
    setStarted(s);
}

/** This tab started an upgrade to `to` just now (the server is waiting for agents, then restarts). */
export function noteUpgradeStarted(to: string): void {
    keep({ from: srvInfo()?.version ?? UI_VERSION, to, phase: "asked" });
}

/** The upgrade this tab started is over or was cancelled: forget it. */
export function clearUpgradeStarted(): void {
    keep(null);
}

/** The new server version this tab last reloaded into, when a fresh connection showed it; null when none. */
export function readVersionReloadAttempt(): string | null {
    try {
        return window.sessionStorage.getItem(VERSION_RELOAD_KEY);
    } catch {
        return null;
    }
}

function noteVersionReloadAttempt(version: string): void {
    try {
        window.sessionStorage.setItem(VERSION_RELOAD_KEY, version);
    } catch {
        // No tab storage: the attempt is not remembered, and a stale cached page could reload again.
    }
}

function clearVersionReloadAttempt(): void {
    try {
        window.sessionStorage.removeItem(VERSION_RELOAD_KEY);
    } catch {
        // Nothing to clear.
    }
}

/** What a fresh connection whose server says `serverVersion` should do to this page. Pure, for the tests. */
export type VersionAction = "none" | "reload" | "mismatch";

/**
 * `reload` when the server's version differs from this page's and this tab has not already tried reloading into that
 * version; `mismatch` when it has (the reload came back as the old page, so the page says so with a Reload button
 * instead of waiting for ever or looping); `none` when the versions agree.
 */
export function versionAction(serverVersion: string | undefined, uiVersion: string, attempted: string | null): VersionAction {
    if (serverVersion === undefined || serverVersion === uiVersion) return "none";
    return attempted === serverVersion ? "mismatch" : "reload";
}

/**
 * Called on every fresh connection with the server version it reported (`freshSrvVersion`), for any open Headless page
 * (the one that started the upgrade or any other tab). Equal versions clear the reload guard; a changed version
 * reloads this page once, and a page that comes back still old reports `mismatch` so the overlay offers Reload.
 */
export function actOnVersion(serverVersion: string | undefined, reload: () => void): VersionAction {
    if (serverVersion === undefined) return "none";
    if (untrack(srvInfo)?.serverKind !== "headless") return "none";
    const action = versionAction(serverVersion, UI_VERSION, readVersionReloadAttempt());
    if (action === "none") {
        clearVersionReloadAttempt();
    } else if (action === "reload") {
        noteVersionReloadAttempt(serverVersion);
        reload();
    }
    return action;
}

/**
 * A socket that never reconnects cannot report the new version in `srvinfo`: when the connection is down and the public
 * health probe answers a changed version, reload this page once by the same guard (`actOnVersion`). A probe answer of
 * this page's own version does not reload, so a page whose sign-in ended cannot loop.
 */
export function actOnProbeVersion(serverVersion: string | undefined, linkDown: boolean, reload: () => void): VersionAction {
    if (!linkDown || serverVersion === undefined) return "none";
    return actOnVersion(serverVersion, reload);
}

/** The version the last public health probe answered, if any. */
export function probeVersion(): string | undefined {
    return probe()?.version ?? undefined;
}

/**
 * How far the restart has gone, given what the server's status says (`state`: the release's download state) and whether the
 * connection is down. Only forward: a status of `restarting` moves `asked` on, and a lost connection moves `restarting` on.
 * A lost connection while the server is still waiting for agents (`asked`) is only a lost connection.
 */
export function nextPhase(phase: Phase, state: string | undefined, linkDown: boolean): Phase {
    if (phase === "asked" && state === "restarting") return linkDown ? "down" : "restarting";
    if (phase === "restarting" && linkDown) return "down";
    return phase;
}

/** What the page does about an upgrade it started, from what the server says now. */
type Outcome =
    /** Nothing to do yet: the old server is still there (waiting for agents or restarting), or the connection is down. */
    | { kind: "waiting" }
    /** The new version answered: reload the tab. */
    | { kind: "reload" }
    /** The server went down while restarting and the old version answered after it: the new one did not start. */
    | { kind: "rolled-back"; from: string; to: string };

/**
 * `serverVersion` is what the *current* connection's `srvinfo` said (`freshSrvVersion`), never an earlier connection's.
 * `underway`: the server still says an upgrade is waiting or restarting, which a restarted old version does not.
 */
export function outcomeOf(s: Started, serverVersion: string | undefined, underway: boolean): Outcome {
    if (serverVersion === s.to) return { kind: "reload" };
    if (s.phase === "down" && serverVersion === s.from && !underway) return { kind: "rolled-back", from: s.from, to: s.to };
    return { kind: "waiting" };
}

/** Is a download state one of an upgrade that is under way? */
function underwayState(state: string | undefined): boolean {
    return state === "waiting" || state === "restarting";
}

/** How long the new version may answer the health route while this page's own connection still has not said so, before the page says
 *  it was signed out by the upgrade (a session that survives reconnects within a few seconds). */
export const SIGNED_OUT_AFTER_MS = 8_000;
/** How long the connection must be down before any open page in a browser (Headless or AgentMux Web) gets the full-page Reconnecting cover. */
export const RECONNECT_GRACE_MS = 5_000;
/** How long the cover waits for the new version before it says what it knows and offers Reload. */
export const GIVE_UP_AFTER_MS = 120_000;
/** How often the health route is asked while the cover is up. */
const PROBE_EVERY_MS = 2_000;

/** What the overlay shows; `hidden` when this tab has no upgrade to show. */
export type View =
    | { kind: "hidden" }
    | { kind: "upgrading"; to: string; step: "waiting" | "stopping" | "starting" | "answering"; platform: string }
    /** The new version answers but this page is not signed in to it: sign in again. */
    | { kind: "signed-out"; to: string }
    /** The new version has not taken this page over in the time allowed: what is known, and Reload. */
    | { kind: "stalled"; to: string; answering: string | null }
    | { kind: "rolled-back"; from: string; to: string; reason: string | null }
    /** Any open page in a browser whose connection is down: the server is given time to answer. */
    | { kind: "reconnecting" }
    /** Any open page in a browser whose connection is still down while the server answers its public route. */
    | { kind: "signed-out-restart"; answering: string | null }
    /** Any open page in a browser whose connection is still down after the time allowed: what is known, and Reload. */
    | { kind: "unreachable"; answering: string | null }
    /** A page that reloaded into the new server version but came back as the old version still. */
    | { kind: "version-mismatch"; server: string };

/** Where the wait stands: how long the cover has been up, and how long the new version has answered the health route
 *  without this page's own connection saying so (0 when it has not). */
type Waited = { coverMs: number; answeringMs: number; answering: string | null };

const [probe, setProbe] = createSignal<Probe | null>(null);
const [coverSince, setCoverSince] = createSignal<number | null>(null);
const [answeringSince, setAnsweringSince] = createSignal<number | null>(null);
const [nowMs, setNowMs] = createSignal(Date.now());

/** The overlay's one line about where the upgrade is, as a key of the dictionary (`headlessUpgrade.step.<this>`). */
export function stepOf(state: string | undefined, linkDown: boolean, newAnswering = false): "waiting" | "stopping" | "starting" | "answering" {
    if (state === "waiting") return "waiting";
    if (newAnswering) return "answering";
    if (state === "restarting" && !linkDown) return "stopping";
    return "starting";
}

/** The servers whose page is a browser tab: only there does a lost connection cover the page. */
const COVERED_KINDS: readonly string[] = ["headless", "web"];

export function viewOf(
    s: Started | null,
    outcome: Outcome | null,
    state: string | undefined,
    linkDown: boolean,
    reason: string | null,
    waited: Waited = { coverMs: 0, answeringMs: 0, answering: null },
    platform = "",
    versionMismatch: string | null = null,
    serverKind = "",
    linkDownMs = 0,
): View {
    if (!s) {
        if (versionMismatch) return { kind: "version-mismatch", server: versionMismatch };
        if (!COVERED_KINDS.includes(serverKind) || !linkDown || linkDownMs < RECONNECT_GRACE_MS) return { kind: "hidden" };
        // A page that did not start the upgrade has no note to say what version is coming: the public health route
        // tells it the server is answering while this page's own connection has not joined it.
        if (waited.answering && waited.answeringMs >= SIGNED_OUT_AFTER_MS) return { kind: "signed-out-restart", answering: waited.answering };
        if (waited.coverMs >= GIVE_UP_AFTER_MS) return { kind: "unreachable", answering: waited.answering };
        return { kind: "reconnecting" };
    }
    if (outcome?.kind === "rolled-back") return { kind: "rolled-back", from: outcome.from, to: outcome.to, reason };
    // While the server still waits for agents the status bar's panel (with its Cancel) is the place; the page is covered
    // from the moment the server is restarting until the new connection's answer decides (a reload, or the rollback note).
    if (state === "restarting" || s.phase === "down" || (linkDown && s.phase === "restarting")) {
        // The new version answers the public route, yet this page's own connection has not joined it: the sign-in did not survive.
        if (waited.answeringMs >= SIGNED_OUT_AFTER_MS) return { kind: "signed-out", to: s.to };
        // Never waits for ever: after the time allowed it says what it knows.
        if (waited.coverMs >= GIVE_UP_AFTER_MS) return { kind: "stalled", to: s.to, answering: waited.answering };
        return { kind: "upgrading", to: s.to, step: stepOf(state, linkDown, waited.answering === s.to), platform };
    }
    return { kind: "hidden" };
}

/** The overlay's view now, given the download's `state` and its `error` (what the server says about the release). Reads
 *  the signals, so it is called from a component or an effect. */
export function upgradeView(state: string | undefined, reason: string | null): View {
    const s = started();
    const info = srvInfo();
    const serverVersion = freshSrvVersion();
    const outcome = s ? outcomeOf(s, serverVersion, underwayState(state)) : null;
    const now = nowMs();
    const answering = probe()?.version ?? null;
    const waited: Waited = {
        coverMs: coverSince() === null ? 0 : now - (coverSince() as number),
        answeringMs: answeringSince() === null ? 0 : now - (answeringSince() as number),
        answering,
    };
    const kind = info?.serverKind ?? "";
    const linkDown = srvLinkDown();
    const probeV = probe()?.version ?? undefined;
    const candidate = serverVersion ?? (linkDown ? probeV : undefined);
    const mismatch =
        kind === "headless" && candidate !== undefined && versionAction(candidate, UI_VERSION, readVersionReloadAttempt()) === "mismatch"
            ? candidate
            : null;
    const linkAt = srvLinkDownAt();
    const linkDownMs = linkAt === null ? 0 : Math.max(0, now - linkAt);
    return viewOf(s, outcome, state, linkDown, reason, waited, info?.platform ?? "", mismatch, kind, linkDownMs);
}

/** The cover's probe has seen the server answer while this page's connection is down. */
export function serverAnswering(): boolean {
    return answeringSince() !== null;
}

/** Move the clock the reconnect grace is judged by (for the timeout that wakes a page while no cover runs yet). */
export function pulseClock(now = Date.now()): void {
    setNowMs(now);
}

/** What one health answer changes: when the new version was first seen answering while this page's own connection has not said
 *  so (`answeringSince`), and what it said. Pure in what it is given, for the tests. */
export function noteProbe(p: Probe, now: number): void {
    setProbe(p);
    const s = untrack(started);
    const answering =
        s !== null ? p.version === s.to && untrack(freshSrvVersion) !== s.to : p.reachable && p.version !== null && untrack(srvLinkDown);
    if (answering) {
        if (untrack(answeringSince) === null) setAnsweringSince(now);
    } else {
        setAnsweringSince(null);
    }
    setNowMs(now);
}

/**
 * While the cover is up: asks the server's public health route every couple of seconds (the sign-in is not needed for it) and
 * keeps the clock the overlay judges its waiting by. Returns the function that stops it. The cover's start is when this is called.
 */
export function startWatching(doProbe: () => Promise<Probe> = () => probeServerVersion(), every = PROBE_EVERY_MS): () => void {
    setCoverSince(Date.now());
    let stopped = false;
    // One request at a time: a probe still pending when the next tick comes is not asked again.
    let inFlight = false;
    const tick = () => {
        if (stopped) return;
        // The clock the waiting is judged by moves with every tick, whether or not a probe has answered.
        setNowMs(Date.now());
        if (inFlight) return;
        inFlight = true;
        void doProbe()
            .then((p) => {
                if (!stopped) noteProbe(p, Date.now());
            })
            .finally(() => {
                inFlight = false;
            });
    };
    tick();
    const id = setInterval(tick, every);
    return () => {
        stopped = true;
        clearInterval(id);
        setCoverSince(null);
        setAnsweringSince(null);
        setProbe(null);
    };
}

/**
 * A connection has answered with its `srvinfo` (`serverVersion`): the update status this page holds is the last
 * connection's, which is the old server's "restarting" after a restart. Asks for the status again (`load`), for any
 * open page, so a stale "Restarting…" is replaced by what the server that answered says.
 */
export function refreshOnFreshServer(serverVersion: string | undefined, load: () => void): void {
    if (serverVersion !== undefined) untrack(load);
}

/** The person closed the "did not start" note. */
export function dismissUpgradeNote(): void {
    clearUpgradeStarted();
}

/**
 * Called whenever the server's status, its version or the connection changes: moves the phase on, and reloads this tab when
 * the new version answered. Returns what it decided, or null when this tab started no upgrade.
 */
export function actOnServer(state: string | undefined, reload: () => void): Outcome | null {
    let s = started();
    if (!s) return null;
    const phase = nextPhase(s.phase, state, srvLinkDown());
    if (phase !== s.phase) {
        s = { ...s, phase };
        keep(s);
    }
    const outcome = outcomeOf(s, freshSrvVersion(), underwayState(state));
    if (outcome.kind === "reload") {
        clearUpgradeStarted();
        reload();
    }
    return outcome;
}
