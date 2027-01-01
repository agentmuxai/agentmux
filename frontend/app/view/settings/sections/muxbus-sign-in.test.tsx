// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Settings › MuxBus: the status bar's state as a line, with Sign in or Sign out. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const connect = vi.fn(async () => {});
const disconnect = vi.fn(async () => {});
const cancel = vi.fn(async () => {});
const refresh = vi.fn(async () => {});
const accountSignInOffered = vi.hoisted(() => vi.fn(() => true));
const unlock = vi.hoisted(() => vi.fn(async () => ({ asked: true })));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { MuxBusUnlockKeyringCommand: unlock } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
const [loading, setLoading] = createSignal(false);
const [identityProviders, setIdentityProviders] = createSignal<string[]>([]);
vi.mock("@/app/store/server-caps", async (original) => ({ ...(await original<Record<string, unknown>>()), accountSignInOffered }));
vi.mock("@/app/view/accounts/AgentMuxConnectPanel", () => ({
    useMuxBusStatus: () => ({
        codeWanted: () => false,
        canUseCodeInstead: () => false,
        signInUrl: () => null,
        connect,
        disconnect,
        cancel,
        refresh,
        loading,
        error: () => null,
        isConfigured: () => true,
        identityProviders,
    }),
}));

import { acceptMuxbusDelivery, muxbusDeliveryLine } from "@/store/muxbus-delivery";
import { MuxBusSignIn } from "./muxbus-sign-in";

describe("MuxBusSignIn", () => {
    it("offers Unlock while the keyring is locked, and only then", () => {
        unlock.mockClear();
        acceptMuxbusDelivery({ state: "connected", since_ms: Date.now() });
        render(() => <MuxBusSignIn />);
        expect(screen.queryByRole("button", { name: "Unlock" })).toBeNull();
        acceptMuxbusDelivery({ state: "keyring_locked", since_ms: Date.now(), keyring_locked: true });
        fireEvent.click(screen.getByRole("button", { name: "Unlock" }));
        expect(unlock).toHaveBeenCalledTimes(1);
        expect(connect).not.toHaveBeenCalled();
    });

    beforeEach(() => {
        for (const f of [connect, disconnect, cancel, refresh]) f.mockClear();
        setLoading(false);
        setIdentityProviders([]);
        accountSignInOffered.mockReturnValue(true);
    });
    afterEach(() => cleanup());

    it("reads the status on open", () => {
        render(() => <MuxBusSignIn />);
        expect(refresh).toHaveBeenCalledTimes(1);
    });

    it("shows a lost sign-in with Sign in", () => {
        const status = { state: "needs_sign_in" as const, since_ms: Date.now(), account_email: "a@b.c", sign_in_unreachable: false, keyring_locked: false };
        acceptMuxbusDelivery(status);
        render(() => <MuxBusSignIn />);
        expect(screen.getByRole("status").textContent).toBe(muxbusDeliveryLine(status));
        fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
        expect(connect).toHaveBeenCalledTimes(1);
    });

    it("offers the cloud's published sign-ins", () => {
        acceptMuxbusDelivery({ state: "signed_out", since_ms: Date.now() });
        setIdentityProviders(["Google", "SignInWithApple"]);
        render(() => <MuxBusSignIn />);
        fireEvent.click(screen.getByRole("button", { name: "Continue with Apple" }));
        expect(connect).toHaveBeenCalledWith("SignInWithApple");
        fireEvent.click(screen.getByRole("button", { name: "Sign in with email" }));
        expect(connect).toHaveBeenLastCalledWith(undefined);
    });

    it("shows a working sign-in with Sign out, reconnecting included", () => {
        acceptMuxbusDelivery({ state: "connected", since_ms: Date.now(), account_email: "a@b.c" });
        render(() => <MuxBusSignIn />);
        expect(screen.getByRole("status").textContent).toContain("Connected as a@b.c");
        fireEvent.click(screen.getByRole("button", { name: "Sign out" }));
        expect(disconnect).toHaveBeenCalledTimes(1);
        acceptMuxbusDelivery({ state: "reconnecting", since_ms: Date.now() });
        expect(screen.getByRole("button", { name: "Sign out" })).toBeInTheDocument();
    });

    it("in a Web workspace says the account is provided and offers neither Sign in nor Sign out", () => {
        accountSignInOffered.mockReturnValue(false);
        acceptMuxbusDelivery({ state: "needs_sign_in", since_ms: Date.now(), account_email: "a@b.c", sign_in_unreachable: false });
        setIdentityProviders(["Google"]);
        render(() => <MuxBusSignIn />);
        expect(screen.getByText(/receives its AgentMux Cloud account from AgentMux Cloud/)).toBeTruthy();
        expect(screen.queryByRole("button", { name: "Sign in" })).toBeNull();
        expect(screen.queryByRole("button", { name: /Continue with/ })).toBeNull();
        expect(screen.queryByRole("button", { name: "Sign out" })).toBeNull();
        expect(connect).not.toHaveBeenCalled();
    });

    it("lets a running sign-in be cancelled", () => {
        acceptMuxbusDelivery({ state: "signed_out", since_ms: Date.now() });
        setLoading(true);
        render(() => <MuxBusSignIn />);
        fireEvent.click(screen.getByRole("button", { name: "Cancel sign-in" }));
        expect(cancel).toHaveBeenCalledTimes(1);
        expect(connect).not.toHaveBeenCalled();
    });
});
