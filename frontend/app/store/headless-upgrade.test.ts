// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The tab that started a Headless upgrade: when it reloads, when it says the new version did not start, and what it shows.

import { createEffect, createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { acceptAppUpdate, appUpdate, clearStaleRestarting, type AppUpdateStatus } from "./app-update";
import {
    actOnProbeVersion,
    actOnServer,
    actOnVersion,
    clearUpgradeStarted,
    nextPhase,
    noteUpgradeStarted,
    outcomeOf,
    pulseClock,
    readVersionReloadAttempt,
    refreshOnFreshServer,
    stepOf,
    serverAnswering,
    upgradeView,
    versionAction,
    viewOf,
    type Started,
} from "./headless-upgrade";
import { GIVE_UP_AFTER_MS, RECONNECT_GRACE_MS, SIGNED_OUT_AFTER_MS, noteProbe, startWatching } from "./headless-upgrade";
import { versionFrom, probeServerVersion } from "./headless-upgrade-probe";
import { UI_VERSION, freshSrvVersion, noteSrvConnectionLost, noteSrvConnectionOpened, onSrvInfo } from "./srv-info";

const asked: Started = { from: "0.60.54", to: "0.60.55", phase: "asked" };
const down: Started = { ...asked, phase: "down" };

describe("how far the restart has gone", () => {
    it("moves only forward, and a lost connection while agents are waited for is only a lost connection", () => {
        expect(nextPhase("asked", "waiting", true)).toBe("asked");
        expect(nextPhase("asked", "waiting", false)).toBe("asked");
        expect(nextPhase("asked", "restarting", false)).toBe("restarting");
        expect(nextPhase("asked", "restarting", true)).toBe("down");
        expect(nextPhase("restarting", "restarting", false)).toBe("restarting");
        expect(nextPhase("restarting", undefined, true)).toBe("down");
        expect(nextPhase("down", "ready", false)).toBe("down");
        expect(nextPhase("down", undefined, false)).toBe("down");
    });
});

describe("what the tab does about an upgrade it started", () => {
    it("reloads when the current connection says the version asked for", () => {
        expect(outcomeOf(asked, "0.60.55", true)).toEqual({ kind: "reload" });
        expect(outcomeOf(down, "0.60.55", false)).toEqual({ kind: "reload" });
    });

    it("says the new version did not start only after the server was seen going down, and the old one answers with no upgrade under way", () => {
        expect(outcomeOf(down, "0.60.54", false)).toEqual({ kind: "rolled-back", from: "0.60.54", to: "0.60.55" });
        // The old server that is still there (waiting for agents, or restarting) is no rollback.
        expect(outcomeOf(down, "0.60.54", true)).toEqual({ kind: "waiting" });
        // A connection that was lost and came back while agents were waited for: the phase never got past `asked`.
        expect(outcomeOf(asked, "0.60.54", false)).toEqual({ kind: "waiting" });
        expect(outcomeOf({ ...asked, phase: "restarting" }, "0.60.54", false)).toEqual({ kind: "waiting" });
    });

    it("waits while the new connection has said nothing yet, or a version that is neither", () => {
        expect(outcomeOf(down, undefined, false)).toEqual({ kind: "waiting" });
        expect(outcomeOf(down, "0.60.99", false)).toEqual({ kind: "waiting" });
    });
});

describe("what the overlay says", () => {
    it("names the step by where the server and the connection are", () => {
        expect(stepOf("waiting", false)).toBe("waiting");
        expect(stepOf("restarting", false)).toBe("stopping");
        expect(stepOf("restarting", true)).toBe("starting");
        expect(stepOf(undefined, true)).toBe("starting");
    });

    it("covers the page from the restart, or a lost connection after the server said it was restarting, and not while agents are waited for", () => {
        const waiting = { kind: "waiting" } as const;
        expect(viewOf(null, null, "restarting", false, null)).toEqual({ kind: "hidden" });
        expect(viewOf(asked, waiting, "waiting", false, null)).toEqual({ kind: "hidden" });
        expect(viewOf(asked, waiting, "waiting", true, null)).toEqual({ kind: "hidden" });
        expect(viewOf(asked, waiting, "ready", false, null)).toEqual({ kind: "hidden" });
        expect(viewOf(asked, waiting, "restarting", false, null)).toEqual({ kind: "upgrading", to: "0.60.55", step: "stopping", platform: "" });
        expect(viewOf(down, waiting, "restarting", true, null)).toEqual({ kind: "upgrading", to: "0.60.55", step: "starting", platform: "" });
        expect(viewOf(down, waiting, undefined, true, null)).toEqual({ kind: "upgrading", to: "0.60.55", step: "starting", platform: "" });
    });

    it("shows the rollback with the reason the server has", () => {
        const back = outcomeOf(down, "0.60.54", false);
        expect(viewOf(down, back, "ready", false, "The upgrade to 0.60.55 did not finish: it did not answer")).toEqual({
            kind: "rolled-back",
            from: "0.60.54",
            to: "0.60.55",
            reason: "The upgrade to 0.60.55 did not finish: it did not answer",
        });
        expect(viewOf(down, back, "ready", false, null)).toMatchObject({ kind: "rolled-back", reason: null });
    });
});

describe("the note this tab keeps, over a whole upgrade", () => {
    beforeEach(() => {
        window.sessionStorage.clear();
        clearUpgradeStarted();
    });
    afterEach(() => {
        clearUpgradeStarted();
        window.sessionStorage.clear();
    });

    const note = () => JSON.parse(window.sessionStorage.getItem("amx-upgrade-started") ?? "null");

    it("is written when the upgrade starts and gone when it is cleared", () => {
        onSrvInfo({ version: "0.60.54" });
        noteUpgradeStarted("0.60.55");
        expect(note()).toEqual({ from: "0.60.54", to: "0.60.55", phase: "asked" });
        clearUpgradeStarted();
        expect(note()).toBeNull();
        expect(upgradeView("restarting", null)).toEqual({ kind: "hidden" });
    });

    it("reloads once when the new server answers on the next connection, however the old connection's answer lingers", () => {
        const reload = vi.fn();
        onSrvInfo({ version: "0.60.54" });
        noteUpgradeStarted("0.60.55");
        expect(actOnServer("waiting", reload)).toEqual({ kind: "waiting" });
        expect(actOnServer("restarting", reload)).toEqual({ kind: "waiting" });
        expect(note().phase).toBe("restarting");
        noteSrvConnectionLost();
        expect(actOnServer("restarting", reload)).toEqual({ kind: "waiting" });
        expect(note().phase).toBe("down");
        // The new connection is open but has said nothing: the last connection's version is not its answer.
        noteSrvConnectionOpened();
        expect(freshSrvVersion()).toBeUndefined();
        expect(actOnServer(undefined, reload)).toEqual({ kind: "waiting" });
        expect(upgradeView(undefined, null)).toEqual({ kind: "upgrading", to: "0.60.55", step: "starting", platform: "" });
        onSrvInfo({ version: "0.60.55" });
        expect(actOnServer(undefined, reload)).toEqual({ kind: "reload" });
        expect(reload).toHaveBeenCalledTimes(1);
        expect(note()).toBeNull();
        expect(actOnServer(undefined, reload)).toBeNull();
        expect(reload).toHaveBeenCalledTimes(1);
    });

    it("says the new version did not start when the old one answers on a new connection after the server went down restarting", () => {
        const reload = vi.fn();
        onSrvInfo({ version: "0.60.54" });
        noteUpgradeStarted("0.60.55");
        actOnServer("restarting", reload);
        noteSrvConnectionLost();
        actOnServer("restarting", reload);
        noteSrvConnectionOpened();
        // Before the new connection's `srvinfo` there is no verdict, whatever the last connection said.
        expect(upgradeView(undefined, null)).not.toMatchObject({ kind: "rolled-back" });
        onSrvInfo({ version: "0.60.54" });
        expect(actOnServer("ready", reload)).toEqual({ kind: "rolled-back", from: "0.60.54", to: "0.60.55" });
        expect(reload).not.toHaveBeenCalled();
        expect(upgradeView("ready", "why")).toMatchObject({ kind: "rolled-back", reason: "why" });
        // Closing the note ends it, and the tab no longer follows the upgrade.
        clearUpgradeStarted();
        expect(upgradeView("ready", null)).toEqual({ kind: "hidden" });
    });

    it("asks for the status again when a new connection has answered, on any open page", () => {
        const load = vi.fn();
        refreshOnFreshServer("0.60.54", load);
        expect(load).toHaveBeenCalledTimes(1);
        refreshOnFreshServer(undefined, load);
        expect(load).toHaveBeenCalledTimes(1);
        onSrvInfo({ version: "0.60.54" });
        noteUpgradeStarted("0.60.55");
        refreshOnFreshServer("0.60.54", load);
        expect(load).toHaveBeenCalledTimes(2);
    });

    it("does not tie the fresh-connection effect to appUpdate when it clears a stale restarting status", async () => {
        const restarting = {
            state: "available",
            current: "0.60.88",
            latest: "0.60.89",
            url: "https://github.com/agentmuxai/agentmux/releases/tag/v0.60.89",
            checked_ms: 1,
            install: "headless-user",
            can_download: true,
            download: { version: "0.60.89", state: "restarting", received: 0, total: 0, waiting_for: 0, stopping: [] },
        } as AppUpdateStatus;
        acceptAppUpdate(restarting);
        const [version, setVersion] = createSignal<string | undefined>(undefined);
        let loads = 0;
        const dispose = createRoot((dispose) => {
            createEffect(() => {
                refreshOnFreshServer(version(), () => {
                    clearStaleRestarting();
                    loads++;
                });
            });
            return dispose;
        });
        await Promise.resolve();
        setVersion("0.60.89");
        await Promise.resolve();
        expect(loads).toBe(1);
        expect(appUpdate()).toBeNull();
        // A later status on a live connection must not re-run the effect and clear it again.
        acceptAppUpdate(restarting);
        await Promise.resolve();
        expect(loads).toBe(1);
        expect(appUpdate()?.download?.state).toBe("restarting");
        dispose();
        clearStaleRestarting();
    });

    it("is not fooled by a connection that drops and returns while agents are still waited for", () => {
        const reload = vi.fn();
        onSrvInfo({ version: "0.60.54" });
        noteUpgradeStarted("0.60.55");
        actOnServer("waiting", reload);
        noteSrvConnectionLost();
        actOnServer("waiting", reload);
        noteSrvConnectionOpened();
        onSrvInfo({ version: "0.60.54" });
        expect(actOnServer("waiting", reload)).toEqual({ kind: "waiting" });
        expect(note().phase).toBe("asked");
        expect(upgradeView("waiting", null)).toEqual({ kind: "hidden" });
        expect(reload).not.toHaveBeenCalled();
    });
});

describe("when the new version answers the public route but this page is not signed in to it", () => {
    const waiting = { kind: "waiting" } as const;

    it("names the step that says the new version is answering, once the public route has said so", () => {
        expect(stepOf("restarting", true, true)).toBe("answering");
        expect(stepOf("waiting", false, true)).toBe("waiting");
    });

    it("says it was signed out once the new version has answered for a while and this page's connection has not joined it", () => {
        const w = (answeringMs: number) => ({ coverMs: 20_000, answeringMs, answering: "0.60.55" });
        expect(viewOf(down, waiting, undefined, true, null, w(SIGNED_OUT_AFTER_MS - 1))).toMatchObject({ kind: "upgrading", step: "answering" });
        expect(viewOf(down, waiting, undefined, true, null, w(SIGNED_OUT_AFTER_MS))).toEqual({ kind: "signed-out", to: "0.60.55" });
    });

    it("never waits for ever: after the time allowed it says what it knows, and whether the new version answers", () => {
        const silent = { coverMs: GIVE_UP_AFTER_MS, answeringMs: 0, answering: null };
        expect(viewOf(down, waiting, undefined, true, null, silent)).toEqual({ kind: "stalled", to: "0.60.55", answering: null });
        const other = { coverMs: GIVE_UP_AFTER_MS, answeringMs: 0, answering: "0.60.54" };
        expect(viewOf(down, waiting, undefined, true, null, other)).toEqual({ kind: "stalled", to: "0.60.55", answering: "0.60.54" });
        expect(viewOf(down, waiting, undefined, true, null, { ...silent, coverMs: GIVE_UP_AFTER_MS - 1 })).toMatchObject({ kind: "upgrading" });
    });

    it("tells the person which OS may ask for permission, from the server's own platform", () => {
        expect(viewOf(down, waiting, undefined, true, null, undefined, "win32")).toMatchObject({ kind: "upgrading", platform: "win32" });
        expect(viewOf(down, waiting, undefined, true, null, undefined, "darwin")).toMatchObject({ platform: "darwin" });
    });
});

describe("watching the public route while the cover is up", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        window.sessionStorage.clear();
        clearUpgradeStarted();
    });
    afterEach(() => {
        vi.useRealTimers();
        clearUpgradeStarted();
        window.sessionStorage.clear();
    });

    const flush = async () => {
        await vi.advanceTimersByTimeAsync(0);
    };

    it("turns to signed out when the new server answers its health route while its connection is refused, then stops cleanly", async () => {
        onSrvInfo({ version: "0.60.54", platform: "win32" });
        noteUpgradeStarted("0.60.55");
        const reload = vi.fn();
        actOnServer("restarting", reload);
        noteSrvConnectionLost();
        actOnServer("restarting", reload);
        noteSrvConnectionOpened(); // a new connection that the new server will not accept (401): it never says `srvinfo`
        const probe = vi.fn().mockResolvedValue({ reachable: true, version: "0.60.55" });
        const stop = startWatching(probe, 2_000);
        await flush();
        expect(upgradeView(undefined, null)).toMatchObject({ kind: "upgrading", step: "answering", platform: "win32" });
        await vi.advanceTimersByTimeAsync(SIGNED_OUT_AFTER_MS + 2_000);
        expect(upgradeView(undefined, null)).toEqual({ kind: "signed-out", to: "0.60.55" });
        expect(reload).not.toHaveBeenCalled();
        stop();
        const calls = probe.mock.calls.length;
        await vi.advanceTimersByTimeAsync(10_000);
        expect(probe.mock.calls.length).toBe(calls);
        // Stopped: the clocks are cleared, so a later cover starts from nothing.
        expect(upgradeView(undefined, null)).toMatchObject({ kind: "upgrading" });
    });

    it("says what it knows after the time allowed when nothing answers", async () => {
        onSrvInfo({ version: "0.60.54" });
        noteUpgradeStarted("0.60.55");
        actOnServer("restarting", vi.fn());
        noteSrvConnectionLost();
        actOnServer("restarting", vi.fn());
        noteSrvConnectionOpened(); // the reconnect has said nothing: the old connection's version is not an answer
        const stop = startWatching(vi.fn().mockResolvedValue({ reachable: false, version: null }), 2_000);
        await vi.advanceTimersByTimeAsync(GIVE_UP_AFTER_MS + 2_000);
        expect(upgradeView(undefined, null)).toEqual({ kind: "stalled", to: "0.60.55", answering: null });
        stop();
    });

    it("still gives up when the server accepts the connection and never answers, and asks again only when the last request is done", async () => {
        onSrvInfo({ version: "0.60.54" });
        noteUpgradeStarted("0.60.55");
        actOnServer("restarting", vi.fn());
        noteSrvConnectionLost();
        actOnServer("restarting", vi.fn());
        noteSrvConnectionOpened();
        const hung = vi.fn(() => new Promise<never>(() => {}));
        const stop = startWatching(hung, 2_000);
        await vi.advanceTimersByTimeAsync(GIVE_UP_AFTER_MS + 2_000);
        expect(upgradeView(undefined, null)).toEqual({ kind: "stalled", to: "0.60.55", answering: null });
        expect(hung).toHaveBeenCalledTimes(1);
        stop();
    });

    it("does not say signed out when this page's own connection has joined the new version", () => {
        onSrvInfo({ version: "0.60.55" });
        noteUpgradeStarted("0.60.55");
        noteProbe({ reachable: true, version: "0.60.55" }, 1_000);
        noteProbe({ reachable: true, version: "0.60.55" }, 1_000 + SIGNED_OUT_AFTER_MS * 2);
        expect(upgradeView("restarting", null)).not.toMatchObject({ kind: "signed-out" });
    });
});

describe("a page left open across a Headless restart, that did not start the upgrade", () => {
    const waited = (over: Partial<{ coverMs: number; answeringMs: number; answering: string | null }> = {}) => ({
        coverMs: 0,
        answeringMs: 0,
        answering: null,
        ...over,
    });
    const pastGrace = (over: Partial<{ coverMs: number; answeringMs: number; answering: string | null }> = {}) =>
        waited({ coverMs: RECONNECT_GRACE_MS, ...over });

    it("does not cover a working page for a short drop, and says reconnecting once past the grace", () => {
        expect(viewOf(null, null, undefined, true, null, waited(), "", null, "headless", RECONNECT_GRACE_MS - 1)).toEqual({ kind: "hidden" });
        expect(viewOf(null, null, undefined, true, null, waited(), "", null, "headless", RECONNECT_GRACE_MS)).toEqual({ kind: "reconnecting" });
    });

    it("says it is reconnecting while the server is given time to answer", () => {
        expect(viewOf(null, null, undefined, true, null, pastGrace(), "", null, "headless", RECONNECT_GRACE_MS)).toEqual({ kind: "reconnecting" });
    });

    it("leaves a desktop page and a live connection alone", () => {
        expect(viewOf(null, null, undefined, true, null, pastGrace(), "", null, "desktop", RECONNECT_GRACE_MS)).toEqual({ kind: "hidden" });
        expect(viewOf(null, null, undefined, false, null, waited(), "", null, "headless", RECONNECT_GRACE_MS)).toEqual({ kind: "hidden" });
    });

    it("covers an AgentMux Web page too, past the grace, and lets it go when the connection is back", () => {
        vi.useFakeTimers();
        try {
            vi.setSystemTime(1_000_000);
            window.sessionStorage.clear();
            clearUpgradeStarted();
            onSrvInfo({ version: UI_VERSION, serverKind: "web" });
            noteSrvConnectionLost();
            pulseClock(Date.now() + RECONNECT_GRACE_MS - 1);
            expect(upgradeView(undefined, null)).toEqual({ kind: "hidden" });
            pulseClock(Date.now() + RECONNECT_GRACE_MS);
            expect(upgradeView(undefined, null)).toEqual({ kind: "reconnecting" });
            noteSrvConnectionOpened();
            expect(upgradeView(undefined, null)).toEqual({ kind: "hidden" });
        } finally {
            vi.useRealTimers();
            noteSrvConnectionOpened();
        }
    });

    it("knows the server is answering only while the connection is down and an answer names its version", async () => {
        vi.useFakeTimers();
        try {
            window.sessionStorage.clear();
            clearUpgradeStarted();
            onSrvInfo({ version: UI_VERSION, serverKind: "web" });
            noteSrvConnectionLost();
            const probe = vi.fn().mockResolvedValue({ reachable: false, version: null });
            const stop = startWatching(probe, 2_000);
            await vi.advanceTimersByTimeAsync(4_000);
            expect(serverAnswering()).toBe(false);
            probe.mockResolvedValue({ reachable: true, version: UI_VERSION });
            await vi.advanceTimersByTimeAsync(2_000);
            expect(serverAnswering()).toBe(true);
            stop();
            expect(serverAnswering()).toBe(false);
        } finally {
            vi.useRealTimers();
            noteSrvConnectionOpened();
        }
    });

    it("says it was signed out when the server answers its public route for a while and this page has not joined it", () => {
        expect(viewOf(null, null, undefined, true, null, pastGrace({ answering: "0.60.55", answeringMs: SIGNED_OUT_AFTER_MS - 1 }), "", null, "headless", RECONNECT_GRACE_MS)).toEqual({
            kind: "reconnecting",
        });
        expect(viewOf(null, null, undefined, true, null, pastGrace({ answering: "0.60.55", answeringMs: SIGNED_OUT_AFTER_MS }), "", null, "headless", RECONNECT_GRACE_MS)).toEqual({
            kind: "signed-out-restart",
            answering: "0.60.55",
        });
    });

    it("never waits for ever: after the time allowed it says what it knows, with Reload", () => {
        expect(viewOf(null, null, undefined, true, null, pastGrace({ coverMs: GIVE_UP_AFTER_MS - 1 }), "", null, "headless", RECONNECT_GRACE_MS)).toEqual({ kind: "reconnecting" });
        expect(viewOf(null, null, undefined, true, null, pastGrace({ coverMs: GIVE_UP_AFTER_MS }), "", null, "headless", RECONNECT_GRACE_MS)).toEqual({ kind: "unreachable", answering: null });
        expect(viewOf(null, null, undefined, true, null, pastGrace({ coverMs: GIVE_UP_AFTER_MS, answering: "0.60.55" }), "", null, "headless", RECONNECT_GRACE_MS)).toEqual({
            kind: "unreachable",
            answering: "0.60.55",
        });
    });

    it("shows the version mismatch instead of looping when reloading already came back as the old page", () => {
        expect(viewOf(null, null, undefined, false, null, waited(), "", "0.60.55", "headless")).toEqual({ kind: "version-mismatch", server: "0.60.55" });
    });

    it("waits for the grace before the reconnecting cover on the live view too", () => {
        vi.useFakeTimers();
        try {
            vi.setSystemTime(1_000_000);
            window.sessionStorage.clear();
            clearUpgradeStarted();
            onSrvInfo({ version: "0.60.54", serverKind: "headless" });
            noteSrvConnectionLost();
            pulseClock(Date.now() + RECONNECT_GRACE_MS - 1);
            expect(upgradeView(undefined, null)).toEqual({ kind: "hidden" });
            pulseClock(Date.now() + RECONNECT_GRACE_MS);
            expect(upgradeView(undefined, null)).toEqual({ kind: "reconnecting" });
        } finally {
            vi.useRealTimers();
            noteSrvConnectionOpened();
        }
    });

    it("probes the public route and turns signed out after the new version answers while the connection stays down", async () => {
        vi.useFakeTimers();
        try {
            window.sessionStorage.clear();
            clearUpgradeStarted();
            onSrvInfo({ version: "0.60.54", platform: "win32", serverKind: "headless" });
            noteSrvConnectionLost();
            const probe = vi.fn().mockResolvedValue({ reachable: true, version: "0.60.55" });
            const stop = startWatching(probe, 2_000);
            await vi.advanceTimersByTimeAsync(0);
            expect(upgradeView(undefined, null)).toEqual({ kind: "hidden" });
            await vi.advanceTimersByTimeAsync(RECONNECT_GRACE_MS + 1_000);
            expect(upgradeView(undefined, null)).toEqual({ kind: "reconnecting" });
            await vi.advanceTimersByTimeAsync(SIGNED_OUT_AFTER_MS);
            expect(upgradeView(undefined, null)).toEqual({ kind: "signed-out-restart", answering: "0.60.55" });
            stop();
        } finally {
            vi.useRealTimers();
        }
    });

    it("after the time allowed with nothing answering, says so and offers Reload", async () => {
        vi.useFakeTimers();
        try {
            window.sessionStorage.clear();
            clearUpgradeStarted();
            onSrvInfo({ version: "0.60.54", serverKind: "headless" });
            noteSrvConnectionLost();
            const stop = startWatching(vi.fn().mockResolvedValue({ reachable: false, version: null }), 2_000);
            await vi.advanceTimersByTimeAsync(GIVE_UP_AFTER_MS + 2_000);
            expect(upgradeView(undefined, null)).toEqual({ kind: "unreachable", answering: null });
            stop();
        } finally {
            vi.useRealTimers();
        }
    });
});

describe("a page reloads itself once when the server version changes", () => {
    beforeEach(() => {
        window.sessionStorage.clear();
        clearUpgradeStarted();
        onSrvInfo({ version: UI_VERSION, serverKind: "headless" });
    });
    afterEach(() => {
        clearUpgradeStarted();
        window.sessionStorage.clear();
        noteSrvConnectionOpened();
    });

    it("decides reload once per changed version, then mismatch instead of looping, and none when the versions agree", () => {
        expect(versionAction(undefined, "0.60.54", null)).toBe("none");
        expect(versionAction("0.60.54", "0.60.54", "0.60.55")).toBe("none");
        expect(versionAction("0.60.55", "0.60.54", null)).toBe("reload");
        expect(versionAction("0.60.55", "0.60.54", "0.60.55")).toBe("mismatch");
        expect(versionAction("0.60.55", "0.60.54", "0.60.56")).toBe("reload");
    });

    it("reloads an open Headless page once, remembers the target, and shows a mismatch if it comes back old", () => {
        const reload = vi.fn();
        expect(actOnVersion("0.60.55", reload)).toBe("reload");
        expect(reload).toHaveBeenCalledTimes(1);
        expect(readVersionReloadAttempt()).toBe("0.60.55");
        expect(actOnVersion("0.60.55", reload)).toBe("mismatch");
        expect(reload).toHaveBeenCalledTimes(1);
        onSrvInfo({ version: "0.60.55", serverKind: "headless" });
        expect(upgradeView(undefined, null)).toEqual({ kind: "version-mismatch", server: "0.60.55" });
        // Once the page is on the server's version again, the guard is cleared and a later upgrade reloads again.
        onSrvInfo({ version: UI_VERSION, serverKind: "headless" });
        expect(actOnVersion(UI_VERSION, reload)).toBe("none");
        expect(readVersionReloadAttempt()).toBeNull();
        expect(actOnVersion("0.60.56", reload)).toBe("reload");
        expect(reload).toHaveBeenCalledTimes(2);
    });

    it("leaves a desktop page alone", () => {
        onSrvInfo({ version: UI_VERSION, serverKind: "desktop" });
        const reload = vi.fn();
        expect(actOnVersion("0.60.55", reload)).toBe("none");
        expect(reload).not.toHaveBeenCalled();
    });
});

describe("a page whose socket never reconnects reloads from the public health probe", () => {
    beforeEach(() => {
        window.sessionStorage.clear();
        clearUpgradeStarted();
        onSrvInfo({ version: UI_VERSION, serverKind: "headless" });
    });
    afterEach(() => {
        clearUpgradeStarted();
        window.sessionStorage.clear();
        noteSrvConnectionOpened();
    });

    it("reloads once when the probe answers a changed version while the link is down, and once only", () => {
        const reload = vi.fn();
        // Never the running version: a literal release number stops being a change once that release is cut.
        const changed = `${UI_VERSION}-changed`;
        expect(actOnProbeVersion(changed, false, reload)).toBe("none");
        expect(reload).not.toHaveBeenCalled();
        expect(actOnProbeVersion(changed, true, reload)).toBe("reload");
        expect(reload).toHaveBeenCalledTimes(1);
        expect(readVersionReloadAttempt()).toBe(changed);
        expect(actOnProbeVersion(changed, true, reload)).toBe("mismatch");
        expect(reload).toHaveBeenCalledTimes(1);
    });

    it("does not reload when the probe answers this page's own version, so a signed-out page cannot loop", () => {
        const reload = vi.fn();
        expect(actOnProbeVersion(UI_VERSION, true, reload)).toBe("none");
        expect(actOnProbeVersion(UI_VERSION, true, reload)).toBe("none");
        expect(reload).not.toHaveBeenCalled();
        expect(readVersionReloadAttempt()).toBeNull();
    });
});

describe("the new server's public route, with and without a sign-in", () => {
    const answer = (status: number, body: unknown, header?: string) =>
        vi.fn().mockResolvedValue(new Response(typeof body === "string" ? body : JSON.stringify(body), { status, headers: header ? { "x-agentmux-srv-version": header } : {} }));

    it("reads the version from the health body", async () => {
        expect(await probeServerVersion(answer(200, { status: "ok", version: "0.60.55" }))).toEqual({ reachable: true, version: "0.60.55" });
    });

    it("reads the version header of a 401 from the new server, which has no body to read", async () => {
        expect(await probeServerVersion(answer(401, "", "0.60.55"))).toEqual({ reachable: true, version: "0.60.55" });
    });

    it("says nothing was reachable when the connection is refused, and no version when the answer names none", async () => {
        expect(await probeServerVersion(vi.fn().mockRejectedValue(new TypeError("fetch failed")))).toEqual({ reachable: false, version: null });
        expect(await probeServerVersion(answer(502, "bad gateway"))).toEqual({ reachable: true, version: null });
    });

    it("prefers the body's version and ignores an empty one", () => {
        expect(versionFrom({ version: "1" }, "2")).toBe("1");
        expect(versionFrom({ version: "" }, "2")).toBe("2");
        expect(versionFrom(null, null)).toBeNull();
    });
});
