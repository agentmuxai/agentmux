// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What opens under the Google tile (docs/specs/SPEC_CONNECTORS_ONE_TILE_PER_VENDOR_2026_12_27.md §2): a row per
// service, each with its state and one button, then a line per Google account with its technical fields under Details.

import { createEffect, createSignal, For, onCleanup, Show, untrack, type Accessor, type JSX } from "solid-js";

import { Button, openMenuAt, Pill, StatusDot } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { accountNote } from "@/app/view/accounts/account-card";
import { CliSignInSection } from "@/app/view/accounts/CliSignInSection";
import type { GoogleService } from "@/app/view/accounts/google-services";
import { GoogleKeyHelp } from "@/app/view/accounts/GoogleKeyHelp";
import { GoogleServiceConnect } from "@/app/view/accounts/GoogleServiceConnect";
import { GmailOwnConnect, GoogleServicesSection } from "@/app/view/accounts/GoogleServicesSection";
import { clientModeTag, oauthNote } from "@/app/view/accounts/oauth-account-state";
import { OAuthAccountSection } from "@/app/view/accounts/OAuthAccountSection";
import { failoverToggle } from "@/app/view/identity/account-failover";
import { buildAccountRowMenu } from "@/app/view/identity/bind-to-agent-menu";
import { AccountTechnicalFields, DeleteAccountPanel } from "@/app/view/identity/identity-accounts-tab";
import { accountLabel, type Account, type IdentityViewModel } from "@/app/view/identity/identity-model";
import { ProviderLogo } from "@/element/ProviderLogo";
import { accountState, type ConnectorEntry } from "./connector-entries";
import "./google-details.scss";
import { GOOGLE_ROWS, isGeminiAccount, serviceInfo, serviceOn, type GoogleRow } from "./google-tile";

interface GoogleDetailsProps {
    entry: Accessor<ConnectorEntry>;
    model: IdentityViewModel;
    openRows: Accessor<ReadonlySet<GoogleRow>>;
    openRow: (row: GoogleRow) => void;
    toggleRow: (row: GoogleRow) => void;
}

const chevron = (open: boolean) => (
    <i class={`fa-solid ${open ? "fa-chevron-down" : "fa-chevron-right"} google-chevron`} aria-hidden="true" />
);

/** One account on a line: who, its state, Details, Edit, Delete. */
function AccountLine(props: { account: Account; all: Account[]; model: IdentityViewModel }): JSX.Element {
    const a = () => props.account;
    const state = () => accountState(a());
    const who = () => accountLabel(a(), props.all);
    const open = () => props.model.selectedAccountAtom()?.id === a().id;
    const attention = () => state().tone === "warn" || state().tone === "error";
    const asked = () => props.model.pendingDeleteAtom()?.id === a().id;
    const openMenu = (e: MouseEvent) => {
        e.preventDefault();
        e.stopPropagation();
        openMenuAt(
            buildAccountRowMenu(a(), () => props.model.requestDelete(a()), failoverToggle(a())),
            e
        );
    };
    return (
        <div
            class="google-account"
            classList={{ "is-attention": a().status === "invalid" || !!oauthNote(a().id)?.blocked }}
        >
            <div class="google-account-line" onContextMenu={openMenu}>
                <span class="google-account-who">
                    <ProviderLogo provider="google" size={16} />
                    <span class="google-account-name">{who()}</span>
                </span>
                <StatusDot tone={state().tone} label={state().word} />
                {/* What stopped it or what was left out; else the state, when it is not simply connected. */}
                <Show
                    when={accountNote(a())}
                    fallback={
                        <Show when={state().tone !== "ok"}>
                            <span class="google-account-state">{state().word}</span>
                        </Show>
                    }
                >
                    {(note) => <span class="google-account-note">{note()}</span>}
                </Show>
                <Show when={clientModeTag(a())}>{(tag) => <Pill>{tag()}</Pill>}</Show>
                <Button
                    variant="link"
                    class="google-account-details-toggle"
                    aria-expanded={open()}
                    onClick={() => props.model.setSelectedAccount(open() ? null : a())}
                >
                    {chevron(open())}
                    {t("connectors.google.details")}
                </Button>
                <span class="google-account-actions">
                    <Button density="compact" onClick={() => props.model.openEditForm(a())}>
                        {t("accountsTab.action.edit")}
                    </Button>
                    <Button density="compact" tone="danger" onClick={() => props.model.requestDelete(a())}>
                        {t("accountsTab.action.delete")}
                    </Button>
                </span>
            </div>
            <Show when={asked() && props.model.pendingDeleteAtom()} keyed>
                {(pending) => <DeleteAccountPanel model={props.model} account={pending as Account} />}
            </Show>
            {/* A sign-in that needs attention is offered without opening Details. */}
            <Show when={open() || attention()}>
                <div
                    class="identity-account-panel google-account-details"
                    role="region"
                    aria-label={t("connectors.google.detailsFor", { who: who() })}
                >
                    <OAuthAccountSection account={a()} services={false} />
                    <CliSignInSection account={a()} />
                    <Show when={open()}>
                        <AccountTechnicalFields model={props.model} account={a()} />
                    </Show>
                </div>
            </Show>
        </div>
    );
}

/** Account lines, keyed by id: a refresh of the list must not remount a line with a sign-in running in it. */
function AccountLines(props: { accounts: Accessor<Account[]>; model: IdentityViewModel }): JSX.Element {
    const ids = () => props.accounts().map((a) => a.id);
    return (
        <For each={ids()}>
            {(id) => {
                let last = untrack(props.accounts).find((a) => a.id === id)!;
                const account = () => (last = props.accounts().find((a) => a.id === id) ?? last);
                return <AccountLine account={account()} all={props.accounts()} model={props.model} />;
            }}
        </For>
    );
}

const rowName = (row: GoogleRow) =>
    row === "gemini" ? "Gemini" : row === "vertex" ? "Vertex AI" : serviceInfo(row).label;

const ROW_ICONS = { gmail: "fa-envelope", calendar: "fa-calendar", drive: "fa-folder", vertex: "fa-cloud" };

const rowIcon = (row: GoogleRow) =>
    row === "gemini" ? (
        <ProviderLogo provider="gemini" size={16} />
    ) : (
        <i class={`fa-solid ${ROW_ICONS[row]}`} aria-hidden="true" />
    );

/** The words on a row's button and its name for a screen reader, by what pressing it does. */
function rowAction(row: GoogleRow, turnOn: boolean): { text: string; name: string } {
    const service = rowName(row);
    if (row === "vertex")
        return { text: t("connectors.google.setUp"), name: t("connectors.google.setUpName", { service }) };
    if (turnOn) return { text: t("connectors.google.turnOn"), name: t("connectors.google.turnOnName", { service }) };
    return { text: t("connectors.google.manage"), name: t("connectors.google.manageName", { service }) };
}

/** A service inside its open row: for each Google account, its state, the agents' access and what they did. */
function ServiceBody(props: {
    service: GoogleService;
    signIns: Accessor<Account[]>;
    all: Account[];
    /** The number of the person's press of Turn on for this service, 0 for none: opening the row is not a press. */
    start: number;
    onClose: () => void;
}): JSX.Element {
    const ids = () => props.signIns().map((a) => a.id);
    return (
        <Show
            when={ids().length > 0}
            fallback={
                // Keyed: another press opens a fresh panel, which starts again.
                <Show when={`${props.start}`} keyed>
                    <GoogleServiceConnect
                        info={serviceInfo(props.service)}
                        autoStart={props.start > 0}
                        onClose={props.onClose}
                    />
                </Show>
            }
        >
            {/* Above the sign-ins: their access lists and activity would bury it. */}
            <Show when={props.service === "gmail"}>
                <GmailOwnConnect accounts={props.signIns()} />
            </Show>
            <For each={ids()}>
                {(id) => {
                    let last = untrack(props.signIns).find((a) => a.id === id)!;
                    const account = () => (last = props.signIns().find((a) => a.id === id) ?? last);
                    return (
                        <>
                            <Show when={ids().length > 1}>
                                <div class="google-row-account">{accountLabel(account(), props.all)}</div>
                            </Show>
                            <GoogleServicesSection
                                account={account()}
                                service={props.service}
                                start={ids().length === 1 ? props.start : 0}
                            />
                        </>
                    );
                }}
            </For>
        </Show>
    );
}

/** One service on a line, with its state and one button; the line opens for the rest. */
function ServiceLine(props: {
    row: GoogleRow;
    open: boolean;
    state: string;
    /** The button turns the service on; else it opens the row. */
    turnOn: boolean;
    onToggle: () => void;
    onPress: () => void;
    children: JSX.Element;
}): JSX.Element {
    const action = () => rowAction(props.row, props.turnOn);
    return (
        <div class="google-row" data-google-row={props.row}>
            <div class="google-row-line">
                <Button
                    variant="row"
                    class="google-row-head"
                    aria-expanded={props.open}
                    onClick={() => props.onToggle()}
                >
                    {chevron(props.open)}
                    <span class="google-row-icon">{rowIcon(props.row)}</span>
                    <span class="google-row-text">
                        <span class="google-row-name">{rowName(props.row)}</span>
                        <span class="google-row-state">{props.state}</span>
                    </span>
                </Button>
                <Button
                    density="compact"
                    class="google-row-action"
                    tone={props.turnOn ? "accent" : "neutral"}
                    aria-label={action().name}
                    onClick={() => props.onPress()}
                >
                    {action().text}
                </Button>
            </div>
            <Show when={props.open}>
                <div class="google-row-body">{props.children}</div>
            </Show>
        </div>
    );
}

/** The delete question goes with its line: an account that is gone, or the tile closing, answers it with nothing deleted. */
function answerDeleteWithItsLine(model: IdentityViewModel, accounts: Accessor<Account[]>): void {
    createEffect(() => {
        const pending = model.pendingDeleteAtom();
        if (pending && !model.accountsAtom().some((a) => a.id === pending.id)) model.cancelDelete();
    });
    onCleanup(() => {
        const pending = untrack(model.pendingDeleteAtom);
        if (pending && untrack(accounts).some((a) => a.id === pending.id)) model.cancelDelete();
    });
}

export function GoogleDetails(props: GoogleDetailsProps): JSX.Element {
    const accounts = () => props.entry().accounts;
    const signIns = () => accounts().filter((a) => !isGeminiAccount(a));
    const gemini = () => accounts().filter(isGeminiAccount);
    const who = (list: Account[]) => list.map((a) => accountLabel(a, accounts())).join(", ");

    answerDeleteWithItsLine(props.model, accounts);
    // An account asked about or selected from the Gemini row opens that row, so its line is there.
    createEffect(() => {
        const selected = props.model.selectedAccountAtom();
        if (selected && isGeminiAccount(selected)) props.openRow("gemini");
    });

    // The latest press of Turn on that goes straight to Google: with no account yet, or one to turn it on for.
    const [pressed, setPressed] = createSignal<{ service: GoogleService; press: number } | null>(null);
    let presses = 0;
    const startOf = (row: GoogleRow) => (pressed()?.service === row ? pressed()!.press : 0);
    const on = (service: GoogleService) => signIns().filter((a) => serviceOn(a, service));
    const stateText = (row: GoogleRow) => {
        if (row === "vertex") return t("connectors.google.billed");
        if (row === "gemini")
            return gemini().length > 0
                ? t("connectors.google.signedIn", { who: who(gemini()) })
                : t("connectors.google.notSignedIn");
        return on(row).length > 0 ? t("connectors.google.onFor", { who: who(on(row)) }) : t("connectors.google.off");
    };
    const turnsOn = (row: GoogleRow) => row !== "gemini" && row !== "vertex" && on(row).length === 0;
    const press = (row: GoogleRow) => {
        // Set up and Manage open the row.
        if (!turnsOn(row)) return props.toggleRow(row);
        // Several accounts: the open row is where the account is picked.
        if (signIns().length <= 1) setPressed({ service: row as GoogleService, press: ++presses });
        props.openRow(row);
    };
    // Opening, closing or cancelling a row forgets the press: it must not start again by itself.
    const toggle = (row: GoogleRow) => {
        setPressed(null);
        props.toggleRow(row);
    };

    // One element: `.connector-details` is a grid, and gives each of its children a column of its own.
    return (
        <div class="google-details">
            <div class="identity-detail-section">{t("connectors.google.services")}</div>
            <div class="google-rows">
                <For each={[...GOOGLE_ROWS]}>
                    {(row) => (
                        <ServiceLine
                            row={row}
                            open={props.openRows().has(row)}
                            state={stateText(row)}
                            turnOn={turnsOn(row)}
                            onToggle={() => toggle(row)}
                            onPress={() => press(row)}
                        >
                            <Show when={row === "gemini"}>
                                <AccountLines accounts={gemini} model={props.model} />
                                <div class="identity-detail-hint">{t("connectors.google.antigravityHow")}</div>
                                <GoogleKeyHelp service="gemini" />
                            </Show>
                            <Show when={row === "vertex"}>
                                <GoogleKeyHelp service="vertex" />
                            </Show>
                            <Show when={row !== "gemini" && row !== "vertex"}>
                                <ServiceBody
                                    service={row as GoogleService}
                                    signIns={signIns}
                                    all={accounts()}
                                    start={startOf(row)}
                                    onClose={() => toggle(row)}
                                />
                            </Show>
                        </ServiceLine>
                    )}
                </For>
            </div>
            <Show when={signIns().length > 0}>
                <div class="identity-detail-section">{t("connectors.google.accounts")}</div>
                <div class="google-accounts connector-accounts">
                    <AccountLines accounts={signIns} model={props.model} />
                </div>
            </Show>
        </div>
    );
}
