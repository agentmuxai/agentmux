// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The status bar's cloud indicator: quiet, amber after two minutes, red with a sign-in. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const connect = vi.fn(async () => {});
const unlock = vi.hoisted(() => vi.fn(async () => ({ asked: true })));
const refresh = vi.fn(async () => {});
const [loading, setLoading] = createSignal(false);
const [gatewayStatus, setGatewayStatus] = createSignal<unknown>(undefined);
vi.mock("@/app/view/accounts/AgentMuxConnectPanel", () => ({
    useMuxBusStatus: () => ({ connect, refresh, loading, status: () => ({ gateway: gatewayStatus() }) }),
}));

const [settings, setSettings] = createSignal<Record<string, unknown>>({});
vi.mock("@/app/store/global", () => ({ settingsAtom: () => settings() }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { ConnectivityStatusCommand: vi.fn(async () => null), MuxBusUnlockKeyringCommand: unlock } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { acceptConnectivity } from "@/store/connectivity";
import { acceptMuxbusDelivery, RECONNECTING_QUIET_MS } from "@/store/muxbus-delivery";
import { MuxBusIndicator } from "./MuxBusIndicator";

describe("MuxBusIndicator", () => {
    beforeEach(() => {
        connect.mockClear();
        unlock.mockClear();
        refresh.mockClear();
        setLoading(false);
    });
    afterEach(() => {
        cleanup();
        setGatewayStatus(undefined);
    });

    it("says a locked keyring, connected or not, and a click asks to unlock it and nothing else", () => {
        acceptMuxbusDelivery({ state: "keyring_locked", since_ms: Date.now(), keyring_locked: true });
        render(() => <MuxBusIndicator />);
        const item = screen.getByRole("button");
        expect(item.textContent).toContain("keyring locked");
        expect(item.classList.contains("status-muxbus--error")).toBe(true);
        // An agent's UI click and key presses refuse it: only a person unlocks the keyring.
        expect(item.closest("[data-operator-only]")).not.toBeNull();
        fireEvent.click(item);
        expect(unlock).toHaveBeenCalledTimes(1);
        expect(connect).not.toHaveBeenCalled();
        acceptMuxbusDelivery({ state: "connected", since_ms: Date.now(), keyring_locked: true });
        expect(screen.getByRole("button").classList.contains("status-muxbus--warn")).toBe(true);
        expect(screen.getByRole("button").closest("[data-operator-only]")).not.toBeNull();
        expect(screen.getByRole("button").getAttribute("data-tip")).toContain("will stop");
    });

    it("names a gateway other than production, with nothing else to say, and says nothing for production", () => {
        acceptMuxbusDelivery({ state: "connected", since_ms: Date.now() });
        const { container } = render(() => <MuxBusIndicator />);
        setGatewayStatus({ label: "production", base: "https://muxbus.agentmux.ai", source: "default", pendingRestart: false });
        expect(container.textContent).toBe("");
        setGatewayStatus({ label: "staging", base: "https://muxbus.staging.agentmux.ai", source: "setting", pendingRestart: false });
        const item = screen.getByRole("status");
        expect(item.textContent).toContain("Cloud: staging");
        expect(item.getAttribute("data-tip")).toContain("https://muxbus.staging.agentmux.ai");
        expect(item.classList.contains("status-muxbus--staging"), "a gateway that is not production is the yellow pill").toBe(true);
        fireEvent.click(item);
        expect(connect).not.toHaveBeenCalled();
        setGatewayStatus({ label: "production", base: "https://muxbus.agentmux.ai", source: "default", pendingRestart: true });
        expect(screen.getByRole("status").classList.contains("status-muxbus--staging"), "production's pill stays as it is").toBe(false);
    });

    it("asks srv for the gateway on mount whatever the delivery state is, and again when the setting changes", async () => {
        vi.useFakeTimers();
        try {
            acceptMuxbusDelivery({ state: "connected", since_ms: Date.now() });
            render(() => <MuxBusIndicator />);
            expect(refresh).toHaveBeenCalledTimes(1);
            setSettings({ "cloud:gateway": "staging" });
            await vi.advanceTimersByTimeAsync(700);
            expect(refresh).toHaveBeenCalledTimes(2);
            await vi.advanceTimersByTimeAsync(60_000);
            expect(refresh.mock.calls.length).toBeGreaterThanOrEqual(3);
        } finally {
            vi.useRealTimers();
            setSettings({});
        }
    });

    it("keeps the sign-in words when the gateway is not production, and puts the gateway in the tip", () => {
        acceptMuxbusDelivery({ state: "needs_sign_in", since_ms: Date.now() });
        setGatewayStatus({ label: "gateway.example.org", base: "https://gateway.example.org", source: "setting", pendingRestart: false });
        render(() => <MuxBusIndicator />);
        const item = screen.getByRole("button");
        expect(item.textContent).toContain("MuxBus: sign in");
        expect(item.getAttribute("data-tip")).toContain("gateway.example.org");
    });

    it("shows nothing while connected or signed out", () => {
        acceptMuxbusDelivery({ state: "connected", since_ms: Date.now() });
        const { container } = render(() => <MuxBusIndicator />);
        expect(container.textContent).toBe("");
        acceptMuxbusDelivery({ state: "signed_out", since_ms: Date.now() });
        expect(container.textContent).toBe("");
    });

    it("stays quiet through a short reconnect, then shows amber", () => {
        acceptMuxbusDelivery({ state: "reconnecting", since_ms: Date.now() - 10_000 });
        const { container } = render(() => <MuxBusIndicator />);
        expect(container.textContent).toBe("");
        acceptMuxbusDelivery({ state: "reconnecting", since_ms: Date.now() - RECONNECTING_QUIET_MS - 1_000 });
        const item = screen.getByRole("status");
        expect(item.textContent).toContain("MuxBus reconnecting…");
        expect(item.classList.contains("status-muxbus--warn")).toBe(true);
        fireEvent.click(item);
        expect(connect).not.toHaveBeenCalled();
    });

    it("leaves reconnecting to the Offline indicator while that names MuxBus, but still asks for a sign-in", () => {
        const since = Date.now() - RECONNECTING_QUIET_MS - 1_000;
        const muxbus = (state: string, revision: number) =>
            acceptConnectivity({
                revision,
                services: [{ service: "muxbus", label: "MuxBus", state, since_ms: since, last_error: null }],
            });
        muxbus("offline", 1);
        acceptMuxbusDelivery({ state: "reconnecting", since_ms: since });
        const { container } = render(() => <MuxBusIndicator />);
        expect(container.textContent).toBe("");
        acceptMuxbusDelivery({ state: "needs_sign_in", since_ms: since });
        expect(screen.getByRole("button").textContent).toContain("MuxBus: sign in");
        muxbus("online", 2);
    });

    it("is red when the sign-in stopped working, and clicking starts the sign-in", () => {
        acceptMuxbusDelivery({ state: "needs_sign_in", since_ms: Date.now() });
        render(() => <MuxBusIndicator />);
        const item = screen.getByRole("button");
        expect(item.textContent).toContain("MuxBus: sign in");
        expect(item.classList.contains("status-muxbus--error")).toBe(true);
        fireEvent.click(item);
        expect(connect).toHaveBeenCalledTimes(1);
        fireEvent.keyDown(item, { key: "Enter" });
        expect(connect).toHaveBeenCalledTimes(2);
    });

    it("does not start a second sign-in while one is running", () => {
        acceptMuxbusDelivery({ state: "needs_sign_in", since_ms: Date.now() });
        setLoading(true);
        render(() => <MuxBusIndicator />);
        const item = screen.getByRole("button");
        expect(item.textContent).toContain("Signing in…");
        fireEvent.click(item);
        expect(connect).not.toHaveBeenCalled();
    });
});
