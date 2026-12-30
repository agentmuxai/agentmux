// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The cards under a connected connector in Connectors' list: one per stored account
// (docs/specs/SPEC_CONNECTORS_CARDS_2026_10_13.md §3.5, SPEC_CONNECTORS_ONE_LIST_2026_11_19.md §4.5). An OAuth account's
// card also shows its client, a partial grant, and Reconnect
// (docs/specs/SPEC_GOOGLE_CONNECTORS_GMAIL_CALENDAR_DRIVE_2026_10_14.md §7).

import { createEffect, createMemo, createSignal, on, onCleanup, Show, type Accessor, type JSX } from "solid-js";

import { Button, Card, Pill, type StatusTone } from "@/app/element/ui";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import type { AgentDefinition } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { agentsUsingAccount, linksRevision } from "@/app/view/identity/account-agents";
import {
    accountLabel,
    parseAgentAccounts,
    PROVIDER_LABELS,
    type Account,
    type AccountKind,
    type AccountStatus,
} from "@/app/view/identity/identity-model";
import { ProviderLogo } from "@/element/ProviderLogo";
import { SERVICE_CATALOG } from "./accounts-catalog";
import { canReconnect, clientModeTag, oauthNote, partlyGrantedLine } from "./oauth-account-state";
import { githubKindShort } from "./github-account-copy";
import { brandForProvider } from "./provider-brand";
import { t } from "@/app/i18n/i18n";

const STATUS: Record<AccountStatus, { tone: StatusTone; label: string }> = {
    valid: { tone: "ok", get label() { return t("accountCard.status.valid"); } },
    expired: { tone: "warn", get label() { return t("vault.status.expired"); } },
    invalid: { tone: "error", get label() { return t("accountCard.status.invalid"); } },
    checking: { tone: "busy", get label() { return t("connectors.state.checking"); } },
    unknown: { tone: "idle", get label() { return t("mcp.probe.unknown"); } },
    needs_reauth: { tone: "warn", get label() { return t("accountCard.status.needsReauth"); } },
};

const BLOCKED = {
    tone: "error",
    get label() { return t("connectors.state.blocked"); },
} as const;

/** Short forms of KIND_LABELS, for a card's footer. */
const KIND_SHORT: Record<AccountKind, string> = {
    oauth: "OAuth",
    get api_key() { return t("accountCard.kind.apiKey"); },
    get pat() { return t("accountForm.kind.token"); },
    get role() { return t("accountCard.kind.iamRole"); },
    get env_ref() { return t("accountsTab.field.envVar"); },
};

export function accountStatus(status: AccountStatus): { tone: StatusTone; label: string } {
    return STATUS[status] ?? STATUS.unknown;
}

/**
 * What an account's card says about it: an OAuth login that works is
 * `Connected`, and a sign-in its organization blocked overrides the stored
 * status (spec SPEC_GOOGLE_CONNECTORS_GMAIL_CALENDAR_DRIVE_2026_10_14.md §7).
 */
export function cardStatus(a: Pick<Account, "id" | "kind" | "status">): { tone: StatusTone; label: string } {
    if (oauthNote(a.id)?.blocked) return BLOCKED;
    if (a.status === "valid" && a.kind === "oauth") return { tone: "ok", label: t("connectors.state.connected") };
    return accountStatus(a.status);
}

/** The one line under an account's name: what stopped it, or what the consent screen left out. */
export function accountNote(a: Pick<Account, "id" | "status">): string | null | undefined {
    const n = oauthNote(a.id);
    if (n?.blocked) return BLOCKED.label;
    // Refused: the state says so, and what an earlier consent left out must not stand in its place.
    if (a.status === "invalid") return null;
    if (a.status === "needs_reauth") return STATUS.needs_reauth.label;
    return partlyGrantedLine(n?.missingScopes ?? []);
}

/** In the gallery's provider order, then by label. */
export function sortAccounts(accounts: readonly Account[]): Account[] {
    const rank = new Map(SERVICE_CATALOG.map((t, i) => [t.id as string, i]));
    const rankOf = (a: Account) => rank.get(brandForProvider(a.provider)) ?? rank.size;
    return [...accounts].sort(
        (a, b) => rankOf(a) - rankOf(b) || accountLabel(a, accounts).localeCompare(accountLabel(b, accounts)),
    );
}

/** What a card's title and subtitle say, for the filter. `all`: the label of two accounts sharing an email (`email (Organisation)`) needs the others. */
export function accountSearchText(a: Account, all?: readonly Account[]): string[] {
    return [accountLabel(a, all), a.display_name ?? "", PROVIDER_LABELS[brandForProvider(a.provider)] ?? a.provider];
}

/**
 * How many agents use each account, by the rule the open panel names them with
 * (`agentsUsingAccount`): the link rows are fetched once for every card and
 * refreshed when accounts or their bindings change.
 */
export function useAccountUseCounts(agents: Accessor<AgentDefinition[]>): Accessor<Map<string, number>> {
    const [links, setLinks] = createSignal<{ agent_id: string; account_id: string; provider: string }[]>([]);
    let seq = 0;
    const load = () => {
        const mine = ++seq;
        RpcApi.ListAllAgentIdentitiesCommand(TabRpcClient)
            .then((rows) => {
                if (mine === seq) setLinks(rows.map((l) => ({ agent_id: l.agent_id, account_id: l.account_id, provider: l.provider })));
            })
            .catch(() => {});
    };
    load();
    onCleanup(onMuxEvent(WpsEvent.IdentityAccountsChanged, () => load()));
    // An unbind announces itself per agent only, so it asks for a reload here.
    createEffect(on(linksRevision, () => load(), { defer: true }));
    // Every card reads this: one pass per change, not one per card.
    return createMemo(() => {
        const accounts = new Set(links().map((l) => l.account_id));
        for (const agent of agents()) {
            for (const id of Object.values(parseAgentAccounts(agent))) {
                if (id) accounts.add(id);
            }
        }
        return new Map([...accounts].map((id) => [id, agentsUsingAccount(id, agents(), links()).length]));
    });
}

export function AccountCard(props: {
    account: Account;
    /** Every account, so two with one email (a personal and a Team sign-in) show `email (Organisation)`. */
    all?: readonly Account[];
    usedBy: number;
    selected: boolean;
    onSelect: () => void;
    onContextMenu: (e: MouseEvent) => void;
    /** Re-run the account's sign-in; shown when `canReconnect`. */
    onReconnect?: () => void;
}): JSX.Element {
    const a = () => props.account;
    const brand = () => PROVIDER_LABELS[brandForProvider(a().provider)] ?? a().provider;
    const status = () => cardStatus(a());
    // The title is the login email; a display name that only repeats it
    // (srv sets it to the email) gives way to the brand.
    const subtitle = () => {
        const shown = a().display_name;
        return shown && shown !== accountLabel(a()) ? shown : brand();
    };
    const meta = () => {
        const out: JSX.Element[] = [<span>{githubKindShort(a()) ?? KIND_SHORT[a().kind] ?? a().kind}</span>];
        const tag = clientModeTag(a());
        if (tag) out.push(<Pill class="account-card-tag">{tag}</Pill>);
        if (props.usedBy > 0) out.push(<span>{t("accountCard.usedBy", { count: props.usedBy })}</span>);
        return out;
    };
    const note = () => accountNote(a());
    return (
        <Card
            id={`identity-account-row-${a().id}`}
            class="account-card"
            aria-label={`${accountLabel(a(), props.all)}, ${brand()}, ${status().label}`}
            aria-controls={`identity-account-panel-${a().id}`}
            title={accountLabel(a(), props.all)}
            subtitle={
                <Show when={note()} fallback={subtitle()}>
                    {(text) => <span class="account-card-note">{text()}</span>}
                </Show>
            }
            tooltip={a().name}
            icon={<ProviderLogo provider={a().provider} size={18} />}
            status={status()}
            attention={a().status === "invalid" || !!oauthNote(a().id)?.blocked}
            meta={meta()}
            actions={
                props.onReconnect && canReconnect(a()) ? (
                    <Button density="compact" icon="rotate-right" onClick={() => props.onReconnect?.()}>
                        {t("accountCard.reconnect")}
                    </Button>
                ) : undefined
            }
            selected={props.selected}
            onSelect={props.onSelect}
            onContextMenu={(e) => props.onContextMenu(e)}
            data-account-id={a().id}
        />
    );
}
