// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// An Anthropic API key as an account of a Claude agent's chip menu
// (docs/specs/SPEC_AGENT_PANE_API_KEY_ACCOUNT_SWITCH_2026_11_16.md). A key is stored under provider
// `anthropic`, not `claude`, so the provider match the menu uses for plans does not see it; these
// helpers are the one place that says what a key is, what it is called and where it is offered.

import { accountAddress, accountLabel, boundAccountEmail, type Account } from "@/app/view/identity/identity-model";
import type { BoundName } from "../components/typed-address";
import { resolveProviderAlias } from "../providers";
import { lastLinkedAccountId } from "../providers/provider-id-aliases";

/** The mark a key account carries wherever it is named, so it cannot be mistaken for a plan. */
export const API_MARK = "API";

/** An Anthropic API key: provider `anthropic`, kind `api_key`. */
export function isKeyAccount(a: { provider?: string; kind?: string } | null | undefined): boolean {
    return !!a && a.kind === "api_key" && a.provider === "anthropic";
}

/** The name the person gave the key: its display name, else its account name. */
function keyName(a: Pick<Account, "name" | "display_name">): string {
    return a.display_name?.trim() || a.name;
}

/** What the chip and its notices call a key: its address and the mark of what pays, or its name while it has none. */
function keyLabel(a: Pick<Account, "name" | "display_name" | "context">): string {
    return `${accountAddress(a)?.email ?? keyName(a)} · ${API_MARK}`;
}

/** What a plan or a key is called in the chip: a plan by its login, a key by its name and mark. */
export function chipLabel(a: Account, all: readonly Account[]): string {
    return isKeyAccount(a) ? keyLabel(a) : accountLabel(a, all);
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

/** The address the chip shows for the account the agent is on, a key's with its mark; none when it has none. */
export function boundLabel(accounts: readonly Account[], linkedId: string | undefined): string | undefined {
    const bound = accounts.find((a) => a.id === linkedId);
    if (!bound || !isKeyAccount(bound)) return boundAccountEmail(accounts, linkedId);
    return accountAddress(bound) ? keyLabel(bound) : undefined;
}

/** The name of the account the agent is on that its chip does not show: a key's, or a reported user name. */
export function boundName(accounts: readonly Account[], linkedId: string | undefined): BoundName | undefined {
    const bound = accounts.find((a) => a.id === linkedId);
    if (!bound) return undefined;
    if (isKeyAccount(bound)) return { key: true, name: keyName(bound) };
    const reported = bound.context?.email?.trim();
    return reported && !reported.includes("@") ? { key: false, name: reported } : undefined;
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
    const key = isKeyAccount(a);
    return {
        label: key ? (accountAddress(a)?.email ?? keyName(a)) : accountLabel(a, all),
        // A key shown by its address keeps its name beside the mark: two keys can carry one address.
        sublabel: key ? (accountAddress(a) ? `${keyName(a)} · ${API_MARK}` : API_MARK) : quotaNote,
        type: "checkbox",
        checked: a.id === current,
        click,
    };
}
