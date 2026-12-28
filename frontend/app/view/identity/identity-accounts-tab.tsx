// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import { ConfirmModal } from "@/app/element/confirm-modal";
import { tip } from "@/app/element/tip";
import { Button, CloseButton, ConfirmPanel, openMenuAt, Tag } from "@/app/element/ui";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { accountStatus } from "@/app/view/accounts/account-card";
import { OAuthAccountSection } from "@/app/view/accounts/OAuthAccountSection";
import { CliSignInSection } from "@/app/view/accounts/CliSignInSection";
import { githubActsAs, githubKindLabel } from "@/app/view/accounts/github-account-copy";
import { brandForProvider, isCliOAuthProvider } from "@/app/view/accounts/provider-brand";
import { useAgentDefinitions } from "@/app/view/agent/components/AgentPicker";
import { ProviderLogo } from "@/element/ProviderLogo";
import type { AgentIdentityLink } from "@/types/rpc/AgentIdentityLink";
import { createEffect, createMemo, createSignal, For, on, Show, type Accessor, type JSX } from "solid-js";
import { agentsUsingAccount, linksRevision, type AccountAgent } from "./account-agents";
import { failoverToggle } from "./account-failover";
import { buildAccountRowMenu } from "./bind-to-agent-menu";
import { GoogleDeleteLosses } from "./delete-google-losses";
import { typedNoteText } from "@/app/view/agent/components/typed-address";
import { AccountUsageField } from "@/app/view/account-usage/account-usage";
import type { Account, IdentityViewModel } from "./identity-model";
import { keepsPastedKey } from "./pasted-key";
import { accountAddress, accountLabel, KIND_LABELS, PROVIDER_LABELS, revokeFailureText, revokesOnDelete } from "./identity-model";
import "./identity-view.scss";

// CLI providers whose config dir holds conversation history that a delete
// keeps: those crates/srv-core/src/identity/kept_data.rs keeps something for.
const PROVIDERS_WITH_KEPT_HISTORY = new Set(["claude", "codex", "gemini", "grok", "pi", "opencode", "hermes", "copilot", "agy", "dsh"]);

const STATUS_DOT: Record<string, string> = {
    valid: "status-dot status-valid",
    expired: "status-dot status-expired",
    invalid: "status-dot status-invalid",
    checking: "status-dot status-checking",
    unknown: "status-dot status-unknown",
    needs_reauth: "status-dot status-expired",
};

// ── Accounts tab ─────────────────────────────────────────────────────────────

export function AccountsTab({ model }: { model: IdentityViewModel }): JSX.Element {
    const groups = () => model.accountsByProvider();

    // Right-click an account row → Copy account ID and Delete account…
    // (SPEC_ARMORY_ACCOUNTS_DELETE_AND_INLINE_DETAIL_2026_10_04.md §3.1).
    const handleRowContextMenu = (account: Account, e: MouseEvent) => {
        e.preventDefault();
        e.stopPropagation();
        openMenuAt(
            buildAccountRowMenu(account, () => model.requestDelete(account), failoverToggle(account)),
            e
        );
    };

    // A click on the open row closes its panel; on another row, moves it.
    const toggle = (account: Account) =>
        model.setSelectedAccount(model.selectedAccountAtom()?.id === account.id ? null : account);

    return (
        <>
            <AccountDeleteNotice model={model} />
            <div class="identity-accounts-layout">
                <div class="identity-accounts-list">
                    <Show
                        when={model.accountsAtom().length > 0}
                        fallback={
                            <div class="identity-empty">
                                <p>{t("accountsTab.empty")}</p>
                                <Button tone="accent" class="identity-empty-add" onClick={() => model.openAddForm()}>
                                    {t("accountsTab.addFirst")}
                                </Button>
                            </div>
                        }
                    >
                        <For each={[...groups().entries()]}>
                            {([provider, accounts]) => (
                                <div class="identity-group">
                                    <div class="identity-group-header">{PROVIDER_LABELS[provider]}</div>
                                    <For each={accounts}>
                                        {(account) => {
                                            const expanded = () => model.selectedAccountAtom()?.id === account.id;
                                            return (
                                                <>
                                                    <AccountRow
                                                        account={account}
                                                        all={model.accountsAtom()}
                                                        expanded={expanded()}
                                                        onClick={() => toggle(account)}
                                                        onContextMenu={(e) => handleRowContextMenu(account, e)}
                                                    />
                                                    {/* The details slide open under their row
                                                        instead of in a modal (spec §3.2). Reads
                                                        the selected account so an update from
                                                        elsewhere shows in place. */}
                                                    <Show when={expanded() && model.selectedAccountAtom()} keyed>
                                                        {(selected) => (
                                                            <AccountDetailPanel model={model} account={selected} />
                                                        )}
                                                    </Show>
                                                </>
                                            );
                                        }}
                                    </For>
                                </div>
                            )}
                        </For>
                    </Show>
                </div>
            </div>

            <Show when={model.pendingDeleteAtom()} keyed>
                {(account) => <DeleteAccountConfirm model={model} account={account} />}
            </Show>
        </>
    );
}

/** The transient notice a delete leaves (what was cleaned up, or why it failed). */
export function AccountDeleteNotice({ model }: { model: IdentityViewModel }): JSX.Element {
    return (
        <>
            {/* Delete-time notice (layer 4 —
                SPEC_ACCOUNT_DELETE_DEAUTH_LAYERS_2_4_2026_07_14.md §4, plus the
                cleanup outcome and delete errors). Transient, dismissable.
                Honest wording: running processes keep their tokens until
                restarted — we disclose, not revoke. */}
            <Show when={model.deleteNoticeAtom()}>
                {(notice) => (
                    <div class="identity-delete-notice" role="status" aria-live="polite">
                        <span class="identity-delete-notice-icon" aria-hidden="true">
                            ⚠
                        </span>
                        <span class="identity-delete-notice-text">{notice()}</span>
                        <CloseButton
                            size="sm"
                            label={t("accountsTab.dismiss")}
                            onClick={() => model.dismissDeleteNotice()}
                        />
                    </div>
                )}
            </Show>
            {/* Signing out at the provider failed and the account was kept
                (SPEC_GOOGLE_CONNECTORS_GMAIL_CALENDAR_DRIVE_2026_10_14.md §7
                "Disconnect"): the grant would otherwise live on there. */}
            <Show when={model.revokeFailureAtom()}>
                {(failure) => {
                    const [busy, setBusy] = createSignal<"retry" | "remove" | null>(null);
                    const run = async (which: "retry" | "remove") => {
                        setBusy(which);
                        try {
                            await (which === "retry" ? model.retryRevoke() : model.removeWithoutRevoke());
                        } finally {
                            setBusy(null);
                        }
                    };
                    return (
                        <div class="identity-delete-notice" role="alert">
                            <span class="identity-delete-notice-icon" aria-hidden="true">
                                ⚠
                            </span>
                            <span class="identity-delete-notice-text">{revokeFailureText(failure())}</span>
                            <Button
                                density="compact"
                                busy={busy() === "retry"}
                                disabled={!!busy()}
                                onClick={() => run("retry")}
                            >
                                {t("accountsTab.tryAgain")}
                            </Button>
                            <Button
                                density="compact"
                                tone="danger"
                                busy={busy() === "remove"}
                                disabled={!!busy()}
                                onClick={() => run("remove")}
                            >
                                {t("accountsTab.removeAnyway")}
                            </Button>
                            <CloseButton
                                size="sm"
                                label={t("accountsTab.dismiss")}
                                onClick={() => model.dismissRevokeFailure()}
                            />
                        </div>
                    );
                }}
            </Show>
        </>
    );
}

function AccountRow(props: {
    account: Account;
    /** Every account, so two with one email (a personal and a Team sign-in) show `email (Organisation)`. */
    all?: readonly Account[];
    expanded: boolean;
    onClick: () => void;
    onContextMenu?: (e: MouseEvent) => void;
}): JSX.Element {
    const a = props.account;
    return (
        <div
            id={`identity-account-row-${a.id}`}
            class={`identity-account-row${props.expanded ? " selected" : ""}`}
            role="button"
            tabIndex={0}
            aria-expanded={props.expanded}
            aria-controls={`identity-account-panel-${a.id}`}
            onClick={props.onClick}
            onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    props.onClick();
                } else if (e.key === "Escape" && props.expanded) {
                    // Focus stays on the row after a click, so Esc must close
                    // the panel from here too, not only from inside it.
                    e.preventDefault();
                    e.stopPropagation();
                    props.onClick();
                }
            }}
            onContextMenu={(e) => props.onContextMenu?.(e)}
        >
            <span class="identity-row-chevron" aria-hidden="true">
                {props.expanded ? "▾" : "▸"}
            </span>
            <span class={`identity-provider-badge provider-${a.provider}`}>
                <ProviderLogo provider={a.provider} size={16} />
            </span>
            {/* The login email is the row's label (spec §3): it is what tells
                two accounts on one provider apart. The generic name
                (`claude-oauth`) stays in the tooltip, and a user-set display
                name still shows beside it. */}
            <span class="identity-account-name" {...tip(a.name)}>
                {accountLabel(a, props.all)}
            </span>
            <div class="identity-row-meta">
                <Show when={a.display_name}>
                    <span class="identity-display-name">{a.display_name}</span>
                </Show>
            </div>
            <span class={STATUS_DOT[a.status] ?? STATUS_DOT["unknown"]} {...tip(a.status, { label: true })} />
        </div>
    );
}

/**
 * The agents that use `account`: its link rows (db_agent_identity_links, what
 * the launch flow writes and what the backend's affected-agents disclosure
 * reads) plus the legacy `agent.accounts` index for agents that predate
 * direct links (#2161). Best-effort: a failed link lookup leaves the legacy
 * part, and the post-delete disclosure (backend-sourced) stays accurate.
 */
function useAccountAgents(account: Account): Accessor<AccountAgent[]> {
    const [agents] = useAgentDefinitions();
    const [links, setLinks] = createSignal<AgentIdentityLink[]>([]);
    let seq = 0;
    createEffect(
        on(linksRevision, () => {
            const mine = ++seq;
            RpcApi.ListAllAgentIdentitiesCommand(TabRpcClient)
                .then((rows) => {
                    if (mine === seq) setLinks(rows);
                })
                .catch(() => {});
        })
    );
    return () => agentsUsingAccount(account.id, agents(), links());
}

// ── Account detail panel (opens under its row) ───────────────────────────────

interface PanelState {
    model: IdentityViewModel;
    account: Account;
    usedBy: Accessor<AccountAgent[]>;
    panel: HTMLDivElement | undefined;
}

function createPanelState(props: { model: IdentityViewModel; account: Account }): PanelState {
    return {
        model: props.model,
        get account() {
            return props.account;
        },
        usedBy: useAccountAgents(props.account),
        panel: undefined,
    };
}

/** Bring the whole panel into view without jumping its row to the top.
 *  Not scrollIntoView: it also scrolls every scrollable ancestor (see
 *  REPORT_LAN_UNDISCOVERABLE_AND_PAGE_SHIFT_2026_10_04.md §3). */
function scrollIntoViewOnOpen(s: PanelState) {
    const { account } = s;
    createEffect(
        on(
            () => account.id,
            () =>
                requestAnimationFrame(() => {
                    const scroller = findScrollParent(s.panel);
                    const row = document.getElementById(`identity-account-row-${account.id}`);
                    if (!s.panel || !scroller || !row) return;
                    const p = s.panel.getBoundingClientRect();
                    const sc = scroller.getBoundingClientRect();
                    if (p.bottom <= sc.bottom) return;
                    // Scroll so the panel's bottom shows, but never past the
                    // row's top. Rects are zoomed viewport px; scrollTop is
                    // the scroller's own px.
                    const zoom = scroller.offsetHeight > 0 ? sc.height / scroller.offsetHeight : 1;
                    const delta = Math.min(p.bottom - sc.bottom, row.getBoundingClientRect().top - sc.top);
                    if (delta > 0) scroller.scrollTop += delta / zoom;
                })
        )
    );
}

export function AccountDetailPanel(props: { model: IdentityViewModel; account: Account }): JSX.Element {
    const s = createPanelState(props);
    scrollIntoViewOnOpen(s);
    // A mounted panel is one account's: its id and creation time don't change. The rest is read from `props`, live.
    const { id, created_at } = props.account;

    return (
        <div
            ref={(el) => (s.panel = el)}
            id={`identity-account-panel-${id}`}
            class="identity-account-panel"
            role="region"
            aria-labelledby={`identity-account-row-${id}`}
            onKeyDown={(e) => {
                if (e.key === "Escape") {
                    e.stopPropagation();
                    props.model.setSelectedAccount(null);
                    document.getElementById(`identity-account-row-${id}`)?.focus();
                }
            }}
        >
            <PanelMeta s={s} />
            <ProviderFields s={s} />
            <SecretFields s={s} />
            <ContextFields s={s} />
            <OAuthAccountSection account={props.account} />
            <CliSignInSection account={props.account} />
            <AccountUsageField accountId={id} />
            <UsedBy s={s} />
            <DetailField label={t("accountsTab.field.created")} value={new Date(created_at).toLocaleString()} />
            <PanelActions s={s} />
        </div>
    );
}

/** An account's technical fields, for a line that folds them under Details (the Google tile). */
export function AccountTechnicalFields(props: { model: IdentityViewModel; account: Account }): JSX.Element {
    const s = createPanelState(props);
    return (
        <>
            <PanelMeta s={s} />
            <ProviderFields s={s} />
            <SecretFields s={s} />
            <ContextFields s={s} />
            <AccountUsageField accountId={props.account.id} />
            <UsedBy s={s} />
            <DetailField label={t("accountsTab.field.created")} value={new Date(props.account.created_at).toLocaleString()} />
        </>
    );
}

function PanelMeta({ s }: { s: PanelState }) {
    const account = () => s.account;
    return (
        <div class="identity-detail-meta-row">
            <span class="identity-detail-meta-label">
                <Show when={account().display_name}>
                    <span class="identity-detail-subname">{account().display_name}</span>
                </Show>
            </span>
            <span
                class={`${STATUS_DOT[account().status] ?? STATUS_DOT["unknown"]} detail-status`}
                {...tip(account().status, { label: true })}
            />
            <span class="identity-detail-status-text" data-status={account().status}>
                {accountStatus(account().status).label}
            </span>
        </div>
    );
}

function ProviderFields({ s }: { s: PanelState }) {
    const account = () => s.account;
    return (
        <>
            {/* Resolve the label via the brand so CLI-OAuth accounts surface "via <CLI>" —
                except Claude, whose underlying CLI tool ("Claude Code") is an
                implementation detail this surface deliberately doesn't expose;
                "Anthropic" (the actual account/brand) is shown alone instead. */}
            <DetailField
                label={t("accountsTab.field.provider")}
                value={
                    isCliOAuthProvider(account().provider) && brandForProvider(account().provider) !== "anthropic"
                        ? t("accountsTab.providerViaCli", {
                              provider: PROVIDER_LABELS[brandForProvider(account().provider)] ?? account().provider,
                              cli: String(account().provider) === "agy" ? "Antigravity" : account().provider,
                          })
                        : (PROVIDER_LABELS[brandForProvider(account().provider)] ?? account().provider)
                }
            />
            <DetailField label={t("accountsTab.field.kind")} value={githubKindLabel(account()) ?? KIND_LABELS[account().kind]} />
            <Show when={githubActsAs(account())}>{(line) => <div class="identity-detail-hint">{line()}</div>}</Show>
        </>
    );
}

function SecretFields({ s }: { s: PanelState }) {
    const account = () => s.account;
    return (
        <>
            <div class="identity-detail-section">{t("accountsTab.section.secret")}</div>
            {/* `?.` guards throughout: an account whose secret_ref shape the
                frontend doesn't know yet must degrade to "unknown", not crash
                the pane (live repro 2026-07-14: OAuth accounts crashed here
                before `oauth_config_dir` was mapped). */}
            <DetailField label={t("accountsTab.field.backend")} value={account().secret_ref?.backend ?? t("accountsTab.unknown")} />
            <Show when={account().secret_ref?.env_var}>
                <DetailField label={t("accountsTab.field.envVar")} value={account().secret_ref?.env_var ?? ""} />
            </Show>
            <Show when={account().secret_ref?.sm_path}>
                <DetailField
                    label={t("accountsTab.field.secretsManager")}
                    value={`${account().secret_ref?.sm_path ?? ""}${account().secret_ref?.sm_json_path ? ` → ${account().secret_ref.sm_json_path}` : ""}`}
                />
            </Show>
            <Show when={account().secret_ref?.backend === "plaintext_dev"}>
                <DetailField label={t("accountsTab.field.value")} value="••••••••••••" />
            </Show>
            <Show when={keepsPastedKey(account())}>
                <DetailField
                    label={t("accountsTab.field.storedIn")}
                    value={account().secret_ref?.backend === "vault" ? t("accountsTab.vault") : t("accountsTab.osKeychain")}
                />
                <DetailField label={t("accountsTab.field.key")} value={account().context.masked_tail ?? "••••••••"} />
            </Show>
            <Show when={account().secret_ref?.backend === "oauth_config_dir"}>
                <DetailField label={t("accountsTab.field.storedIn")} value={t("accountsTab.cliConfigDir")} />
                <Show when={account().secret_ref?.dir}>
                    <DetailField label={t("accountsTab.field.configDir")} value={account().secret_ref?.dir ?? ""} />
                </Show>
            </Show>
        </>
    );
}

/** An address somebody typed for the account, said to be that: the status beside it vouches for the key, not for this. */
function TypedAddressField({ s }: { s: PanelState }) {
    const typed = () => {
        const address = accountAddress(s.account);
        return address?.typed ? address : undefined;
    };
    return (
        <Show when={typed()}>
            <DetailField label={t("composerStrip.addressLabel")} value={typed()!.email} />
            <span class="identity-detail-empty">{typedNoteText(typed()!.by)}</span>
        </Show>
    );
}

function ContextFields({ s }: { s: PanelState }) {
    const account = () => s.account;
    return (
        <>
            <TypedAddressField s={s} />
            <Show when={account().context.github_username}>
                <div class="identity-detail-section">{PROVIDER_LABELS.github}</div>
                <DetailField label={t("accountsTab.field.username")} value={account().context.github_username!} />
                <Show when={(account().context.github_scopes ?? []).length > 0}>
                    <DetailField label={t("accountsTab.field.scopes")} value={account().context.github_scopes!.join(", ")} />
                </Show>
            </Show>
            <Show when={account().context.aws_profile || account().context.aws_role_arn}>
                <div class="identity-detail-section">{PROVIDER_LABELS.aws}</div>
                <Show when={account().context.aws_profile}>
                    <DetailField label={t("accountsTab.field.profile")} value={account().context.aws_profile!} />
                </Show>
                <Show when={account().context.aws_role_arn}>
                    <DetailField label={t("accountsTab.field.roleArn")} value={account().context.aws_role_arn!} />
                </Show>
                <Show when={account().context.aws_region}>
                    <DetailField label={t("accountsTab.field.region")} value={account().context.aws_region!} />
                </Show>
            </Show>
            <Show when={account().context.anthropic_model}>
                <div class="identity-detail-section">{PROVIDER_LABELS.anthropic}</div>
                <DetailField label={t("accountsTab.field.model")} value={account().context.anthropic_model!} />
            </Show>
            <Show when={account().context.description}>
                <DetailField label={t("accountsTab.field.notes")} value={account().context.description!} />
            </Show>
        </>
    );
}

function UsedBy({ s }: { s: PanelState }) {
    return (
        <>
            <div class="identity-detail-section">{t("accountsTab.usedBy.title")}</div>
            <Show when={s.usedBy().length > 0} fallback={<span class="identity-detail-empty">{t("accountsTab.usedBy.none")}</span>}>
                <ul class="identity-agent-chips" aria-label={t("accountsTab.usedBy.aria")}>
                    <For each={s.usedBy()}>
                        {(agent) => (
                            <li class="identity-agent-use">
                                <Tag>{agent.name}</Tag>
                            </li>
                        )}
                    </For>
                </ul>
            </Show>
        </>
    );
}

function PanelActions({ s }: { s: PanelState }) {
    const { model } = s;
    const account = () => s.account;
    return (
        <div class="identity-account-panel-actions">
            <Show when={account().status === "expired" && account().kind !== "oauth"}>
                <Button
                    tone="accent"
                    class="identity-btn identity-btn-primary"
                    onClick={() => model.openEditForm(account())}
                >
                    {t("accountsTab.action.reauth")}
                </Button>
            </Show>
            <Show when={account().status === "unknown" && keepsPastedKey(account())}>
                <Button
                    tone="accent"
                    class="identity-btn identity-btn-primary"
                    onClick={() => model.openEditForm(account())}
                >
                    {t("accountsTab.action.validate")}
                </Button>
            </Show>
            <Button class="identity-btn identity-btn-secondary" onClick={() => model.openEditForm(account())}>
                {t("accountsTab.action.edit")}
            </Button>
            <Button tone="danger" class="identity-btn identity-btn-danger" onClick={() => model.requestDelete(account())}>
                {t("accountsTab.action.delete")}
            </Button>
        </div>
    );
}

/**
 * The selected account's details, mounted once per account. Keyed on its id, not the object: every refresh of the
 * account list builds new objects, and a remount would end a sign-in running here (its clean-up cancels it).
 */
export function SelectedAccountDetails(props: { model: IdentityViewModel }): JSX.Element {
    return (
        <Show when={props.model.selectedAccountAtom()?.id} keyed>
            {(id) => {
                // This account as it is now. With another selected, or none, the last one seen is kept, so a panel on
                // its way out never reads a different account.
                const account = createMemo((last: Account) => {
                    const selected = props.model.selectedAccountAtom();
                    return selected?.id === id ? selected : last;
                }, props.model.selectedAccountAtom()!);
                return <AccountDetailPanel model={props.model} account={account()} />;
            }}
        </Show>
    );
}

function findScrollParent(el: HTMLElement | undefined): HTMLElement | null {
    let cur = el?.parentElement ?? null;
    while (cur) {
        const oy = getComputedStyle(cur).overflowY;
        if ((oy === "auto" || oy === "scroll") && cur.scrollHeight > cur.clientHeight) return cur;
        cur = cur.parentElement;
    }
    return null;
}

// ── Delete confirmation (spec §3.3) ──────────────────────────────────────────

/** What the delete question says about `account`: its title and what the delete does and leaves, for the modal and the panel. */
function useDeleteAccountCopy(model: IdentityViewModel, account: Account): { title: () => string; body: () => JSX.Element } {
    const usingAgents = useAccountAgents(account);
    const usedBy = () => usingAgents().map((a) => a.name);
    const backend = account.secret_ref?.backend;
    const keepsHistory = backend === "oauth_config_dir" && PROVIDERS_WITH_KEPT_HISTORY.has(account.provider);
    // srv signs a Google OAuth account out at Google before deleting it.
    const signsOut = revokesOnDelete(account) && account.provider === "google";
    const isKey =
        !revokesOnDelete(account) && (keepsPastedKey(account) || backend === "env" || backend === "secrets_manager");
    const grantStays = revokesOnDelete(account) && !signsOut;
    const providerName = PROVIDER_LABELS[brandForProvider(account.provider)] ?? account.provider;
    const editing = () => model.formOpenAtom() && model.editingAccountAtom()?.id === account.id;
    return {
        title: () => t("accountsTab.delete.title", { account: accountLabel(account, model.accountsAtom()) }),
        body: () => (
            <div class="identity-delete-confirm">
                <p>{t("accountsTab.delete.forgets")}</p>
                <Show when={usedBy().length > 0}>
                    <p>{t("accountsTab.delete.usedBy", { count: usedBy().length, agents: usedBy().join(", ") })}</p>
                </Show>
                <Show when={account.provider === "google"}>
                    <GoogleDeleteLosses accountId={account.id} />
                </Show>
                <Show when={keepsHistory}>
                    <p>{t("accountsTab.delete.historyKept")}</p>
                </Show>
                <Show when={isKey}>
                    <p>{t("accountsTab.delete.keyStillWorks", { provider: providerName })}</p>
                </Show>
                <Show when={signsOut}>
                    <p>{t("accountsTab.delete.signsOut", { provider: providerName })}</p>
                </Show>
                <Show when={grantStays}>
                    <p>{t("accountsTab.delete.grantStays", { provider: providerName })}</p>
                </Show>
                <Show when={editing()}>
                    <p>{t("accountsTab.delete.unsaved")}</p>
                </Show>
            </div>
        ),
    };
}

/** The delete question as a modal over the pane (the identity accounts tab). */
export function DeleteAccountConfirm({ model, account }: { model: IdentityViewModel; account: Account }): JSX.Element {
    const copy = useDeleteAccountCopy(model, account);
    return (
        <ConfirmModal
            open={true}
            scope="pane"
            title={copy.title()}
            confirmLabel={t("accountsTab.delete.confirm")}
            destructive
            onConfirm={() => model.confirmDelete()}
            onCancel={() => model.cancelDelete()}
        >
            {copy.body()}
        </ConfirmModal>
    );
}

/** The delete question as a panel under the account's row (Connectors): the same words and the same answers. */
export function DeleteAccountPanel({ model, account }: { model: IdentityViewModel; account: Account }): JSX.Element {
    const copy = useDeleteAccountCopy(model, account);
    return (
        <ConfirmPanel
            title={copy.title()}
            confirmLabel={t("accountsTab.delete.confirm")}
            cancelLabel={t("accountForm.cancel")}
            destructive
            onConfirm={() => model.confirmDelete()}
            onCancel={() => model.cancelDelete()}
        >
            {copy.body()}
        </ConfirmPanel>
    );
}

function DetailField(props: { label: string; value: string }): JSX.Element {
    return (
        <div class="identity-detail-field">
            <span class="identity-detail-label">{props.label}</span>
            <span class="identity-detail-value">{props.value}</span>
        </div>
    );
}
