// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A signed-out row whose account is an API key says the key was rejected, not that someone must sign in. */

import type { AgentUnavailable } from "@/app/store/agent-unavailable";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { linkedAccountFor } from "@/app/view/agent/flows/login-and-confirm";
import { keyServiceLabel } from "@/app/view/agent/flows/login-key-label";
import { type Accessor, createMemo, createResource } from "solid-js";

/** Who issued the key the agent is on ("Anthropic"), or undefined when its account is not a key. */
async function keyIssuerOf([agentId, provider]: readonly [string, string]): Promise<string | undefined> {
    try {
        const id = await linkedAccountFor(agentId, provider, true);
        const account = id ? await RpcApi.GetIdentityAccountCommand(TabRpcClient, { id }) : undefined;
        return account?.kind === "api_key" ? keyServiceLabel(account.provider) : undefined;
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
    const [issuer] = createResource(asked, keyIssuerOf);
    return createMemo(() => {
        const u = unavailable();
        // `latest`, not the call: a row must not suspend while it asks.
        const key = asked() ? issuer.latest : undefined;
        return u && key ? { ...u, key } : u;
    });
}
