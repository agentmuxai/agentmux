// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

const store = vi.hoisted(() => ({ view: null as null | (() => unknown), stop: vi.fn(), start: vi.fn() }));
const reloadWindow = vi.hoisted(() => vi.fn());
const retryWS = vi.hoisted(() => vi.fn());
const answering = vi.hoisted(() => ({ now: (): boolean => false }));

vi.mock("@/app/store/app-update", () => ({
    appUpdate: () => null,
    clearStaleRestarting: () => {},
    loadAppUpdate: async () => {},
    releaseDownload: () => undefined,
}));
vi.mock("@/app/store/srv-info", () => ({ freshSrvVersion: () => undefined, srvLinkDown: () => false }));
vi.mock("@/app/store/ws", () => ({ retryWS }));
const cloudStops = vi.hoisted(() => ({ now: false }));
vi.mock("@/app/store/server-caps", () => ({ serverCapIs: () => cloudStops.now }));
vi.mock("@/util/app-api", () => ({ getApi: () => ({ reloadWindow }) }));
vi.mock("@/app/store/headless-upgrade", () => ({
    actOnProbeVersion: () => "none",
    actOnServer: () => null,
    actOnVersion: () => "none",
    dismissUpgradeNote: () => {},
    probeVersion: () => undefined,
    pulseClock: () => {},
    RECONNECT_GRACE_MS: 5_000,
    refreshOnFreshServer: () => {},
    serverAnswering: () => answering.now(),
    upgradeView: () => store.view?.(),
    startWatching: () => {
        store.start();
        return store.stop;
    },
}));

import { UpgradeOverlay } from "./UpgradeOverlay";

afterEach(() => {
    cleanup();
    vi.clearAllMocks();
});

describe("the upgrade overlay", () => {
    it("says a UAC prompt and the firewall may ask when the server runs Windows, and a Local Network prompt on macOS", () => {
        store.view = () => ({ kind: "upgrading", to: "0.60.64", step: "starting", platform: "win32" });
        render(() => <UpgradeOverlay />);
        expect(document.body.textContent).toContain("UAC prompt");
        expect(document.body.textContent).toContain("agentmux-srv");
        expect(document.body.textContent).toContain("only if Headless runs there as a Windows service");
        cleanup();
        store.view = () => ({ kind: "upgrading", to: "0.60.64", step: "starting", platform: "darwin" });
        render(() => <UpgradeOverlay />);
        expect(document.body.textContent).toContain("Local Network");
        expect(document.body.textContent).toContain("because it treats each update as a new program");
        expect(document.body.textContent).not.toContain("UAC");
        cleanup();
        store.view = () => ({ kind: "upgrading", to: "0.60.64", step: "starting", platform: "linux" });
        render(() => <UpgradeOverlay />);
        expect(document.body.textContent).not.toContain("permission");
    });

    it("watches the public route while it covers the page, and stops when the cover goes", () => {
        const [kind, setKind] = createSignal<"upgrading" | "hidden">("upgrading");
        store.view = () => (kind() === "hidden" ? { kind: "hidden" } : { kind: "upgrading", to: "0.60.64", step: "starting", platform: "" });
        render(() => <UpgradeOverlay />);
        expect(store.start).toHaveBeenCalledTimes(1);
        setKind("hidden");
        expect(store.stop).toHaveBeenCalledTimes(1);
    });

    it("says the person was signed out by the upgrade, with a button that goes to the sign-in", () => {
        store.view = () => ({ kind: "signed-out", to: "0.60.64" });
        render(() => <UpgradeOverlay />);
        expect(document.body.textContent).toContain("Signed out by the upgrade");
        screen.getByRole("button", { name: "Sign in" }).click();
        expect(reloadWindow).toHaveBeenCalledTimes(1);
    });

    it("never waits for ever: it says what it knows and offers Reload", () => {
        store.view = () => ({ kind: "stalled", to: "0.60.64", answering: "0.60.64" });
        render(() => <UpgradeOverlay />);
        expect(document.body.textContent).toContain("answering as 0.60.64");
        cleanup();
        store.view = () => ({ kind: "stalled", to: "0.60.64", answering: null });
        render(() => <UpgradeOverlay />);
        expect(document.body.textContent).toContain("has not answered yet");
        screen.getByRole("button", { name: "Reload" }).click();
        expect(reloadWindow).toHaveBeenCalledTimes(1);
    });

    it("covers a page that did not start the upgrade while it reconnects", () => {
        store.view = () => ({ kind: "reconnecting" });
        render(() => <UpgradeOverlay />);
        expect(document.body.textContent).toContain("Reconnecting to AgentMux");
        expect(document.body.textContent).toContain("reconnects by itself");
        expect(store.start).toHaveBeenCalledTimes(1);
    });

    it("does not promise to reconnect where the workspace may have been stopped", () => {
        cloudStops.now = true;
        try {
            store.view = () => ({ kind: "reconnecting" });
            render(() => <UpgradeOverlay />);
            expect(document.body.textContent).toContain("The connection to your workspace is down");
            expect(document.body.textContent).toContain("if your workspace is still running");
            expect(document.body.textContent).not.toContain("Reconnecting");
            cleanup();
            store.view = () => ({ kind: "unreachable", answering: null });
            render(() => <UpgradeOverlay />);
            expect(document.body.textContent).toContain("Your workspace has not answered");
            expect(document.body.textContent).toContain("may have stopped");
            screen.getByRole("button", { name: "Reload" }).click();
            expect(reloadWindow).toHaveBeenCalledTimes(1);
        } finally {
            cloudStops.now = false;
        }
    });

    it("connects at once when the server is seen answering, rather than when the next try is due", () => {
        const [up, setUp] = createSignal(false);
        answering.now = up;
        store.view = () => ({ kind: "reconnecting" });
        render(() => <UpgradeOverlay />);
        expect(retryWS).not.toHaveBeenCalled();
        setUp(true);
        expect(retryWS).toHaveBeenCalledTimes(1);
        answering.now = () => false;
    });

    it("says the page is no longer signed in and offers Reload", () => {
        store.view = () => ({ kind: "signed-out-restart", answering: "0.60.64" });
        render(() => <UpgradeOverlay />);
        expect(document.body.textContent).toContain("This page is no longer signed in");
        expect(document.body.textContent).toContain("AgentMux 0.60.64 is answering");
        screen.getByRole("button", { name: "Reload" }).click();
        expect(reloadWindow).toHaveBeenCalledTimes(1);
    });

    it("says the server has not answered, with what is known and Reload", () => {
        store.view = () => ({ kind: "unreachable", answering: "0.60.64" });
        render(() => <UpgradeOverlay />);
        expect(document.body.textContent).toContain("AgentMux has not answered");
        expect(document.body.textContent).toContain("answering as 0.60.64");
        cleanup();
        store.view = () => ({ kind: "unreachable", answering: null });
        render(() => <UpgradeOverlay />);
        expect(document.body.textContent).toContain("has not answered yet");
        screen.getByRole("button", { name: "Reload" }).click();
        expect(reloadWindow).toHaveBeenCalledTimes(1);
    });

    it("says the page is still the old version when reloading already came back old, and offers Reload", () => {
        store.view = () => ({ kind: "version-mismatch", server: "0.60.64" });
        render(() => <UpgradeOverlay />);
        expect(document.body.textContent).toContain("AgentMux is now running 0.60.64");
        expect(document.body.textContent).toContain("still the old version");
        screen.getByRole("button", { name: "Reload" }).click();
        expect(reloadWindow).toHaveBeenCalledTimes(1);
    });
});
