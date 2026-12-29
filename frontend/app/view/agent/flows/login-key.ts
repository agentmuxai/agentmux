// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An API key in place of a browser sign-in. The key is an account of Connectors > Accounts: `account.key.verify` checks
 * it with the provider (one cheap call where the provider has one) and seals it in the Vault, and the account is linked
 * to the agent, so the harness gets the key from the Vault when it starts, as it does for any account. The value is
 * only ever in the box and in that one call: it is never logged, put in a notice or kept after the call.
 */

import { t } from "@/app/i18n/i18n";
import { keyServiceLabel } from "./login-key-label";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { keyName, refreshAccountCache } from "@/app/view/identity/identity-model";

/** An account that already keeps a key for `service`, usable without asking for one. */
export interface SavedKey {
    accountId: string;
    name: string;
}

/** The key account for `service` the Vault already holds, if any: the one that checked out, newest first. */
export async function savedKeyFor(service: string): Promise<SavedKey | null> {
    const accounts = await refreshAccountCache();
    const keyed = accounts
        .filter((a) => a.provider === (service as typeof a.provider) && a.kind === "api_key" && a.status !== "invalid")
        .sort((a, b) => String(b.updated_at ?? "").localeCompare(String(a.updated_at ?? "")));
    return keyed[0] ? { accountId: keyed[0].id, name: keyName(keyed[0]) } : null;
}

/** Links the account to the agent so its key reaches the harness at the next start. */
export async function useSavedKey(agentId: string, service: string, accountId: string): Promise<void> {
    await RpcApi.LinkAgentIdentityCommand(TabRpcClient, { agent_id: agentId, account_id: accountId, provider: service });
}

/** `error` is what to show the person, or null when the key was saved and linked. */
export interface SaveKeyResult {
    error: string | null;
}

/** Checks `key` with the provider, seals it in the Vault as an account under `name`, and links it to the agent. */
export async function saveKey(agentId: string, name: string, service: string, key: string): Promise<SaveKeyResult> {
    const value = key.trim();
    if (!value) return { error: t("login.keyEmpty") };
    if (!name.trim()) return { error: t("accountForm.keyNameRequired") };
    try {
        const res = await RpcApi.AccountKeyVerifyCommand(TabRpcClient, {
            provider: service,
            name: name.trim(),
            kind: "api_key",
            apiKey: value,
            validate: true,
        });
        if (!res.valid || !res.accountId) return { error: res.error ?? t("login.keyRefused", { service: keyServiceLabel(service) }) };
        await useSavedKey(agentId, service, res.accountId);
        return { error: null };
    } catch (err) {
        return { error: (err as Error)?.message ?? String(err) };
    }
}
