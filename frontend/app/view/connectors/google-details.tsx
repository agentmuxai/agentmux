// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What opens under the Google tile (docs/specs/SPEC_CONNECTORS_ONE_TILE_PER_VENDOR_2026_12_27.md §2): a row per
// service, each with its state and one button, then a line per Google account with its technical fields under Details.

import { createEffect, createMemo, createResource, createSignal, For, on, onCleanup, Show, untrack, type Accessor, type JSX } from "solid-js";

import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";

import { tip } from "@/app/element/tip";
import { Button, openMenuAt, Pill, StatusDot } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { accountNote } from "@/app/view/accounts/account-card";
import { CliSignInSection } from "@/app/view/accounts/CliSignInSection";
import {
    addressHas,
    gmailIsOwnConnection,
    loadGmailEarly,
    loadGooglePanel,
    otherConnectionHas,
    scopesState,
    type GoogleService,
} from "@/app/view/accounts/google-services";
import { GoogleKeyHelp } from "@/app/view/accounts/GoogleKeyHelp";
import { GoogleServiceConnect } from "@/app/view/accounts/GoogleServiceConnect";
import { GmailOwnConnect, GoogleServicesSection, type TakePress } from "@/app/view/accounts/GoogleServicesSection";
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
    // By code points: an emoji at a display name's end stays whole.
    const letters = () => Array.from(who());
    const open = () => props.model.selectedAccountAtom()?.id === a().id;
    const attention = () => state().tone === "warn" || state().tone === "error";
    const asked = () => props.model.pendingDeleteAtom()?.id === a().id;
    // A Reconnect makes its account valid before it has heard how it went: its own run keeps it, not the account's state.
    const [signingIn, setSigningIn] = createSignal(false);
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
                    <span class="google-account-name">
                        {letters().slice(0, -3).join("")}
                        <span class="google-account-end">
                            {letters().slice(-3).join("")}
                            <StatusDot tone={state().tone} label={state().word} />
                        </span>
                    </span>
                </span>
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
            <Show when={open() || attention() || signingIn()}>
                <div
                    class="identity-account-panel google-account-details"
                    role="region"
                    aria-label={t("connectors.google.detailsFor", { who: who() })}
                >
                    <OAuthAccountSection account={a()} services={false} onRunning={setSigningIn} />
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

/** The Connect an open row already shows under the early-access notice, if it shows one. */
function earlyConnect(row: Element): HTMLButtonElement | null | undefined {
    const notice = row.querySelector(".google-row-body .accounts-gmail-early");
    return notice?.closest(".accounts-add-status")?.querySelector<HTMLButtonElement>("button:not(:disabled)");
}

const noPress: TakePress = () => 0;

/** A service inside its open row: for each Google account, its state, the agents' access and what they did. */
function ServiceBody(props: {
    service: GoogleService;
    signIns: Accessor<Account[]>;
    all: Account[];
    /** The person's latest press of Turn on for this service, if that is the latest one: opening a row is not a press. */
    press: TakePress | null;
    onClose: () => void;
}): JSX.Element {
    const [early] = createResource(loadGmailEarly);
    // An older sign-in whose Gmail lives on the address's own Gmail connection now is not listed beside it here.
    const superseded = (a: Account) => {
        const gmail = serviceInfo("gmail");
        const info = early() ?? null;
        return (
            props.service === "gmail" &&
            gmailIsOwnConnection(gmail, info, a.context.oauth_client?.mode, a.context.oauth_client?.client_id) &&
            scopesState(gmail.readScopes, a.context.granted_scopes ?? []) !== "off" &&
            otherConnectionHas(gmail.readScopes, a, props.signIns(), info)
        );
    };
    // Left out only once no agent holds Gmail through it: what an agent reads with stays where the person can turn it off.
    // Unknown (loading, or a failed load) keeps it listed.
    const older = createMemo(() => props.signIns().filter(superseded).map((a) => a.id).join(" "));
    const [unused, { refetch }] = createResource(older, async (key) => {
        const out = new Set<string>();
        for (const id of key.split(" ").filter(Boolean)) {
            const panel = await loadGooglePanel(id).catch(() => null);
            if (panel && !panel.agents.some((agent) => agent.levels.gmail)) out.add(id);
        }
        return out;
    });
    onCleanup(onMuxEvent(WpsEvent.IdentityAccountsChanged, () => void refetch()));
    const ids = () => props.signIns().filter((a) => !unused.latest?.has(a.id)).map((a) => a.id);
    // A press of another row's Turn on must not replace this row's panel, and end the sign-in in it.
    const latest = createMemo<TakePress>((last) => props.press ?? last, noPress);
    // The panel keeps its place only while its sign-in runs: srv announces the new account before the panel hears that it
    // succeeded, and the account's row in its place would end it there. Held by the press the panel was opened for, so
    // that a later press gives way to the account's row, which asks for that account and not for a new one.
    const [running, setRunning] = createSignal<TakePress | null>(null);
    return (
        <Show
            when={ids().length > 0 && running() !== latest()}
            fallback={
                // Keyed: another press opens a fresh panel, which starts again.
                <Show when={latest()} keyed>
                    {(take) => {
                        // Taken as the panel opens: one opened again later only offers Connect.
                        const autoStart = take() > 0;
                        return (
                            <GoogleServiceConnect
                                info={serviceInfo(props.service)}
                                autoStart={autoStart}
                                onClose={props.onClose}
                                onRunning={(now) => setRunning(() => (now ? take : null))}
                                // A success leaves the row open: without this it would close it, as Cancel does.
                                onConnected={() => {}}
                            />
                        );
                    }}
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
                                <div class="google-row-account" {...tip(accountLabel(account(), props.all))}>
                                    {accountLabel(account(), props.all)}
                                </div>
                            </Show>
                            <GoogleServicesSection
                                account={account()}
                                service={props.service}
                                start={ids().length === 1 ? (props.press ?? undefined) : undefined}
                                gmailElsewhere={
                                    props.service === "gmail" &&
                                    addressHas(serviceInfo("gmail"), account(), props.signIns())
                                }
                            />
                        </>
                    );
                }}
            </For>
        </Show>
    );
}

/** `text` with each of `names` found in it as a part of its own, which the row shortens whole. */
function withNames(text: string, names: string[]): JSX.Element[] {
    const parts: JSX.Element[] = [];
    let rest = text;
    for (const name of names) {
        const at = rest.indexOf(name);
        if (at < 0) continue;
        parts.push(rest.slice(0, at), <span class="google-row-who">{name}</span>);
        rest = rest.slice(at + name.length);
    }
    parts.push(rest);
    return parts;
}

/** One service on a line, with its state and one button; the line opens for the rest. */
function ServiceLine(props: {
    row: GoogleRow;
    open: boolean;
    state: string;
    /** The accounts the state names, in its order: the row may shorten them, so all of it is then its tooltip. */
    names: string[];
    /** The button turns the service on; else it opens the row. */
    turnOn: boolean;
    onToggle: () => void;
    /** The button was pressed; `row` is the row's own element. */
    onPress: (row: Element) => void;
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
                        <span class="google-row-state" {...tip(props.names.length > 0 ? props.state : null)}>
                            {withNames(props.state, props.names)}
                        </span>
                    </span>
                </Button>
                <Button
                    density="compact"
                    class="google-row-action"
                    tone={props.turnOn ? "accent" : "neutral"}
                    aria-label={action().name}
                    onClick={(e) => props.onPress(e.currentTarget.closest(".google-row")!)}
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

/**
 * The latest press of Turn on that goes straight to Google: with no account yet, or one to turn it on for. It is used up
 * once: whatever first acts on it, or decides not to, takes it, and nothing mounted after that can.
 */
function createTurnOnPress() {
    const [pressed, setPressed] = createSignal<{ service: GoogleService; take: TakePress } | null>(null);
    let presses = 0;
    return {
        press: (service: GoogleService) => {
            let left = ++presses;
            const take = () => {
                const taken = left;
                left = 0;
                return taken;
            };
            setPressed({ service, take });
        },
        /** The press for `row`, when the latest one was its Turn on. */
        of: (row: GoogleRow) => (pressed()?.service === row ? pressed()!.take : null),
    };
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

/** A sign-in that has run out or failed: agents can use nothing through it. */
const lost = (a: Account) => ["warn", "error"].includes(accountState(a).tone);

/** The sign-ins that work, then the lapsed ones: the order a service row names them in, in its words and its pieces. */
const workingFirst = (list: Account[]) => [...list.filter((a) => !lost(a)), ...list.filter(lost)];

/** Sign-ins' names, each once: one address can be two of them, Gmail having a connection of its own. */
const namesOnce = (list: Account[], all: Account[]) => [...new Set(list.map((a) => accountLabel(a, all)))];

export function GoogleDetails(props: GoogleDetailsProps): JSX.Element {
    const accounts = () => props.entry().accounts;
    const signIns = () => accounts().filter((a) => !isGeminiAccount(a));
    const gemini = () => accounts().filter(isGeminiAccount);
    const names = (list: Account[]) => namesOnce(list, accounts());
    const who = (list: Account[]) => names(list).join(", ");

    answerDeleteWithItsLine(props.model, accounts);
    // An account asked about or selected from the Gemini row opens that row, so its line is there. Only a new selection
    // does: a refresh hands the selected account back as a new object, and must not reopen a row the person closed.
    const selectedGemini = createMemo(() => {
        const selected = props.model.selectedAccountAtom();
        return selected && isGeminiAccount(selected) ? selected.id : null;
    });
    createEffect(on(selectedGemini, (id) => id && props.openRow("gemini")));

    const turnOn = createTurnOnPress();
    const onFor = (service: GoogleService) => signIns().filter((a) => serviceOn(a, service));
    // A sign-in that has run out or failed is said here: its line is out of sight while the row is closed.
    const lostWords = (list: Account[]) =>
        list.map((a) => t("connectors.state.withWho", { state: accountState(a).word, who: who([a]) }));
    const lostGemini = () => gemini().filter(lost);
    const geminiState = () => {
        if (gemini().length === 0) return t("connectors.google.notSignedIn");
        if (lostGemini().length === 0) return t("connectors.google.signedIn", { who: who(gemini()) });
        return lostWords(lostGemini()).join(", ");
    };
    // Agents can't use a service through a lapsed sign-in: it is named with what is wrong, after the ones that work.
    const serviceState = (service: GoogleService) => {
        if (onFor(service).length === 0) return t("connectors.google.off");
        const working = onFor(service).filter((a) => !lost(a));
        const on = working.length > 0 ? [t("connectors.google.onFor", { who: who(working) })] : [];
        return [...on, ...lostWords(onFor(service).filter(lost))].join(", ");
    };
    const stateText = (row: GoogleRow) => {
        if (row === "vertex") return t("connectors.google.billed");
        return row === "gemini" ? geminiState() : serviceState(row);
    };
    const turnsOn = (row: GoogleRow) => row !== "gemini" && row !== "vertex" && onFor(row).length === 0;
    const namedIn = (row: GoogleRow) => names(row === "gemini" ? gemini() : row === "vertex" ? [] : workingFirst(onFor(row)));
    const press = (row: GoogleRow, element: Element) => {
        // Set up and Manage open the row.
        if (!turnsOn(row)) return props.toggleRow(row);
        // In early access the open row waits for the person to read its notice: Turn on goes to the Connect there.
        const connect = earlyConnect(element);
        if (connect) return connect.focus();
        // Several accounts: the open row is where the account is picked.
        if (signIns().length <= 1) turnOn.press(row as GoogleService);
        props.openRow(row);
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
                            names={namedIn(row)}
                            turnOn={turnsOn(row)}
                            onToggle={() => props.toggleRow(row)}
                            onPress={(element) => press(row, element)}
                        >
                            <Show when={row === "gemini"}>
                                <AccountLines accounts={gemini} model={props.model} />
                                <Show when={lostGemini().length > 0}>
                                    <div class="identity-detail-hint">{t("connectors.google.signInAgainInAgent")}</div>
                                </Show>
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
                                    press={turnOn.of(row)}
                                    onClose={() => props.toggleRow(row)}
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
