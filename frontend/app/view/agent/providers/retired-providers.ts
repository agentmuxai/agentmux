// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Harnesses AgentMux no longer offers, with the one sentence an agent that used one is shown. The agent is kept, with its
 * history, and does not start. Mirrors `retired_reason` in crates/srv-core/src/backend/providers.rs, which is what srv
 * refuses with (`retired-providers.test.ts` fails when the two sentences differ). A provider that is offered is never here.
 */
const ANTIGRAVITY =
    "The earlier Antigravity integration is no longer available in AgentMux: it ran Google's login outside Google's own program, which its terms do not allow. Change this agent to Antigravity CLI (it runs Google's own agy), or to another harness.";

const removed = (name: string) => `${name} is no longer available in AgentMux: it was removed in this version. Change this agent to another harness, or delete it.`;
const AIDER = removed("Aider");
const CLINE = removed("Cline");
const CRUSH = removed("Crush");
const GOOSE = removed("Goose");
const KILO = removed("Kilo");
const KIMI = removed("Kimi");
const MUXCODE = removed("MuxCode");
const OPENCLAW = removed("OpenClaw");
const QWEN = removed("Qwen Code");

const RETIRED: Record<string, string> = {
    antigravity: ANTIGRAVITY,
    antigravity_cli: ANTIGRAVITY,
    aider: AIDER,
    "aider-chat": AIDER,
    cline: CLINE,
    "cline-cli": CLINE,
    crush: CRUSH,
    "crush-cli": CRUSH,
    goose: GOOSE,
    "goose-cli": GOOSE,
    kilo: KILO,
    kilocode: KILO,
    "kilo-code": KILO,
    kimi: KIMI,
    "kimi-cli": KIMI,
    kimi_code: KIMI,
    muxcode: MUXCODE,
    "mux-code": MUXCODE,
    mux_code: MUXCODE,
    openclaw: OPENCLAW,
    "openclaw-cli": OPENCLAW,
    "open-claw": OPENCLAW,
    qwen: QWEN,
    "qwen-code": QWEN,
    "qwen3-coder": QWEN,
};

/** The transcript format each retired harness wrote, so its history still reads with the translator it was written for. */
const RETIRED_FORMAT: Record<string, string> = {
    antigravity: "agy-stream-json",
    aider: "raw",
    cline: "acp",
    crush: "raw",
    goose: "acp",
    kilo: "acp",
    kimi: "kimi-stream-json",
    muxcode: "claude-stream-json",
    openclaw: "acp",
    qwen: "qwen-stream-json",
};

const RETIRED_CANONICAL: Record<string, string> = {
    antigravity_cli: "antigravity",
    "aider-chat": "aider",
    "cline-cli": "cline",
    "crush-cli": "crush",
    "goose-cli": "goose",
    kilocode: "kilo",
    "kilo-code": "kilo",
    "kimi-cli": "kimi",
    kimi_code: "kimi",
    "mux-code": "muxcode",
    mux_code: "muxcode",
    "openclaw-cli": "openclaw",
    "open-claw": "openclaw",
    "qwen-code": "qwen",
    "qwen3-coder": "qwen",
};

/** A refusal as a person reads it: srv puts a code in front (`INVALID_PROVIDER: ...`) for the programs that ask. */
export function withoutErrorCode(message: string): string {
    return message.replace(/^[A-Z][A-Z_]+: /, "");
}

/**
 * A harness that still runs but is not offered for a new agent, and the one that replaces it: Gemini CLI reaches only a Gemini
 * API key or an enterprise licence now, so Antigravity CLI (`agy`) takes its place. Agents already on it are kept and work.
 * Mirrors `superseded_by` in crates/srv-core/src/backend/providers.rs.
 */
const SUPERSEDED: Record<string, string> = { gemini: "agy", "gemini-cli": "agy" };

/** The harness that replaces `provider` for a new agent, or undefined when `provider` is not superseded. */
export function supersededProvider(provider: string | undefined): string | undefined {
    return SUPERSEDED[(provider ?? "").trim().toLowerCase()];
}

/** Why `provider` is no longer offered, or undefined for a harness that is. */
export function retiredProviderReason(provider: string | undefined): string | undefined {
    return RETIRED[(provider ?? "").trim().toLowerCase()];
}

/**
 * The transcript format an agent on a retired harness wrote, so its history still reads with the right translator.
 * Undefined for a harness that is offered (its own catalog entry says).
 */
export function retiredProviderFormat(provider: string | undefined): string | undefined {
    const id = (provider ?? "").trim().toLowerCase();
    return retiredProviderReason(id) ? RETIRED_FORMAT[RETIRED_CANONICAL[id] ?? id] : undefined;
}
