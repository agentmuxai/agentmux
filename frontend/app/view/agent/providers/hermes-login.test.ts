// Copyright 2024-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { choiceTarget } from "../flows/login-choice";
import { PROVIDERS } from "./index";

describe("Hermes sign-in", () => {
    const hermes = PROVIDERS.hermes;

    it("Log in is one in-app sign-in: the Nous Portal's device login, which prints its link and code and opens no browser of its own", () => {
        const choices = hermes.loginChoices ?? [];
        expect(choices).toHaveLength(1);
        expect(choices[0].loginArgs).toEqual(["auth", "add", "nous", "--type", "oauth", "--no-browser"]);
        // `auth status` exits 0 either way; srv reads its words (cli_handlers.rs `hermes_nous_logged_in`).
        expect(choices[0].checkArgs).toEqual(["auth", "status", "nous"]);
    });

    it("runs on the install's own hermes program, in the panel (a link capture, not a terminal), with no paste step", () => {
        const target = choiceTarget(hermes, "/shared/hermes/venv/bin/hermes", hermes.loginChoices![0]);
        expect(target.cliPath).toBe("/shared/hermes/venv/bin/hermes");
        expect(target.provider.headlessLoginUrlUnsupported).toBe(false);
        expect(target.provider.requiresLoginTty).toBe(true);
        expect(target.provider.pasteLoginCode).toBe(false);
        expect(target.provider.authLoginCommand).toEqual(hermes.loginChoices![0].loginArgs);
    });

    it("Sign in with terminal keeps the whole setup, and the launch checks nothing (a provider key needs no sign-in)", () => {
        expect(hermes.authLoginCommand).toEqual(["setup", "--portal"]);
        expect(hermes.headlessLoginUrlUnsupported).toBe(true);
        expect(hermes.authCheckCommand).toEqual([]);
    });
});
