// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { getProvider } from "./providers";
import { buildPaneArgs } from "./buildRuntimeArgs";
import { acceptsPromptSuggestions, versionAtLeast, withPromptSuggestions } from "./prompt-suggestions";
import type { AgentRuntimeConfig } from "../../agent-model/types";

const PRINT = ["-p", "--output-format", "stream-json", "--verbose"];
const SDK = ["--input-format", "stream-json", "--output-format", "stream-json", "--verbose"];
const runtime: AgentRuntimeConfig = { permissionMode: "bypass", model: "sonnet", effort: "medium" };

describe("versionAtLeast", () => {
    it("accepts 2.1.354 and newer, and rejects an older, short, or unknown version", () => {
        expect(versionAtLeast("2.1.354", "2.1.354")).toBe(true);
        expect(versionAtLeast("2.1.355", "2.1.354")).toBe(true);
        expect(versionAtLeast("2.2.0", "2.1.354")).toBe(true);
        expect(versionAtLeast("2.1.354-rc.1", "2.1.354")).toBe(true);
        expect(versionAtLeast("2.1.353", "2.1.354")).toBe(false);
        expect(versionAtLeast("2.1", "2.1.354")).toBe(false);
        expect(versionAtLeast("latest", "2.1.354")).toBe(false);
        expect(versionAtLeast("", "2.1.354")).toBe(false);
        expect(versionAtLeast(undefined, "2.1.354")).toBe(false);
    });
});

describe("withPromptSuggestions", () => {
    it("appends the flag once for a print or SDK launch at 2.1.354", () => {
        expect(withPromptSuggestions(PRINT, "2.1.354")).toEqual([...PRINT, "--prompt-suggestions"]);
        expect(withPromptSuggestions(SDK, "2.1.354")).toEqual([...SDK, "--prompt-suggestions"]);
        expect(acceptsPromptSuggestions(PRINT)).toBe(true);
        expect(acceptsPromptSuggestions(SDK)).toBe(true);
    });

    it("leaves an older CLI, an unknown version, and a non-stream launch alone", () => {
        expect(withPromptSuggestions(PRINT, "2.1.353")).toEqual(PRINT);
        expect(withPromptSuggestions(PRINT, "latest")).toEqual(PRINT);
        expect(withPromptSuggestions(PRINT, undefined)).toEqual(PRINT);
        expect(withPromptSuggestions(["-p", "--verbose"], "2.1.354")).toEqual(["-p", "--verbose"]);
        expect(withPromptSuggestions(["--output-format", "stream-json", "--verbose"], "2.1.354")).toEqual([
            "--output-format",
            "stream-json",
            "--verbose",
        ]);
    });

    it("does not add the flag twice, and leaves an explicit off alone", () => {
        const once = [...PRINT, "--prompt-suggestions"];
        expect(withPromptSuggestions(once, "2.1.354")).toEqual(once);
        const off = [...PRINT, "--prompt-suggestions", "false"];
        expect(withPromptSuggestions(off, "2.1.354")).toEqual(off);
        const glued = [...SDK, "--prompt-suggestions=off"];
        expect(withPromptSuggestions(glued, "2.1.354")).toEqual(glued);
    });
});

describe("buildPaneArgs and the CLI version", () => {
    const claude = getProvider("claude")!;

    it("adds the flag only when the caller passes a version that has it", () => {
        const host = buildPaneArgs(claude, "host", runtime, "", "2.1.354");
        expect(host.filter((arg) => arg === "--prompt-suggestions")).toEqual(["--prompt-suggestions"]);
        expect(buildPaneArgs(claude, "host", runtime, "")).not.toContain("--prompt-suggestions");
        expect(buildPaneArgs(claude, "host", runtime, "", "2.1.353")).not.toContain("--prompt-suggestions");
        expect(buildPaneArgs(claude, "container", runtime, "", "2.1.354")).toContain("--prompt-suggestions");
    });

    it("does not add the flag to a harness whose launch is not Claude's print or SDK mode", () => {
        const codex = getProvider("codex")!;
        expect(buildPaneArgs(codex, "host", runtime, "", "2.1.354")).not.toContain("--prompt-suggestions");
    });
});
