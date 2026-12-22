// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Which account a "Login Again" signs in as, for an agent whose account other agents use too.
 *
 * A login for a provider whose token lives in the operating system's keychain (Copilot) writes only a user list
 * into the account's config folder, and the token is keyed by the GitHub user, not by the folder. Signing in "again"
 * inside a folder that several agents run on would add whichever user logged in to the folder the others run on,
 * and could make that user the folder's active one. So for such a provider the login gets an account and folder of
 * its own, and the link moves only the agent that logged in (a link is one account per agent and provider). The
 * same user signing in again still works: the keychain token is shared, and the new folder lists that user.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { linkedAccountFor } from "./login-and-confirm";

/** Config-folder variables of the providers whose sign-in sits in the OS keychain (the same set the host's login watcher keeps). */
const KEYCHAIN_HOME_VARS = ["COPILOT_HOME"];

/** Whether another agent has this account linked, as far as it can be told: a lookup that failed counts as shared. */
async function usedByAnotherAgent(accountId: string, agentDefinitionId: string): Promise<boolean> {
    try {
        const links = await RpcApi.ListAllAgentIdentitiesCommand(TabRpcClient);
        return links.some((l) => l.account_id === accountId && l.agent_id !== agentDefinitionId);
    } catch {
        return true;
    }
}

/**
 * The account an agent's relogin refreshes in place, or `undefined` to mint a new one: undefined when the agent has
 * none linked, and, for a keychain-backed provider, when another agent uses the linked account.
 */
export async function accountToReconnect(agentDefinitionId: string, provider: { id: string; authConfigDirEnvVar: string }): Promise<string | undefined> {
    const accountId = await linkedAccountFor(agentDefinitionId, provider.id);
    if (!accountId || !KEYCHAIN_HOME_VARS.includes(provider.authConfigDirEnvVar)) return accountId;
    return (await usedByAnotherAgent(accountId, agentDefinitionId)) ? undefined : accountId;
}
