// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { accountLoginArgs, AGY_FILE_STORAGE_VAR, mintsAccountDir, withAccountEnv } from "./agy-account";

const VAR = "AGENTMUX_AGY_HOME";
const LOGIN = ["acp", "--login"];

describe("an agy account's login", () => {
    it("names the folder as agy's home and keeps the sign-in in a file of it", () => {
        const env = withAccountEnv("agy", { [VAR]: "/ids/a1/agy" }, VAR);
        expect(env).toEqual({ [VAR]: "/ids/a1/agy", [AGY_FILE_STORAGE_VAR]: "1" });
        expect(accountLoginArgs("agy", LOGIN, env, VAR)).toEqual(["acp", "--login", "--gemini-dir=/ids/a1/agy"]);
    });

    it("leaves the machine's own sign-in and every other provider alone", () => {
        expect(withAccountEnv("agy", {}, VAR)).toEqual({});
        expect(accountLoginArgs("agy", LOGIN, { [VAR]: "/shared/agy" }, VAR)).toEqual(LOGIN);
        expect(withAccountEnv("claude", { CLAUDE_CONFIG_DIR: "/c" }, "CLAUDE_CONFIG_DIR")).toEqual({ CLAUDE_CONFIG_DIR: "/c" });
        expect(accountLoginArgs("claude", ["auth", "login"], { CLAUDE_CONFIG_DIR: "/c", [AGY_FILE_STORAGE_VAR]: "1" }, "CLAUDE_CONFIG_DIR")).toEqual(["auth", "login"]);
    });

    it("makes an account folder for agy only when asked to", () => {
        expect(mintsAccountDir("agy", {})).toBe(false);
        expect(mintsAccountDir("agy", { addAccount: true })).toBe(true);
        expect(mintsAccountDir("agy", { existingAccountId: "a1" })).toBe(true);
        expect(mintsAccountDir("claude", {})).toBe(true);
    });
});
