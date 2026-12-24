// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { PROVIDERS } from "../providers";
import { loginSubjectOf, setLoginSubject, subjectOfChoice } from "./login-subject";

describe("who a Pi sign-in is for", () => {
    const choices = PROVIDERS.pi.loginChoices ?? [];
    const pick = (id: string) => subjectOfChoice(choices.find((c) => c.id === id)!, "Pi");

    it("names the provider, with the harness as secondary detail", () => {
        expect(pick("openai-codex")).toMatchObject({ label: "ChatGPT (Codex)", harness: "Pi" });
    });

    it("offers an API key for the providers that take one", () => {
        expect(pick("anthropic").apiKeyService).toBe("anthropic");
        expect(pick("openai-codex").apiKeyService).toBe("openai");
    });

    it("offers Claude and OpenRouter as a key with no sign-in to wait on, and says why for Claude", () => {
        expect(pick("openrouter")).toMatchObject({ label: "OpenRouter", apiKeyService: "openrouter", keyOnly: true });
        expect(pick("anthropic")).toMatchObject({ apiKeyService: "anthropic", keyOnly: true });
        expect(pick("anthropic").note).toMatch(/API key or a cloud provider/);
        expect(pick("openai-codex").keyOnly).toBeUndefined();
        expect(pick("openai-codex").note).toBeTruthy();
    });

    it("offers no Claude subscription or GitHub Copilot sign-in in Pi", () => {
        expect(choices.some((c) => c.id === "github-copilot")).toBe(false);
        expect(choices.filter((c) => c.id === "anthropic").every((c) => c.keyOnly === true)).toBe(true);
    });

    it("is kept per pane and gone when cleared", () => {
        expect(loginSubjectOf("blk-a")()).toBeNull();
        setLoginSubject("blk-a", pick("openai-codex"));
        expect(loginSubjectOf("blk-a")()?.label).toBe(pick("openai-codex").label);
        expect(loginSubjectOf("blk-b")()).toBeNull();
        setLoginSubject("blk-a", null);
        expect(loginSubjectOf("blk-a")()).toBeNull();
    });
});
