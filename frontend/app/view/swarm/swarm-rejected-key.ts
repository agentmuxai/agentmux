// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A signed-out row whose API key was refused says so, not that someone must sign in: the pane's own rule. */

import { type AgentUnavailable, keyWasRefused } from "@/app/store/agent-unavailable";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { linkedAccountFor } from "@/app/view/agent/flows/login-and-confirm";
import { keyServiceLabel } from "@/app/view/agent/flows/login-key-label";
import { type Accessor, createMemo, createResource } from "solid-js";

/** The key the agent is on: who issued it ("Anthropic") and its account's status. Undefined when its account is not a key. */
async function keyOf([agentId, provider]: readonly [string, string]): Promise<{ issuer: string; status: string } | undefined> {
    try {
        const id = await linkedAccountFor(agentId, provider, true);
        const account = id ? await RpcApi.GetIdentityAccountCommand(TabRpcClient, { id }) : undefined;
        return account?.kind === "api_key" ? { issuer: keyServiceLabel(account.provider), status: account.status } : undefined;
    } catch {
        return undefined;
    }
}

export function withRejectedKey(
    unavailable: Accessor<AgentUnavailable | null>,
    meta: Accessor<Record<string, unknown> | null | undefined>,
): Accessor<AgentUnavailable | null> {
    // Asked only for a signed-out row, and again each time it becomes one.
    const asked = createMemo(
        () => {
            const agentId = meta()?.["agentId"];
            const provider = meta()?.["agentProvider"];
            if (unavailable()?.reason !== "signed_out" || typeof agentId !== "string" || typeof provider !== "string") return false;
            return [agentId, provider] as const;
        },
        undefined,
        { equals: (a, b) => String(a) === String(b) },
    );
    const [onKey] = createResource(asked, keyOf);
    return createMemo(() => {
        const u = unavailable();
        // `latest`, not the call: a row must not suspend while it asks.
        const key = asked() ? onKey.latest : undefined;
        const failure = meta()?.["agent:last_failure"] as { code?: unknown; title?: unknown } | null | undefined;
        return u && key && keyWasRefused(key.status, failure) ? { ...u, key: key.issuer } : u;
    });
}
