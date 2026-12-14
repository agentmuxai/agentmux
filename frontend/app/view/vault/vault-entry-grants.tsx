// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// An entry's standing grants, under its label in the Vault's table: the sites
// agents may fill it on, and the agents that may run commands or sign in with it
// without asking. Each has its own button to take it back.

import { For, Show, type JSX } from "solid-js";

import { CloseButton } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";
import { createAgentNames } from "./vault-agent-names";
import { AGENT_GRANT, agentGrantLabel, COMMAND_GRANT, commandGrantLabel, isSiteGrant, parseAgentGrant, SETTING_GRANT, settingGrantLabel, SIGNIN_GRANT, signinGrantLabel } from "./vault-grant-labels";
import { EntryShares } from "./vault-share";
import { siteOf } from "./vault-clip";

/** One kind of grant: a line of names, each with its revoke button. */
function GrantList(props: { grants: string[]; label: string; lead: string; name: (g: string) => string; stop: (g: string) => string; revoke: (g: string) => void }): JSX.Element {
    return (
        <Show when={props.grants.length > 0}>
            <div class="vault-grants" aria-label={props.label}>
                <span class="warden-manager-dim vault-grants__lead">{props.lead}</span>
                <For each={props.grants}>
                    {(grant) => (
                        <span class="vault-grant" data-origin={grant}>
                            {props.name(grant)}
                            <CloseButton size="sm" label={props.stop(grant)} onClick={() => props.revoke(grant)} />
                        </span>
                    )}
                </For>
            </div>
        </Show>
    );
}

export function EntryGrants(props: { entry: VaultEntryInfo; revoke: (grant: string) => void }): JSX.Element {
    const label = () => props.entry.label;
    const starting = (prefix: string) => props.entry.grants.filter((g) => g.startsWith(prefix));
    // A shared login's sign-in grant holds the agent's id: read the names only for an entry that has such a grant.
    const names = createAgentNames(() => (starting(SIGNIN_GRANT).length > 0 || starting(AGENT_GRANT).length > 0) && props.entry.id);
    const signin = (g: string) => signinGrantLabel(g, names);
    const agentOf = (what: "fill" | "command") => starting(AGENT_GRANT).filter((g) => parseAgentGrant(g)?.what === what);
    const agentName = (g: string) => agentGrantLabel(g, names);
    return (
        <>
            <GrantList
                grants={props.entry.grants.filter(isSiteGrant)}
                label={t("vaultGrants.site.label", { entry: label() })}
                lead={t("vaultGrants.site.lead")}
                name={siteOf}
                stop={(g) => t("vaultGrants.site.stop", { entry: label(), site: siteOf(g) })}
                revoke={props.revoke}
            />
            <GrantList
                grants={agentOf("fill")}
                label={t("vault.grants.fill.label", { entry: label() })}
                lead={t("vault.grants.fill.lead")}
                name={agentName}
                stop={(g) => t("vault.grants.fill.stop", { agent: agentName(g), entry: label() })}
                revoke={props.revoke}
            />
            <GrantList
                grants={agentOf("command")}
                label={t("vault.grants.agentCommand.label", { entry: label() })}
                lead={t("vault.grants.agentCommand.lead")}
                name={agentName}
                stop={(g) => t("vault.grants.agentCommand.stop", { agent: agentName(g), entry: label() })}
                revoke={props.revoke}
            />
            <GrantList
                grants={starting(COMMAND_GRANT)}
                label={t("vault.grants.agentCommand.label", { entry: label() })}
                lead={t("vault.grants.agentCommand.lead")}
                name={commandGrantLabel}
                stop={(g) => t("vault.grants.agentCommand.stop", { agent: commandGrantLabel(g), entry: label() })}
                revoke={props.revoke}
            />
            <GrantList
                grants={starting(SIGNIN_GRANT)}
                label={t("vaultGrants.signin.label", { entry: label() })}
                lead={t("vaultGrants.signin.lead")}
                name={signin}
                stop={(g) => t("vaultGrants.signin.stop", { entry: label(), agent: signin(g) })}
                revoke={props.revoke}
            />
            <GrantList
                grants={starting(SETTING_GRANT)}
                label={t("vaultGrants.setting.label", { entry: label() })}
                lead={t("vaultGrants.setting.lead")}
                name={settingGrantLabel}
                stop={(g) => t("vaultGrants.setting.stop", { setting: settingGrantLabel(g), entry: label() })}
                revoke={props.revoke}
            />
            <EntryShares entry={props.entry} />
        </>
    );
}
