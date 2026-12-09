// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Resolve the `[envVar, value]` pair to inject for an agent's model vendor
 * override, if any — redirects the harness at a non-default backend (e.g.
 * `ANTHROPIC_BASE_URL` for a `claude`-provider agent). Pure — no I/O — so
 * it's directly unit-testable without agent-model.ts's heavy launch-flow
 * dependencies (RpcApi, block stores, etc.).
 *
 * `null` when there's nothing to override (no `modelVendorBaseUrl`) OR the
 * provider doesn't declare `baseUrlEnvVar` — the latter should already be
 * impossible by the time an agent reaches launch (rejected at
 * `agent.define`), but this stays defensive rather than trusting that
 * write-time validation is the only thing that can ever set this field.
 * Mirrors agentmux-srv's `resolve_vendor_env_override`.
 */
export function resolveVendorEnvOverride(
    modelVendorBaseUrl: string | undefined,
    baseUrlEnvVar: string | undefined,
): [string, string] | null {
    if (!modelVendorBaseUrl || !baseUrlEnvVar) {
        return null;
    }
    return [baseUrlEnvVar, modelVendorBaseUrl];
}

/** Anthropic's own API, the one place a Claude sign-in goes. Mirrors srv's `agent_env::is_anthropic_url`. */
function isAnthropicUrl(url: string): boolean {
    const rest = url.startsWith("https://") ? url.slice("https://".length) : null;
    if (rest === null || /[@?#]/.test(rest)) return false;
    const [host, port] = rest.split("/")[0].split(":", 2);
    return host.toLowerCase() === "api.anthropic.com" && (port === undefined || port === "443");
}

/**
 * Whether the pane's environment points the CLI at a model server of its own (a local model, a LAN
 * server, a proxy). Such an agent needs no sign-in. For Claude Code, srv takes the sign-in out of every
 * spawn and gives the CLI a private folder and a placeholder key (mirrors srv's
 * `spawn_env::endpoint::requested`, so the launch asks for a sign-in exactly when the spawn would use
 * one). For Pi and OpenCode, srv writes the server into their config (`acp_local_model`).
 */
export function usesOwnModelServer(baseUrlEnvVar: string | undefined, env: Record<string, string>): boolean {
    if (baseUrlEnvVar === "AGENTMUX_LOCAL_MODEL_URL") return !!env[baseUrlEnvVar]?.trim();
    if (baseUrlEnvVar !== "ANTHROPIC_BASE_URL") return false;
    return Object.entries(env).some(
        ([name, value]) => name.toUpperCase() === baseUrlEnvVar && !!value.trim() && !isAnthropicUrl(value.trim()),
    );
}
