// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { PROVIDERS } from "../providers";
import { choiceTarget, siblingProgram } from "./login-choice";

describe("siblingProgram", () => {
    it("finds the program in the harness's folder, with the harness's extension", () => {
        expect(siblingProgram("/home/u/.agentmux/cli/pi/node_modules/.bin/pi-acp", "pi")).toBe("/home/u/.agentmux/cli/pi/node_modules/.bin/pi");
        expect(siblingProgram("C:\\cli\\pi\\node_modules\\.bin\\pi-acp.cmd", "pi")).toBe("C:\\cli\\pi\\node_modules\\.bin\\pi.cmd");
        expect(siblingProgram("C:/cli/pi-acp.EXE", "pi")).toBe("C:/cli/pi.EXE");
        expect(siblingProgram("pi-acp", "pi")).toBe("pi");
    });
});

describe("Pi's sign-in choices", () => {
    const pi = PROVIDERS.pi;

    it("offer the OAuth providers Pi signs in to, each with its own login and check", () => {
        const all = pi.loginChoices ?? [];
        // Claude and OpenRouter are rows with no sign-in, only a key: they run no login. A Claude subscription is
        // not offered in Pi (Anthropic allows it only in Claude Code), nor is GitHub Copilot (GitHub names OpenCode).
        expect(all.filter((c) => c.keyOnly).map((c) => c.id)).toEqual(["anthropic", "openrouter"]);
        const choices = all.filter((c) => !c.keyOnly);
        expect(choices.map((c) => c.id)).toEqual(["openai-codex"]);
        for (const c of choices) {
            expect(c.loginArgs).toEqual(["auth", "login", "--no-browser", c.id]);
            expect(c.checkArgs).toEqual(["auth", "check", "--provider", c.id]);
            expect(c.label).not.toMatch(/^providerCatalog\./);
        }
        expect(choices.filter((c) => c.enterFirst)).toEqual([]);
    });

    it("runs the picked choice as a terminal sign-in of the pi program, with link capture on", () => {
        const choice = (pi.loginChoices ?? []).find((c) => c.id === "openai-codex")!;
        const target = choiceTarget(pi, "/bin/pi-acp", choice);
        expect(target.cliPath).toBe("/bin/pi");
        expect(target.provider.authLoginCommand).toEqual(choice.loginArgs);
        expect(target.provider.authCheckCommand).toEqual(choice.checkArgs);
        expect(target.provider.requiresLoginTty).toBe(true);
        expect(target.provider.headlessLoginUrlUnsupported).toBe(false);
        expect(target.provider.loginEnterFirst).toBeUndefined();
    });
});
