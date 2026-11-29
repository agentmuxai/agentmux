// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// "Fail over to this account": the person's permission on an account (`identity.account.set_failover`,
// srv's `account_episodes::failover`). Failover is off for every provider: an agent that hits its
// usage limit is moved onto an account by itself only if the person allowed that account.

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { PROVIDERS, resolveProviderAlias } from "@/app/view/agent/providers/catalog";
import { refreshAccountCache, type Account } from "./identity-model";

/** The one sentence the menu and the account's details give for why failover is off until an account is allowed. */
export const FAILOVER_OFF_WHY =
    "Off until you allow it: moving an agent to another account when a limit is hit can break the provider's terms of use. Switching an agent's account yourself always works.";

/** What the account's details say about failover. */
export function failoverText(account: Account): string {
    return account.context.failover_ok ? "Allowed: an agent out of quota may be moved to this account." : `Off. ${FAILOVER_OFF_WHY}`;
}

/** What the row menu's "Fail over to this account" item calls, or nothing for an account no agent runs on. */
export function failoverToggle(account: Account): ((allow: boolean) => void) | undefined {
    if (!PROVIDERS[resolveProviderAlias(account.provider)]) return undefined;
    return (allow) => {
        void RpcApi.IdentityAccountSetFailoverCommand(TabRpcClient, { account_id: account.id, allow }).then(() => refreshAccountCache());
    };
}
