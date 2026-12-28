// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What a launch writes for an ACP harness pane's pick (`agent:harness-choice`): the pick it starts on, or nothing, set on every
// launch of a harness so a reused block cannot keep the pick of its last occupant.
import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/view/identity/identity-model", () => ({ refreshAccountCache: vi.fn() }));
vi.mock("@/util/logger", () => ({ Logger: { warn: vi.fn(), error: vi.fn(), info: vi.fn() } }));

import { DEFAULT_RUNTIME_CONFIG } from "../../agent-model/types";
import { getProvider } from "./providers";
import { buildLaunchMeta } from "./launch-agent-steps";

function meta(providerId: string, harnessChoice?: Record<string, string>) {
    const provider = getProvider(providerId)!;
    return buildLaunchMeta({
        agent: { id: "agent-1", icon: "", container_image: "" } as never,
        effectiveProvider: providerId,
        provider,
        instanceName: "X",
        agentMode: "host",
        overrides: undefined,
        paneFlags: "",
        cliBin: "cli",
        cliArgs: [],
        finalWorkDir: "/w",
        envVars: {},
        runtimeConfig: DEFAULT_RUNTIME_CONFIG,
        harnessChoice,
        continueSid: "",
        contentMap: {},
        agentColor: "#fff",
    });
}

describe("buildLaunchMeta and an ACP harness's pick", () => {
    it("starts a harness pane on the pick it was given", () => {
        expect(meta("grok", { model: "grok-4", effort: "minimal" })["agent:harness-choice"]).toEqual({ model: "grok-4", effort: "minimal" });
    });

    it("clears the pick of a harness launched with none, so a reused block does not keep its last occupant's", () => {
        const m = meta("grok");
        expect("agent:harness-choice" in m).toBe(true);
        expect(m["agent:harness-choice"]).toBeNull();
    });

    it("writes nothing for a provider that is not an ACP harness", () => {
        expect("agent:harness-choice" in meta("claude", { effort: "high" })).toBe(false);
        expect("agent:harness-choice" in meta("codex")).toBe(false);
    });
});

describe("buildLaunchMeta and the suggestion marker", () => {
    it("writes null when the setting is on, so a send stays true despite an old false marker", async () => {
        const { launchPromptSuggestionHeld, suggestionLaunchMeta, PROMPT_SUGGESTION_HELD, PROMPT_SUGGESTION_ENV } = await import("./prompt-suggestions");
        const { setFullConfigAtom } = await import("@/app/store/config-signals");
        setFullConfigAtom(null);
        const env: Record<string, string> = {};
        const held = launchPromptSuggestionHeld(env);
        const provider = getProvider("claude")!;
        const written = buildLaunchMeta({
            agent: { id: "agent-1", icon: "", container_image: "" } as never,
            effectiveProvider: "claude",
            provider,
            instanceName: "X",
            agentMode: "host",
            overrides: undefined,
            paneFlags: "",
            cliBin: "cli",
            cliArgs: ["-p"],
            finalWorkDir: "/w",
            envVars: env,
            promptSuggestionHeld: held,
            runtimeConfig: DEFAULT_RUNTIME_CONFIG,
            continueSid: "",
            contentMap: {},
            agentColor: "#fff",
        });
        const merged = { [PROMPT_SUGGESTION_HELD]: { value: "false" }, ...written };
        expect(merged[PROMPT_SUGGESTION_HELD]).toBeNull();
        const sent = suggestionLaunchMeta(["-p"], merged["cmd:env"], "claude", merged[PROMPT_SUGGESTION_HELD]);
        expect(sent["cmd:env"]?.[PROMPT_SUGGESTION_ENV]).toBe("true");
        expect(meta("codex")[PROMPT_SUGGESTION_HELD]).toBeNull();
    });
});
