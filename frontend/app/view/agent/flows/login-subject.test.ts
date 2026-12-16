// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { PROVIDERS } from "../providers";
import { loginSubjectOf, setLoginSubject, subjectOfChoice } from "./login-subject";

describe("who a Pi sign-in is for", () => {
    const choices = PROVIDERS.pi.loginChoices ?? [];
    const pick = (id: string) => subjectOfChoice(choices.find((c) => c.id === id)!, "Pi");

    it("names the provider, with the harness as secondary detail", () => {
        expect(pick("github-copilot")).toMatchObject({ label: "GitHub Copilot", harness: "Pi" });
    });

    it("offers an API key for the providers that take one, and none for Copilot", () => {
        expect(pick("anthropic").apiKeyService).toBe("anthropic");
        expect(pick("openai-codex").apiKeyService).toBe("openai");
        expect(pick("github-copilot").apiKeyService).toBeUndefined();
        expect(pick("github-copilot").signInOnlyVia).toBe("GitHub");
    });

    it("offers OpenRouter as a key with no sign-in to wait on", () => {
        expect(pick("openrouter")).toMatchObject({ label: "OpenRouter", apiKeyService: "openrouter", keyOnly: true });
        expect(pick("anthropic").keyOnly).toBeUndefined();
    });

    it("is kept per pane and gone when cleared", () => {
        expect(loginSubjectOf("blk-a")()).toBeNull();
        setLoginSubject("blk-a", pick("anthropic"));
        expect(loginSubjectOf("blk-a")()?.label).toBe(pick("anthropic").label);
        expect(loginSubjectOf("blk-b")()).toBeNull();
        setLoginSubject("blk-a", null);
        expect(loginSubjectOf("blk-a")()).toBeNull();
    });
});
