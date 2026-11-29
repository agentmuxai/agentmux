// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Harnesses AgentMux no longer offers, with the one sentence an agent that used one is shown. The agent is kept, with its
 * history, and does not start. Mirrors `retired_reason` in crates/srv-core/src/backend/providers.rs, which is what srv
 * refuses with (`retired-providers.test.ts` fails when the two sentences differ). A provider that is offered is never here.
 */
const ANTIGRAVITY =
    "Antigravity is no longer available in AgentMux: Google's terms do not allow third-party tools to use its login, so use Gemini with a Google AI Studio or Gemini Enterprise API key, or another harness.";

const RETIRED: Record<string, string> = {
    antigravity: ANTIGRAVITY,
    agy: ANTIGRAVITY,
    "antigravity-cli": ANTIGRAVITY,
    antigravity_cli: ANTIGRAVITY,
};

/** Why `provider` is no longer offered, or undefined for a harness that is. */
export function retiredProviderReason(provider: string | undefined): string | undefined {
    return RETIRED[(provider ?? "").trim().toLowerCase()];
}

/**
 * The transcript format an agent on a retired harness wrote, so its history still reads with the right translator.
 * Undefined for a harness that is offered (its own catalog entry says).
 */
export function retiredProviderFormat(provider: string | undefined): string | undefined {
    return retiredProviderReason(provider) ? "agy-stream-json" : undefined;
}
