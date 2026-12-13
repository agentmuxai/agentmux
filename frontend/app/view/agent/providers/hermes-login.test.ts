// Copyright 2024-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { PROVIDERS } from "./index";

describe("Hermes sign-in", () => {
    it("Log in is the Nous Portal sign-in (a browser page), not the whole setup wizard", () => {
        const hermes = PROVIDERS.hermes;
        expect(hermes.authLoginCommand).toEqual(["setup", "--portal"]);
        // No status command: the login ends when its terminal does (run-provider-login's wizard wait).
        expect(hermes.authCheckCommand).toEqual([]);
        expect(hermes.requiresLoginTty).toBe(true);
    });
});
