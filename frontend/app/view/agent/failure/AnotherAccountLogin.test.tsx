// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";
import { PROVIDERS } from "../providers";
import { AnotherAccountLogin } from "./AnotherAccountLogin";

const panel = vi.fn((_props: unknown) => null);
vi.mock("@/app/view/accounts/ProviderLoginPanel", () => ({ ProviderLoginPanel: (p: unknown) => panel(p) }));

const open = (providerId?: string) => {
    panel.mockClear();
    AnotherAccountLogin({ close: () => {}, onSignedIn: () => {}, providerId } as never);
    return panel.mock.calls[0][0] as { provider?: unknown; brand?: string; scope?: string };
};

describe("AnotherAccountLogin opens the agent's own provider's sign-in panel", () => {
    it("agy keeps Google's, and Claude (or no provider) keeps the default Anthropic panel", () => {
        expect(open("agy")).toMatchObject({ provider: PROVIDERS.agy, brand: "Google", scope: "pane" });
        expect(open("claude")).toMatchObject({ provider: undefined, brand: "Anthropic" });
        expect(open(undefined)).toMatchObject({ provider: undefined, brand: "Anthropic" });
    });
});
