// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// An Anthropic API key as an account of a Claude agent's chip menu
// (docs/specs/SPEC_AGENT_PANE_API_KEY_ACCOUNT_SWITCH_2026_11_16.md). A key is stored under provider
// `anthropic`, not `claude`, so the provider match the menu uses for plans does not see it; these
// helpers are the one place that says what a key is, what it is called and where it is offered.

import { accountLabel, boundAccountEmail, isApiKey, keyName, type Account } from "@/app/view/identity/identity-model";
import { resolveProviderAlias } from "../providers";
import { lastLinkedAccountId } from "../providers/provider-id-aliases";

/** The mark a key account carries wherever it is named, so it cannot be mistaken for a plan. */
export const API_MARK = "API";

/** An Anthropic API key: provider `anthropic`, kind `api_key`. */
export function isKeyAccount(a: { provider?: string; kind?: string } | null | undefined): boolean {
    return !!a && a.kind === "api_key" && a.provider === "anthropic";
}

/** The name the person gave the key: its display name, else its account name. */
/** What the chip and its notices call a key: "Work key · API". */
function keyLabel(a: Account): string {
    return `${keyName(a)} · ${API_MARK}`;
}

/** What a plan or a key is called in the chip: a plan by its login, a key by its name and mark. */
export function chipLabel(a: Account, all: readonly Account[]): string {
    return isApiKey(a) ? keyLabel(a) : accountLabel(a, all);
}

/** Whether `a` can be offered in the chip menu of a `providerId` agent: its provider's signed-in plans, and, for Claude,
 *  the Anthropic keys that have not been found invalid. A key saved without a check (`unknown`) is offered. */
function offered(providerId: string, a: Account, sameProvider: (a: Account) => boolean): boolean {
    if (resolveProviderAlias(providerId) === "claude" && isKeyAccount(a)) return a.status === "valid" || a.status === "unknown";
    return sameProvider(a) && a.status === "valid";
}

/** The account an agent is on: its Anthropic key link when it has one (what pays), else its provider's. */
export function currentAccountId(links: Array<{ provider: string; account_id: string }>, providerId: string): string | undefined {
    if (resolveProviderAlias(providerId) === "claude") {
        const keys = links.filter((l) => l.provider.toLowerCase() === "anthropic");
        if (keys.length > 0) return keys[keys.length - 1].account_id;
    }
    return lastLinkedAccountId(links, providerId);
}

/** What the chip shows for the account the agent is on: a key's name and mark, a sign-in's address, or none. */
export function boundLabel(accounts: readonly Account[], linkedId: string | undefined): string | undefined {
    const bound = accounts.find((a) => a.id === linkedId);
    return bound && isApiKey(bound) ? keyLabel(bound) : boundAccountEmail(accounts, linkedId);
}

/** The user name a sign-in reports in place of an address, which the chip does not show. */
export function boundUser(accounts: readonly Account[], linkedId: string | undefined): string | undefined {
    const bound = accounts.find((a) => a.id === linkedId);
    if (!bound || isApiKey(bound)) return undefined;
    const reported = bound.context?.email?.trim();
    return reported && !reported.includes("@") ? reported : undefined;
}

/** The accounts the chip menu offers a providerId agent, newest first. A container agent is offered the same as a native one:
 *  its container reaches the gateway, never the key. */
export function menuChoices(accounts: readonly Account[], providerId: string): Account[] {
    const provider = resolveProviderAlias(providerId);
    return accounts
        .filter((a) => offered(providerId, a, (x) => resolveProviderAlias(x.provider) === provider))
        .sort((a, b) => b.updated_at.localeCompare(a.updated_at));
}

/** One account's row in the chip menu: a plan by its login and quota note, a key by its name and the mark. */
export function menuRow(a: Account, all: readonly Account[], current: string | undefined, quotaNote: string | undefined, click: () => void): ContextMenuItem {
    const key = isApiKey(a);
    return {
        label: key ? keyName(a) : accountLabel(a, all),
        sublabel: key ? API_MARK : quotaNote,
        type: "checkbox",
        checked: a.id === current,
        click,
    };
}
