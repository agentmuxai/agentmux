// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The connect body while signed out: on a channel that belongs to another gateway it shows the reason and Disconnect, without the sign-in choices. */

import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({
    MuxBusStatusCommand: vi.fn(),
    MuxBusCloudConfigCommand: vi.fn(),
    MuxBusLoginCommand: vi.fn(),
    MuxBusLoginBeginCommand: vi.fn(),
    MuxBusLoginCancelCommand: vi.fn(),
    MuxBusDisconnectCommand: vi.fn(),
}));
const accountSignInOffered = vi.hoisted(() => vi.fn(() => true));

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/server-caps", () => ({ accountSignInOffered }));
vi.mock("@/util/app-api", async (original) => ({
    ...(await original<Record<string, unknown>>()),
    getApi: () => ({ openExternalChecked: async () => {}, writeClipboardText: async () => {} }),
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { acceptMuxbusDelivery } from "@/store/muxbus-delivery";
import { AgentMuxConnectBody, type MuxBusController } from "./AgentMuxConnectPanel";
import { OTHER_GATEWAY_STATE } from "./muxbus-gateway";

afterEach(() => cleanup());

function controller(loginState: string): MuxBusController {
    return {
        status: () => ({
            connected: false,
            email: "",
            cognitoDomain: "",
            expiresAt: 0,
            valid: false,
            needsReauth: false,
            loginState,
            loginError: loginState === OTHER_GATEWAY_STATE ? "This channel's cloud sign-in belongs to staging" : undefined,
        }),
        loading: () => false,
        signingIn: () => false,
        error: () => null,
        refresh: async () => {},
        connect: async () => {},
        cancel: async () => {},
        disconnect: async () => {},
        isConfigured: () => true,
        identityProviders: () => ["Google"],
        signInUrl: () => null,
        codeWanted: () => false,
        submitCode: async () => true,
        canUseCodeInstead: () => false,
        useCodeInstead: async () => {},
    };
}

describe("AgentMuxConnectBody while signed out", () => {
    afterEach(() => accountSignInOffered.mockReturnValue(true));

    it("explains that Web workspaces receive the account from AgentMux Cloud", () => {
        accountSignInOffered.mockReturnValue(false);
        render(() => <AgentMuxConnectBody muxbus={controller("idle")} />);
        expect(screen.getByText(/receives its AgentMux Cloud account from AgentMux Cloud/)).toBeTruthy();
        expect(screen.queryByRole("button", { name: /Continue with Google/ })).toBeNull();
    });

    it("hides the sign-in choices on another gateway's channel, keeping the reason and Disconnect", () => {
        acceptMuxbusDelivery({ state: "connected", since_ms: Date.now() });
        render(() => <AgentMuxConnectBody muxbus={controller(OTHER_GATEWAY_STATE)} />);
        expect(screen.getByText(/belongs to staging/)).toBeTruthy();
        expect(screen.getByRole("button", { name: "Disconnect" })).toBeTruthy();
        expect(screen.queryByRole("button", { name: /Continue with Google/ })).toBeNull();
        expect(screen.queryByRole("button", { name: /Sign in with email/ })).toBeNull();
    });

    it("shows the sign-in choices in any other signed-out state", () => {
        acceptMuxbusDelivery({ state: "connected", since_ms: Date.now() });
        render(() => <AgentMuxConnectBody muxbus={controller("idle")} />);
        expect(screen.getByRole("button", { name: /Continue with Google/ })).toBeTruthy();
        expect(screen.getByRole("button", { name: /Sign in with email/ })).toBeTruthy();
        expect(screen.queryByRole("button", { name: "Disconnect" })).toBeNull();
    });
});
