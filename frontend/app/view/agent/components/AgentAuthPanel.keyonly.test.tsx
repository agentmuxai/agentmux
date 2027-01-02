// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A provider with only a key has no sign-in link, and the agent's panel still shows its key box. */

import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/global", () => ({
    getApi: () => ({ openExternal: vi.fn(), setProviderAuth: vi.fn() }),
    getBlockMetaKeyAtom: () => () => "agent-1",
    getSettingsKeyAtom: () => () => undefined,
}));
vi.mock("@/util/clipboard", () => ({ readText: vi.fn(), writeText: vi.fn() }));

import { setGoodNotice } from "../flows/good-notice";
import { setLoginSubject } from "../flows/login-subject";
import { AgentAuthPanel } from "./AgentDocumentView";

afterEach(() => {
    cleanup();
    setLoginSubject("blk-key", null);
});

const mount = () =>
    render(() => (
        <AgentAuthPanel authProviderId="pi" authUrl={() => null} blockId="blk-key" onCancelLogin={() => {}} onUseTerminal={() => {}} />
    ));

describe("the agent's login panel for a provider with only a key", () => {
    it("shows the key box with no link, and no authorize or paste step", () => {
        setLoginSubject("blk-key", { label: "OpenRouter", harness: "Pi", apiKeyService: "openrouter", keyOnly: true });
        mount();
        expect(screen.getByText(/Sign in to OpenRouter/)).toBeTruthy();
        expect(screen.getByLabelText(/OpenRouter API key/)).toBeTruthy();
        expect(screen.queryByText(/Authorize in your browser/)).toBeNull();
        expect(screen.queryByText(/Paste the authorization code/)).toBeNull();
    });

    it("closes without throwing when Cancel clears the provider while the box is open", () => {
        setLoginSubject("blk-key", { label: "OpenRouter", harness: "Pi", apiKeyService: "openrouter", keyOnly: true });
        mount();
        expect(screen.getByLabelText(/OpenRouter API key/)).toBeTruthy();
        expect(() => setLoginSubject("blk-key", null)).not.toThrow();
        expect(screen.queryByText(/Sign in to OpenRouter/)).toBeNull();
    });

    it("shows nothing with no link and a sign-in that has not produced one", () => {
        setLoginSubject("blk-key", { label: "Claude", harness: "Pi", apiKeyService: "anthropic" });
        mount();
        expect(screen.queryByText(/Sign in to Claude/)).toBeNull();
    });
});

describe("the notice under the login panel", () => {
    it("is an alert for a sign-in that failed, and a status for one that worked", () => {
        render(() => <AgentAuthPanel blockId="blk-key" authNotice={() => "Signed in"} />);
        expect(screen.getByRole("alert").textContent).toContain("Signed in");
        setGoodNotice("blk-key", "Signed in");
        expect(screen.queryByRole("alert")).toBeNull();
        expect(screen.getByRole("status").textContent).toContain("Signed in");
    });
});
