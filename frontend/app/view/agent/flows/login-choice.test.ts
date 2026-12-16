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
        // OpenRouter is the one row with no sign-in, only a key: it runs no login.
        expect(all.filter((c) => c.keyOnly).map((c) => c.id)).toEqual(["openrouter"]);
        const choices = all.filter((c) => !c.keyOnly);
        expect(choices.map((c) => c.id)).toEqual(["anthropic", "openai-codex", "github-copilot"]);
        for (const c of choices) {
            expect(c.loginArgs).toEqual(["auth", "login", "--no-browser", c.id]);
            expect(c.checkArgs).toEqual(["auth", "check", "--provider", c.id]);
            expect(c.label).not.toMatch(/^providerCatalog\./);
        }
        // Only GitHub's login asks a question (its Enterprise domain) before it prints the link.
        expect(choices.filter((c) => c.enterFirst).map((c) => c.id)).toEqual(["github-copilot"]);
    });

    it("runs the picked choice as a terminal sign-in of the pi program, with link capture on", () => {
        const choice = (pi.loginChoices ?? []).find((c) => c.id === "github-copilot")!;
        const target = choiceTarget(pi, "/bin/pi-acp", choice);
        expect(target.cliPath).toBe("/bin/pi");
        expect(target.provider.authLoginCommand).toEqual(choice.loginArgs);
        expect(target.provider.authCheckCommand).toEqual(choice.checkArgs);
        expect(target.provider.requiresLoginTty).toBe(true);
        expect(target.provider.headlessLoginUrlUnsupported).toBe(false);
        expect(target.provider.loginEnterFirst).toBe(true);
        expect(choiceTarget(pi, "/bin/pi-acp", pi.loginChoices![0]).provider.loginEnterFirst).toBeUndefined();
    });
});
