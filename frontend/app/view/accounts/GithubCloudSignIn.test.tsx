// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The GitHub connect's AgentMux Cloud gate: the sign-in prompt where an account can be signed in, one plain sentence in a Web workspace. */

import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const refresh = vi.fn(async () => {});
const connect = vi.fn(async () => {});
const accountSignInOffered = vi.hoisted(() => vi.fn(() => true));

vi.mock("@/app/store/server-caps", async (original) => ({ ...(await original<Record<string, unknown>>()), accountSignInOffered }));
vi.mock("./AgentMuxConnectPanel", () => ({
    useMuxBusStatus: () => ({
        connect,
        codeWanted: () => false,
        canUseCodeInstead: () => false,
        signInUrl: () => null,
        cancel: vi.fn(async () => {}),
        refresh,
        loading: () => false,
        error: () => null,
        isConfigured: () => true,
        identityProviders: () => ["Google"],
    }),
}));

import { GITHUB_CLOUD_SIGN_IN_TEXT } from "./github-cloud-gate";
import { GithubCloudSignIn } from "./GithubCloudSignIn";

describe("GithubCloudSignIn", () => {
    beforeEach(() => {
        refresh.mockClear();
        connect.mockClear();
        accountSignInOffered.mockReturnValue(true);
    });
    afterEach(() => cleanup());

    it("asks for the AgentMux Cloud sign-in and offers it where an account can be signed in", () => {
        render(() => <GithubCloudSignIn />);
        expect(screen.getByText(GITHUB_CLOUD_SIGN_IN_TEXT)).toBeTruthy();
        expect(screen.getByRole("button", { name: /Continue with Google/ })).toBeTruthy();
        expect(refresh).toHaveBeenCalledTimes(1);
    });

    it("says in one sentence that GitHub is not available in a Web workspace, with no sign-in to click", () => {
        accountSignInOffered.mockReturnValue(false);
        render(() => <GithubCloudSignIn />);
        expect(screen.getByText(/GitHub can't be connected from a cloud workspace yet/)).toBeTruthy();
        expect(screen.queryByText(GITHUB_CLOUD_SIGN_IN_TEXT)).toBeNull();
        expect(screen.queryByRole("button", { name: /Continue with Google/ })).toBeNull();
        expect(screen.queryByRole("button", { name: /Sign in/ })).toBeNull();
        expect(connect).not.toHaveBeenCalled();
    });
});
