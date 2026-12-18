// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { accountsCanAddAnother, addAnotherBrand, providerHasAccounts } from "./add-another-account";

describe("which providers a chip menu can add an account to", () => {
    it("names the sign-in's brand for claude, codex, grok and agy, and for their aliases", () => {
        expect(addAnotherBrand("codex")).toBe("ChatGPT");
        expect(addAnotherBrand("grok")).toBe("Grok");
        expect(addAnotherBrand("claude")).toBe("Anthropic");
        expect(addAnotherBrand("claude-code")).toBe("Anthropic");
        expect(addAnotherBrand("agy")).toBe("Google");
        expect(accountsCanAddAnother("agy")).toBe(true);
    });

    it("says no for a provider with no in-app panel for it, or none; Copilot waits for its keychain check, Muse for its own", () => {
        for (const id of ["hermes", "opencode", "pi", "dsh", "copilot", "muse", "", undefined]) expect(accountsCanAddAnother(id), String(id)).toBe(false);
    });

    it("a provider with a folder per account has the menu; a one-sign-in provider does not", () => {
        for (const id of ["claude", "codex", "copilot", "muse", "grok", "agy"]) expect(providerHasAccounts(id), id).toBe(true);
        for (const id of ["hermes", "opencode", "pi", "dsh"]) expect(providerHasAccounts(id), id).toBe(false);
    });

    it("every provider that can add another is one that has accounts", () => {
        for (const id of ["claude", "codex", "grok", "agy"]) expect(providerHasAccounts(id), id).toBe(true);
    });
});
