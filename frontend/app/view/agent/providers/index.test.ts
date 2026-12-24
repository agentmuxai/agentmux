// Copyright 2025, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, test, expect } from "vitest";
import { hasSignInCheck } from "./sign-in-check";
import { PROVIDERS, getProvider, getProviderList } from "./index";
import type { ProviderDefinition } from "./index";

// Providers split into two classes by how they talk to the backend:
//   - OAuth CLIs (raw stream): claude, codex, gemini — authType "oauth",
//     outputFormat "raw", no defaultArgs.
//   - ACP providers:           pi (cli-managed: its own logins, checked
//     through `pi --list-models`), `outputFormat: "acp"`.
const OAUTH_CLI_IDS = ["claude", "codex", "gemini"] as const;
const ACP_IDS = ["pi"] as const;
const ACP_CLI_MANAGED_IDS = ["pi"] as const;

describe("PROVIDERS", () => {
    test("includes the OAuth CLI trio and the ACP providers", () => {
        const ids = Object.keys(PROVIDERS);
        for (const id of OAUTH_CLI_IDS) expect(ids).toContain(id);
        for (const id of ACP_IDS) expect(ids).toContain(id);
    });

    test("all providers have required fields", () => {
        for (const [id, provider] of Object.entries(PROVIDERS)) {
            expect(provider.id).toBe(id);
            expect(provider.displayName).toBeTruthy();
            expect(provider.cliCommand).toBeTruthy();
            expect(Array.isArray(provider.defaultArgs)).toBe(true);
            expect(provider.outputFormat).toBeTruthy();
            expect(provider.authType).toBeTruthy();
            expect(Array.isArray(provider.authCheckCommand)).toBe(true);
            expect(Array.isArray(provider.authLoginCommand)).toBe(true);
            expect(provider.docsUrl).toBeTruthy();
            expect(provider.icon).toBeTruthy();
        }
    });

    test("OAuth CLI providers are in raw output mode with no default args", () => {
        for (const id of OAUTH_CLI_IDS) {
            const provider = PROVIDERS[id];
            expect(provider.outputFormat).toBe("raw");
            expect(provider.defaultArgs).toEqual([]);
        }
    });

    // docs/specs/SPEC_PROVIDER_AWARE_STARTUP_INSTRUCTIONS_2026_08_24.md §2's
    // per-provider table, pinned so a future edit can't silently drift from
    // the researched/cited values. Mirrors the Rust registry's
    // `startup_instructions_filename_matches_researched_table` test.
    test("startupInstructionsFilename matches researched table", () => {
        const expected: Record<string, string | undefined> = {
            claude: "CLAUDE.md",
            codex: "AGENTS.md",
            gemini: "GEMINI.md",
            copilot: "AGENTS.md",
            pi: "AGENTS.md",
        };
        for (const [id, filename] of Object.entries(expected)) {
            expect(PROVIDERS[id]?.startupInstructionsFilename).toBe(filename);
        }
    });

    test("OAuth CLI providers use OAuth auth type", () => {
        for (const id of OAUTH_CLI_IDS) {
            expect(PROVIDERS[id].authType).toBe("oauth");
        }
    });

    test("ACP providers use the ACP output format", () => {
        // The output-format invariant is uniform across ACP
        // providers — they all speak ACP regardless of how they
        // authenticate.
        for (const id of ACP_IDS) {
            expect(PROVIDERS[id].outputFormat).toBe("acp");
        }
    });

    // pi keeps its own logins (no account to bind); srv checks them with
    // the pi beside pi-acp (SPEC_PI_HARNESS_VIA_PI_ACP_2026_10_06.md).
    test("ACP cli-managed providers check sign-in through their own CLI (pi)", () => {
        for (const id of ACP_CLI_MANAGED_IDS) {
            expect(PROVIDERS[id].authType).toBe("cli-managed");
            expect(PROVIDERS[id].authCheckCommand).toEqual(["--list-models"]);
            expect(PROVIDERS[id].authLoginCommand).toEqual(["--terminal-login"]);
            expect(PROVIDERS[id].authConfigDirEnvVar).toBe("PI_CODING_AGENT_DIR");
        }
    });
});

describe("claude provider", () => {
    const claude = PROVIDERS.claude;

    test("has correct CLI command", () => {
        expect(claude.cliCommand).toBe("claude");
    });

    test("has correct auth commands", () => {
        expect(claude.authCheckCommand).toEqual(["auth", "status", "--json"]);
        expect(claude.authLoginCommand).toEqual(["auth", "login"]);
    });

    test("has correct npm package", () => {
        expect(claude.npmPackage).toBe("@anthropic-ai/claude-code");
    });
});

describe("codex provider", () => {
    const codex = PROVIDERS.codex;

    test("has correct CLI command", () => {
        expect(codex.cliCommand).toBe("codex");
    });

    test("has correct auth commands", () => {
        expect(codex.authCheckCommand).toEqual(["login", "status"]);
        expect(codex.authLoginCommand).toEqual(["login"]);
    });

    test("has correct npm package", () => {
        expect(codex.npmPackage).toBe("@openai/codex");
    });
});

describe("gemini provider", () => {
    const gemini = PROVIDERS.gemini;

    test("has correct CLI command", () => {
        expect(gemini.cliCommand).toBe("gemini");
    });

    // Gemini CLI has no `auth` command: it would take the words as a prompt for the model.
    test("runs nothing to check or to start a sign-in, and says what to add", () => {
        expect(gemini.authCheckCommand).toEqual([]);
        expect(gemini.authLoginCommand).toEqual([]);
        expect(gemini.signInHelp).toContain("GEMINI_API_KEY");
        expect(gemini.signInHelp).toContain("Antigravity CLI");
        // A running agent keeps its old variables when its pane is closed: only a shut down starts it with new ones.
        expect(gemini.signInHelp).toContain("shut the agent down, then open it again");
    });

    // srv still answers for it, so a turn that runs does show the agent signed in.
    test("still has a sign-in check, which Muse does not", () => {
        expect(hasSignInCheck(gemini)).toBe(true);
        expect(hasSignInCheck(PROVIDERS.claude)).toBe(true);
        expect(hasSignInCheck(PROVIDERS.muse)).toBe(false);
        expect(hasSignInCheck(undefined)).toBe(false);
    });

    test("has correct npm package", () => {
        expect(gemini.npmPackage).toBe("@google/gemini-cli");
    });
});

describe("getProvider", () => {
    test("returns provider by id", () => {
        const claude = getProvider("claude");
        expect(claude).toBeDefined();
        expect(claude!.id).toBe("claude");
    });

    test("returns undefined for unknown id", () => {
        const unknown = getProvider("unknown");
        expect(unknown).toBeUndefined();
    });
});

describe("getProviderList", () => {
    test("returns all providers as array", () => {
        const list = getProviderList();
        expect(list).toHaveLength(Object.keys(PROVIDERS).length);
        expect(list.map((p) => p.id)).toEqual(
            expect.arrayContaining([...OAUTH_CLI_IDS, ...ACP_IDS]),
        );
    });

    // Grok Build and Muse Code sign in with `<cli> login` and have no status command: they
    // are OAuth-class (an account each, under their config dir) and srv reads their login
    // file for the check, so the check command is empty (identity/resolver/cli_sign_in_files.rs).
    // Copilot 1.0.x has `copilot login` and no `auth` command (`auth login` and `auth status` are read as a prompt and
    // exit 1), so a panel that ran them printed "Invalid command format" and no link. Its sign-in is asked over ACP.
    test("copilot logs in with `login --device-code` and is checked over ACP", () => {
        expect(PROVIDERS.copilot.authLoginCommand).toEqual(["login", "--device-code"]);
        expect(PROVIDERS.copilot.authCheckCommand).toEqual(["--acp"]);
        expect(PROVIDERS.copilot.requiresLoginTty).toBe(true);
        expect(PROVIDERS.copilot.pasteLoginCode).toBe(false);
        expect(PROVIDERS.copilot.authLoginCommand[0]).not.toBe("auth");
    });

    test("muse tells the person to press Enter in its login window", () => {
        expect(PROVIDERS.muse.terminalLoginHint).toMatch(/Enter/);
    });

    test("pi tells the person what to do in its login window", () => {
        expect(PROVIDERS.pi.terminalLoginHint).toMatch(/\/login/);
    });

    test("grok and muse are OAuth-class with a login file, not a status command", () => {
        const expected = { grok: "GROK_HOME", muse: "XDG_CONFIG_HOME" } as const;
        for (const id of ["grok", "muse"] as const) {
            expect(PROVIDERS[id].authType).toBe("oauth");
            expect(PROVIDERS[id].authCheckCommand).toEqual([]);
            expect(PROVIDERS[id].authLoginCommand).toEqual(id === "grok" ? ["login", "--device-auth"] : ["login"]);
            expect(PROVIDERS[id].authConfigDirEnvVar).toBe(expected[id]);
        }
        // Both device logins print a sign-in link (Muse's carries its code), so the in-app sign-in captures it.
        expect(PROVIDERS.grok.headlessLoginUrlUnsupported).toBeUndefined();
        expect(PROVIDERS.muse.headlessLoginUrlUnsupported).toBeUndefined();
        // Their device logins have nothing to paste. Claude and Codex still do.
        expect(PROVIDERS.grok.pasteLoginCode).toBe(false);
        expect(PROVIDERS.muse.pasteLoginCode).toBe(false);
        // Muse on a terminal waits for Enter before it opens the browser; piped it prints the link and waits for approval.
        expect(PROVIDERS.muse.requiresLoginTty).toBeUndefined();
        expect(PROVIDERS.claude.pasteLoginCode).toBeUndefined();
        expect(PROVIDERS.codex.pasteLoginCode).toBeUndefined();
    });
});
