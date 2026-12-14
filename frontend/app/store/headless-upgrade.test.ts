// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The tab that started a Headless upgrade: when it reloads, when it says the new version did not start, and what it shows.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
    actOnServer,
    clearUpgradeStarted,
    nextPhase,
    noteUpgradeStarted,
    outcomeOf,
    refreshOnFreshServer,
    stepOf,
    upgradeView,
    viewOf,
    type Started,
} from "./headless-upgrade";
import { GIVE_UP_AFTER_MS, SIGNED_OUT_AFTER_MS, noteProbe, startWatching } from "./headless-upgrade";
import { versionFrom, probeServerVersion } from "./headless-upgrade-probe";
import { freshSrvVersion, noteSrvConnectionLost, noteSrvConnectionOpened, onSrvInfo } from "./srv-info";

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

    it("asks for the status again when a new connection has answered, only for a tab that started an upgrade", () => {
        const load = vi.fn();
        refreshOnFreshServer("0.60.54", load);
        expect(load).not.toHaveBeenCalled();
        onSrvInfo({ version: "0.60.54" });
        noteUpgradeStarted("0.60.55");
        refreshOnFreshServer(undefined, load);
        expect(load).not.toHaveBeenCalled();
        refreshOnFreshServer("0.60.54", load);
        expect(load).toHaveBeenCalledTimes(1);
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
