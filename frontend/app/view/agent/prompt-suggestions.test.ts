// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it } from "vitest";
import { setFullConfigAtom } from "@/app/store/config-signals";
import { getProvider } from "./providers";
import { buildPaneArgs } from "./buildRuntimeArgs";
import { acceptsPromptSuggestions, versionAtLeast, withPromptSuggestions } from "./prompt-suggestions";
import type { AgentRuntimeConfig } from "../../agent-model/types";

afterEach(() => setFullConfigAtom(null));

const PRINT = ["-p", "--output-format", "stream-json", "--verbose"];
const SDK = ["--input-format", "stream-json", "--output-format", "stream-json", "--verbose"];
const runtime: AgentRuntimeConfig = { permissionMode: "bypass", model: "sonnet", effort: "medium" };

describe("versionAtLeast", () => {

    it("accepts 2.1.354 and newer, and rejects an older, short, or unknown version", () => {
        expect(versionAtLeast("2.1.354", "2.1.354")).toBe(true);
        expect(versionAtLeast("2.1.355", "2.1.354")).toBe(true);
        expect(versionAtLeast("2.2.0", "2.1.354")).toBe(true);
        expect(versionAtLeast("2.1.354-rc.1", "2.1.354")).toBe(true);
        expect(versionAtLeast("2.1.354 (Claude Code)", "2.1.354")).toBe(true);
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
        expect(withPromptSuggestions(PRINT, "2.1.354 (Claude Code)")).toEqual([...PRINT, "--prompt-suggestions"]);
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

    it("passes false, and strips the flag from an older CLI, when suggestions are off", () => {
        expect(withPromptSuggestions(PRINT, "2.1.354", false)).toEqual([...PRINT, "--prompt-suggestions", "false"]);
        expect(withPromptSuggestions(SDK, "2.1.354", false)).toEqual([...SDK, "--prompt-suggestions", "false"]);
        expect(withPromptSuggestions([...PRINT, "--prompt-suggestions"], "2.1.353", false)).toEqual(PRINT);
        expect(withPromptSuggestions(PRINT, "2.1.353", false)).toEqual(PRINT);
        expect(withPromptSuggestions(PRINT, undefined, false)).toEqual(PRINT);
    });
});

describe("the prompt-suggestion environment variable", () => {

    it("sets it true unless the person already set it, and forces false when suggestions are off", async () => {
        const mod = await import("./prompt-suggestions");
        const apply = mod.applyPromptSuggestionEnv;
        expect(typeof apply).toBe("function");
        const env: Record<string, string> = { KEEP: "1" };
        apply(env, true);
        expect(env).toEqual({ KEEP: "1", CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION: "true" });
        env.CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION = "false";
        apply(env, true);
        expect(env.CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION).toBe("false");
        env.CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION = "";
        apply(env, true);
        expect(env.CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION).toBe("");
        apply(env, false);
        expect(env.CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION).toBe("false");
        expect(env.KEEP).toBe("1");
    });

    it("copies a Claude pane's env onto the next spawn, and leaves another harness's env alone", async () => {
        const { suggestionLaunchMeta } = await import("./prompt-suggestions");
        const on = suggestionLaunchMeta(["-p"], { KEEP: "1" }, "claude");
        expect(on).toEqual({
            "cmd:args": ["-p"],
            "cmd:env": { KEEP: "1", CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION: "true" },
        });
        const theirs = suggestionLaunchMeta(["-p"], { KEEP: "1", CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION: "false" }, "claude");
        expect(theirs["cmd:env"]?.CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION).toBe("false");
        setFullConfigAtom({ settings: { "agent:promptsuggestions": false } } as never);
        const off = suggestionLaunchMeta(["-p"], { KEEP: "1", CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION: "true" }, "claude");
        expect(off["cmd:env"]?.CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION).toBe("false");
        expect(off["cmd:env"]?.KEEP).toBe("1");
        expect(suggestionLaunchMeta(["-p"], { KEEP: "1" }, "codex")).toEqual({ "cmd:args": ["-p"] });
        expect(suggestionLaunchMeta(["-p"], undefined, "claude")).toEqual({ "cmd:args": ["-p"] });
    });

    it("asks Claude again after the setting goes off and on, and keeps a value the person set", async () => {
        const { suggestionLaunchMeta: launch, PROMPT_SUGGESTION_HELD: heldKey } = await import("./prompt-suggestions");
        const round = (start: Record<string, string>) => {
            setFullConfigAtom(null);
            let env: unknown = start;
            let held: unknown;
            const step = () => {
                const out = launch(["-p"], env, "claude", held);
                env = out["cmd:env"];
                held = out[heldKey];
                return out["cmd:env"]?.CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION;
            };
            const on = step();
            setFullConfigAtom({ settings: { "agent:promptsuggestions": false } } as never);
            const off = step();
            const offAgain = step();
            setFullConfigAtom(null);
            const back = step();
            return { on, off, offAgain, back };
        };
        expect(round({ KEEP: "1" })).toEqual({ on: "true", off: "false", offAgain: "false", back: "true" });
        for (const own of ["true", "false", ""]) {
            expect(round({ KEEP: "1", CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION: own })).toEqual({
                on: own,
                off: "false",
                offAgain: "false",
                back: own,
            });
        }
    });

    it("a launch that starts off asks again when the setting is on, and keeps a person's own false", async () => {
        const { launchPromptSuggestionHeld, suggestionLaunchMeta, PROMPT_SUGGESTION_HELD, PROMPT_SUGGESTION_ENV } = await import("./prompt-suggestions");
        const run = (start: Record<string, string>) => {
            setFullConfigAtom({ settings: { "agent:promptsuggestions": false } } as never);
            const env = { ...start };
            const held = launchPromptSuggestionHeld(env);
            const stillOff = suggestionLaunchMeta(["-p"], env, "claude", held);
            setFullConfigAtom(null);
            const back = suggestionLaunchMeta(["-p"], stillOff["cmd:env"], "claude", stillOff[PROMPT_SUGGESTION_HELD]);
            return back["cmd:env"]?.[PROMPT_SUGGESTION_ENV];
        };
        expect(run({})).toBe("true");
        expect(run({ [PROMPT_SUGGESTION_ENV]: "false" })).toBe("false");
    });
});

describe("buildPaneArgs and the CLI version", () => {

    const claude = getProvider("claude")!;

    it("adds the flag only when the caller passes a version that has it", () => {
        const host = buildPaneArgs(claude, "host", runtime, "", "2.1.354");
        expect(host.filter((arg) => arg === "--prompt-suggestions")).toEqual(["--prompt-suggestions"]);
        expect(buildPaneArgs(claude, "host", runtime, "", "2.1.354 (Claude Code)").filter((arg) => arg === "--prompt-suggestions")).toEqual([
            "--prompt-suggestions",
        ]);
        expect(buildPaneArgs(claude, "host", runtime, "")).not.toContain("--prompt-suggestions");
        expect(buildPaneArgs(claude, "host", runtime, "", "2.1.353")).not.toContain("--prompt-suggestions");
        expect(buildPaneArgs(claude, "container", runtime, "", "2.1.354")).toContain("--prompt-suggestions");
    });

    it("does not add the flag to a harness whose launch is not Claude's print or SDK mode", () => {
        const codex = getProvider("codex")!;
        expect(buildPaneArgs(codex, "host", runtime, "", "2.1.354")).not.toContain("--prompt-suggestions");
    });

    it("passes the flag as false for a new enough Claude when suggestions are off", () => {
        setFullConfigAtom({ settings: { "agent:promptsuggestions": false } } as never);
        const host = buildPaneArgs(claude, "host", runtime, "", "2.1.354");
        expect(host.slice(-2)).toEqual(["--prompt-suggestions", "false"]);
        expect(buildPaneArgs(claude, "container", runtime, "", "2.1.354").slice(-2)).toEqual(["--prompt-suggestions", "false"]);
        expect(buildPaneArgs(claude, "host", runtime, "", "2.1.353")).not.toContain("--prompt-suggestions");
    });
});
