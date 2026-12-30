// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A signed-out row whose API key was refused says so, not that someone must sign in: the pane's own rule. */

import { type AgentUnavailable, keyWasRefused } from "@/app/store/agent-unavailable";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { linkedAccountFor } from "@/app/view/agent/flows/login-and-confirm";
import { keyServiceLabel } from "@/app/view/agent/flows/login-key-label";
import { type Accessor, createEffect, createMemo, createResource, onCleanup } from "solid-js";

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
    const [onKey, { refetch }] = createResource(asked, keyOf);
    // The account can be checked, replaced or swapped for another while the row shows.
    createEffect(() => {
        const who = asked();
        if (!who) return;
        const again = () => void refetch();
        onCleanup(onMuxEvent(WpsEvent.IdentityAccountsChanged, again));
        onCleanup(onMuxEvent(`agentidentities:changed:${who[0]}`, again));
    });
    return createMemo(() => {
        const u = unavailable();
        // `state` first: `onKey()`, and `latest` before the first answer, would suspend the pane while the row asks.
        const answered = onKey.state === "ready" || onKey.state === "refreshing";
        const key = asked() && answered ? onKey.latest : undefined;
        const failure = meta()?.["agent:last_failure"] as { code?: unknown; title?: unknown } | null | undefined;
        return u && key && keyWasRefused(key.status, failure) ? { ...u, key: key.issuer } : u;
    });
}
