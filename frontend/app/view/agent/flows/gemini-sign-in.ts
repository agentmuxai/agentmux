// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What srv's Gemini CLI sign-in check (`gemini_signin`) is told. The CLI has no sign-in command, so the check looks at what
 * it would sign in with: the ways a person can set in the agent's environment, and the folder the agent runs in.
 */

import * as MOS from "@/app/store/mos";
import { blockEnv } from "@/app/store/block-meta";

/** Only that these are set is sent: a key, and an address that could hold one. */
const SET_ONLY = ["GEMINI_API_KEY", "GOOGLE_GEMINI_BASE_URL"];
/** Switches, sent as they are. */
const SWITCHES = ["GOOGLE_GENAI_USE_VERTEXAI", "GOOGLE_GENAI_USE_GCA", "GEMINI_CLI_USE_COMPUTE_ADC"];

export function geminiCheckEnv(blockId: string, authEnv: Record<string, string> | undefined): Record<string, string> {
    const env = blockEnv(blockId);
    const set = (name: string) => !!env[name]?.trim();
    const cwd = MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", blockId))()?.meta?.["cmd:cwd"] as string | undefined;
    return {
        ...Object.fromEntries(SET_ONLY.filter(set).map((name) => [name, "set"])),
        ...Object.fromEntries(SWITCHES.filter(set).map((name) => [name, env[name]])),
        ...(cwd ? { AGENTMUX_CHECK_CWD: cwd } : {}),
        ...authEnv,
    };
}
