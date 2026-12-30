// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The host popover's MuxBus Cloud block while the keyring that holds the sign-in is locked (Linux). */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const unlock = vi.hoisted(() => vi.fn(async () => ({ asked: true })));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { MuxBusUnlockKeyringCommand: unlock } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/server-caps", async (original) => ({
    ...(await original<Record<string, unknown>>()),
    accountSignInOffered: () => true,
}));
vi.mock("@/app/store/srv-info", async (original) => ({
    ...(await original<Record<string, unknown>>()),
    knownSrvPlatform: () => "linux",
}));

import { t as tr } from "@/app/i18n/i18n";
import { acceptMuxbusDelivery } from "@/store/muxbus-delivery";
import { MuxBusCloud } from "./host-popover-parts";

const connect = vi.fn(async () => {});

/** The popover's state for a channel whose `muxbus.status` answered "not connected". */
function renderBlock() {
    const muxbus = {
        status: () => ({ connected: false, email: "" }),
        loading: () => false,
        error: () => null,
        signInUrl: () => null,
        codeWanted: () => false,
        canUseCodeInstead: () => false,
        isConfigured: () => true,
        connect,
        cancel: vi.fn(),
        disconnect: vi.fn(),
    };
    const t = { muxbus, showMuxbusCloud: () => true, muxbusOk: () => false, signInAgain: () => false };
    return render(() => <MuxBusCloud p={{} as never} t={t as never} />);
}

describe("the host popover's MuxBus Cloud block", () => {
    afterEach(() => {
        cleanup();
        connect.mockClear();
        unlock.mockClear();
    });

    it("offers Unlock, not Sign in, while the keyring is only locked", () => {
        acceptMuxbusDelivery({ state: "keyring_locked", since_ms: Date.now(), keyring_locked: true });
        renderBlock();
        expect(screen.queryByRole("button", { name: tr("signin.signIn") })).toBeNull();
        expect(screen.queryByText(tr("hostPopover.keyringNotice"))).toBeNull();
        expect(screen.getByRole("button", { name: tr("muxbusDelivery.unlock") }).closest("[data-operator-only]")).not.toBeNull();
        fireEvent.click(screen.getByRole("button", { name: tr("muxbusDelivery.unlock") }));
        expect(unlock).toHaveBeenCalledTimes(1);
        expect(connect).not.toHaveBeenCalled();
    });

    it("holds Unlock while the system is being asked", () => {
        acceptMuxbusDelivery({ state: "keyring_locked", since_ms: Date.now(), keyring_locked: true });
        unlock.mockImplementationOnce(() => new Promise(() => {}));
        renderBlock();
        const button = screen.getByRole("button", { name: tr("muxbusDelivery.unlock") });
        fireEvent.click(button);
        fireEvent.click(button);
        expect(unlock).toHaveBeenCalledTimes(1);
    });

    it("offers Sign in for a channel that isn't signed in", () => {
        acceptMuxbusDelivery({ state: "signed_out", since_ms: Date.now() });
        renderBlock();
        expect(screen.queryByRole("button", { name: tr("muxbusDelivery.unlock") })).toBeNull();
        fireEvent.click(screen.getByRole("button", { name: tr("signin.signIn") }));
        expect(connect).toHaveBeenCalledTimes(1);
    });
});
