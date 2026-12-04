// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The tab that started a Headless upgrade: when it reloads, when it says the new version did not start, and what it shows.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
    actOnServer,
    clearUpgradeStarted,
    noteUpgradeStarted,
    outcomeOf,
    stepOf,
    upgradeView,
    viewOf,
    type Started,
} from "./headless-upgrade";
import { noteSrvConnectionLost, noteSrvConnectionOpened, onSrvInfo, srvConnections } from "./srv-info";

const started: Started = { from: "0.60.54", to: "0.60.55", connections: 1 };

describe("what the tab does about an upgrade it started", () => {
    it("reloads when the server answers with the version asked for", () => {
        expect(outcomeOf(started, "0.60.55", 1)).toEqual({ kind: "reload" });
        expect(outcomeOf(started, "0.60.55", 2)).toEqual({ kind: "reload" });
    });

    it("keeps waiting while the old server is still the one it was connected to", () => {
        // The old server waits for agents' turns with this very connection open: not a rollback.
        expect(outcomeOf(started, "0.60.54", 1)).toEqual({ kind: "waiting" });
        expect(outcomeOf(started, undefined, 2)).toEqual({ kind: "waiting" });
    });

    it("says the new version did not start when a later connection reaches the old version", () => {
        expect(outcomeOf(started, "0.60.54", 2)).toEqual({ kind: "rolled-back", from: "0.60.54", to: "0.60.55" });
    });

    it("waits on a version that is neither", () => {
        expect(outcomeOf(started, "0.60.99", 2)).toEqual({ kind: "waiting" });
    });
});

describe("what the overlay says", () => {
    it("names the step by where the server and the connection are", () => {
        expect(stepOf("waiting", false)).toBe("waiting");
        expect(stepOf("restarting", false)).toBe("stopping");
        expect(stepOf("restarting", true)).toBe("starting");
        expect(stepOf(undefined, true)).toBe("starting");
    });

    it("covers the page from the restart, or a lost connection, and not while agents are waited for", () => {
        const waiting = { kind: "waiting" } as const;
        expect(viewOf(null, null, "restarting", false, null)).toEqual({ kind: "hidden" });
        expect(viewOf(started, waiting, "waiting", false, null)).toEqual({ kind: "hidden" });
        expect(viewOf(started, waiting, "ready", false, null)).toEqual({ kind: "hidden" });
        expect(viewOf(started, waiting, "restarting", false, null)).toEqual({ kind: "upgrading", to: "0.60.55", step: "stopping" });
        expect(viewOf(started, waiting, "restarting", true, null)).toEqual({ kind: "upgrading", to: "0.60.55", step: "starting" });
        expect(viewOf(started, waiting, undefined, true, null)).toEqual({ kind: "upgrading", to: "0.60.55", step: "starting" });
    });

    it("shows the rollback with the reason the server has, once a later connection reached the old version", () => {
        const back = outcomeOf(started, "0.60.54", 2);
        expect(viewOf(started, back, "ready", false, "The upgrade to 0.60.55 did not finish: it did not answer")).toEqual({
            kind: "rolled-back",
            from: "0.60.54",
            to: "0.60.55",
            reason: "The upgrade to 0.60.55 did not finish: it did not answer",
        });
        expect(viewOf(started, back, "ready", false, null)).toMatchObject({ kind: "rolled-back", reason: null });
    });
});

describe("the note this tab keeps", () => {
    beforeEach(() => {
        window.sessionStorage.clear();
        clearUpgradeStarted();
    });
    afterEach(() => {
        clearUpgradeStarted();
        window.sessionStorage.clear();
    });

    it("is written when the upgrade starts and gone when it is cleared", () => {
        onSrvInfo({ version: "0.60.54" });
        noteUpgradeStarted("0.60.55");
        const kept = JSON.parse(window.sessionStorage.getItem("amx-upgrade-started") ?? "null");
        expect(kept).toMatchObject({ from: "0.60.54", to: "0.60.55", connections: srvConnections() });
        clearUpgradeStarted();
        expect(window.sessionStorage.getItem("amx-upgrade-started")).toBeNull();
        expect(upgradeView("restarting", null)).toEqual({ kind: "hidden" });
    });

    it("reloads this tab once, only when the server answers with the version asked for", () => {
        const reload = vi.fn();
        onSrvInfo({ version: "0.60.54" });
        noteUpgradeStarted("0.60.55");
        // The old server answers on the same connection: nothing happens.
        expect(actOnServer(reload)).toEqual({ kind: "waiting" });
        // The connection drops, and the new server answers on the next one.
        noteSrvConnectionLost();
        noteSrvConnectionOpened();
        onSrvInfo({ version: "0.60.55" });
        expect(actOnServer(reload)).toEqual({ kind: "reload" });
        expect(reload).toHaveBeenCalledTimes(1);
        // The note is gone, so a second look does not reload again.
        expect(actOnServer(reload)).toBeNull();
        expect(reload).toHaveBeenCalledTimes(1);
    });

    it("says the new version did not start when the next connection is the old version again", () => {
        const reload = vi.fn();
        onSrvInfo({ version: "0.60.54" });
        noteUpgradeStarted("0.60.55");
        noteSrvConnectionLost();
        noteSrvConnectionOpened();
        onSrvInfo({ version: "0.60.54" });
        expect(actOnServer(reload)).toEqual({ kind: "rolled-back", from: "0.60.54", to: "0.60.55" });
        expect(reload).not.toHaveBeenCalled();
        expect(upgradeView("ready", "why")).toMatchObject({ kind: "rolled-back", reason: "why" });
    });
});
