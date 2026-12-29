// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A Google account's services in its details: each one's state and Turn on
// (an incremental consent for just its scopes), the agents bound to the
// account with their level on it, and what agents did with it
// (docs/specs/SPEC_GOOGLE_CONNECTORS_GMAIL_CALENDAR_DRIVE_2026_10_14.md §7, D7).

import { createEffect, createResource, createSignal, For, on, onCleanup, Show, type JSX } from "solid-js";

import { Button, SegmentedControl } from "@/app/element/ui";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { loadAccounts, subscribeAccountChanges, type Account } from "@/app/view/identity/identity-model";
import {
    addressHas,
    callLine,
    canManageGrants,
    gmailIsOwnConnection,
    googleAddress,
    otherConnectionHas,
    levelOptions,
    loadGmailEarly,
    loadGooglePanel,
    loadOfferedServices,
    loadSavedGoogleClient,
    pickDriveFiles,
    scopesState,
    serviceOffered,
    serviceState,
    SERVICES,
    setGoogleGrant,
    type GooglePanel,
    type GoogleService,
    type PanelAgent,
    type ServiceInfo,
} from "./google-services";
import { GoogleServiceConnect } from "./GoogleServiceConnect";
import { OAuthConnectPanel } from "./OAuthConnectPanel";
import { t } from "@/app/i18n/i18n";

/** One press of Turn on: its number the first time it is taken, 0 after that. */
export type TakePress = () => number;

/** Log lines shown before "Show all". */
const CALLS_SHOWN = 10;

const GMAIL = SERVICES.find((x) => x.service === "gmail")!;

/**
 * Where writing for a service stands on this sign-in: whether it has to be a new connection (Gmail, on a sign-in that
 * can't be given more of it), the address's own Gmail connection, and whether that one already writes.
 */
export function createWriteHome(account: () => Account, info: () => ServiceInfo) {
    const [early] = createResource(loadGmailEarly);
    // With a client of the person's own saved, a sign-in goes to that client, which takes Gmail on the account it is.
    const [saved] = createResource(loadSavedGoogleClient);
    const [accounts, setAccounts] = createSignal(loadAccounts());
    onCleanup(subscribeAccountChanges(setAccounts));
    const own = () =>
        !saved() &&
        gmailIsOwnConnection(info(), early() ?? null, account().context.oauth_client?.mode, account().context.oauth_client?.client_id);
    // The address's own Gmail connection, where it already has one that can't write yet: that one is asked for more.
    const connection = () =>
        accounts().find(
            (x) => x.id !== account().id && googleAddress(x) === googleAddress(account()) && x.context.oauth_client?.client_id === early()?.clientId,
        );
    const elsewhere = () => !!info().write && own() && otherConnectionHas(info().write!.scopes, account(), accounts(), early() ?? null);
    return { ready: () => !early.loading && !saved.loading, own, connection, elsewhere };
}

export function GoogleServicesSection(props: {
    account: Account;
    /** Only this service (a row of the Google tile): its state, the agents' access to it and its activity. */
    service?: GoogleService;
    /** The person's latest press of Turn on outside: the row that takes it turns the service on at once. */
    start?: TakePress;
    /** Another sign-in for this address has Gmail: the tile's Gmail row says so where this one is off. */
    gmailElsewhere?: boolean;
}): JSX.Element {
    const a = () => props.account;
    const shown = () => (props.service ? SERVICES.filter((x) => x.service === props.service) : SERVICES);
    // The fetcher never rejects: a rejected resource throws on every read.
    // A failed load is data here, shown in place of the lists.
    const [loaded, { refetch }] = createResource(
        () => (canManageGrants() ? a().id : null),
        (id): Promise<{ panel: GooglePanel | null; error: string | null }> =>
            loadGooglePanel(id).then(
                (panel) => ({ panel, error: null }),
                (e) => ({ panel: null, error: e instanceof Error ? e.message : String(e) })
            )
    );
    onCleanup(onMuxEvent(WpsEvent.IdentityAccountsChanged, () => void refetch()));
    const panel = () => loaded()?.panel ?? null;
    // Writing that lives on the address's own Gmail connection isn't offered here: this sign-in could not back it.
    const gmail = createWriteHome(a, () => GMAIL);
    const noWrite = () =>
        gmail.elsewhere() && scopesState(GMAIL.write!.scopes, a().context.granted_scopes ?? []) !== "on" ? GMAIL.service : null;
    const loadError = () => loaded()?.error ?? null;
    const [error, setError] = createSignal<string | null>(null);

    // The service whose write consent an agent's new level asks for, with the number of that ask.
    const [writeAsked, setWriteAsked] = createSignal<{ service: GoogleService; n: number } | null>(null);
    const setLevel = async (agent: PanelAgent, service: GoogleService, level: "read" | "write" | "off") => {
        setError(null);
        const write = SERVICES.find((x) => x.service === service)?.write;
        if (level === "write" && write && scopesState(write.scopes, a().context.granted_scopes ?? []) !== "on") {
            setWriteAsked((last) => ({ service, n: (last?.n ?? 0) + 1 }));
        }
        try {
            await setGoogleGrant(a().id, agent.agentId, service, level);
            await refetch();
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        }
    };
    const calls = () => (panel()?.calls ?? []).filter((c) => !props.service || c.service === props.service);

    return (
        <>
            <Show when={!props.service}>
                <div class="identity-detail-section">{t("googleServices.services")}</div>
            </Show>
            <For each={shown()}>
                {(info) => (
                    <ServiceRow
                        account={a()}
                        info={info}
                        start={props.start}
                        tile={!!props.service}
                        gmailElsewhere={props.gmailElsewhere}
                        writeAsked={writeAsked()?.service === info.service ? writeAsked()!.n : 0}
                    />
                )}
            </For>

            <div class="identity-detail-section">{t("googleServices.agents")}</div>
            <Show
                when={canManageGrants()}
                fallback={<div class="identity-detail-hint">{t("googleServices.openDesktop")}</div>}
            >
                <AgentAccess panel={panel()} services={shown()} noWrite={noWrite()} onLevel={setLevel} />
                <Show when={error() ?? loadError()}>
                    {(e) => (
                        <div class="identity-form-error" role="alert">
                            {e()}
                        </div>
                    )}
                </Show>

                <Activity calls={calls()} />
            </Show>
        </>
    );
}

/** What each agent bound to the account may do with each service, or that none is bound. */
function AgentAccess(props: {
    panel: GooglePanel | null;
    services: ServiceInfo[];
    /** A service whose "Read and write" is not offered on this sign-in. */
    noWrite: GoogleService | null;
    onLevel: (agent: PanelAgent, service: GoogleService, level: "read" | "write" | "off") => Promise<void>;
}): JSX.Element {
    const agents = () => props.panel?.agents ?? [];
    return (
        <Show
            when={agents().length > 0}
            fallback={
                <Show when={props.panel}>
                    <div class="identity-detail-hint">{t("googleServices.noAgentBound")}</div>
                </Show>
            }
        >
            <For each={agents()}>
                {(agent) => (
                    <For each={props.services}>
                        {(info) => (
                            <div class="identity-detail-field">
                                <span class="identity-detail-label">
                                    {agent.name || agent.agentId}: {info.label}
                                </span>
                                <SegmentedControl
                                    density="compact"
                                    ariaLabel={t("googleServices.levelFor", { service: info.label, agent: agent.name || agent.agentId })}
                                    options={levelOptions(info).filter(
                                        (o) => o.value !== "write" || info.service !== props.noWrite || agent.levels[info.service] === "write"
                                    )}
                                    value={agent.levels[info.service] ?? "off"}
                                    onChange={(v) => void props.onLevel(agent, info.service, v)}
                                />
                            </div>
                        )}
                    </For>
                )}
            </For>
        </Show>
    );
}

/** What agents did with the account: the latest, then all of it on request. */
function Activity(props: { calls: GooglePanel["calls"] }): JSX.Element {
    const [allCalls, setAllCalls] = createSignal(false);
    return (
        <>
            <div class="identity-detail-section">{t("googleServices.activity")}</div>
            <Show
                when={props.calls.length > 0}
                fallback={<div class="identity-detail-hint">{t("googleServices.noActivity")}</div>}
            >
                <For each={allCalls() ? props.calls : props.calls.slice(0, CALLS_SHOWN)}>
                    {(c) => (
                        <div class="identity-detail-field">
                            <span class="identity-detail-label">{new Date(c.at).toLocaleString()}</span>
                            <span class="identity-detail-value">
                                {callLine(c)}
                                {c.outcome === "ok" ? "" : `: ${c.outcome}`}
                            </span>
                        </div>
                    )}
                </For>
                <Show when={!allCalls() && props.calls.length > CALLS_SHOWN}>
                    <div class="identity-key-actions">
                        <Button density="compact" onClick={() => setAllCalls(true)}>
                            {t("googleServices.showAll", { count: String(props.calls.length) })}
                        </Button>
                    </div>
                </Show>
            </Show>
        </>
    );
}

/** "Give agents files from Drive…": Google's file picker, in the browser, for this account. */
function DrivePicker(props: { account: Account }): JSX.Element {
    const [picking, setPicking] = createSignal(false);
    const [gave, setGave] = createSignal<number | null>(null);
    const [error, setError] = createSignal<string | null>(null);
    let cancelled = false;
    const pick = async () => {
        cancelled = false;
        setError(null);
        setGave(null);
        setPicking(true);
        try {
            const ids = await pickDriveFiles(props.account.id, () => cancelled);
            if (!cancelled) setGave(ids.length);
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        } finally {
            setPicking(false);
        }
    };
    return (
        <>
            <div class="identity-key-actions">
                <Show
                    when={picking()}
                    fallback={
                        <Button density="compact" onClick={() => void pick()}>
                            {t("googleServices.giveFiles")}
                        </Button>
                    }
                >
                    <span class="identity-detail-hint">{t("googleServices.choosingFiles")}</span>
                    <Button density="compact" onClick={() => (cancelled = true)}>
                        {t("googleServices.cancel")}
                    </Button>
                </Show>
            </div>
            <Show when={gave() !== null}>
                <div class="identity-detail-hint">
                    {gave() === 0 ? t("googleServices.noFilesPicked") : t("googleServices.gaveFiles", { count: gave() ?? 0 })}
                </div>
            </Show>
            <Show when={error()}>
                {(e) => (
                    <div class="identity-form-error" role="alert">
                        {e()}
                    </div>
                )}
            </Show>
        </>
    );
}

/**
 * The Google tile's Gmail row, where Gmail is a connection of its own and some address's sign-ins don't have it: the
 * early-access notice and Connect, once for all of them. Showing it starts nothing.
 */
export function GmailOwnConnect(props: { accounts: Account[] }): JSX.Element {
    const [early] = createResource(loadGmailEarly);
    const wanted = () =>
        !early.loading &&
        props.accounts.some(
            (a) =>
                gmailIsOwnConnection(GMAIL, early() ?? null, a.context.oauth_client?.mode, a.context.oauth_client?.client_id) &&
                !addressHas(GMAIL, a, props.accounts)
        );
    // Its account is listed before the sign-in reads as done: the panel stays until it has heard.
    const [running, setRunning] = createSignal(false);
    return (
        <Show when={running() || wanted()}>
            <div class="identity-detail-hint">{t("googleServices.gmailOwnConnectionHere")}</div>
            <GoogleServiceConnect info={GMAIL} autoStart={false} onRunning={setRunning} />
        </Show>
    );
}

function ServiceRow(props: {
    account: Account;
    info: ServiceInfo;
    start?: TakePress;
    /** A row of the Google tile, which has no other card to connect Gmail from. */
    tile: boolean;
    gmailElsewhere?: boolean;
    /** Non-zero, and new each time: an agent was just given "Read and write" here. */
    writeAsked: number;
}): JSX.Element {
    // 0 is off; a press's number opens a fresh sign-in panel, which starts by itself.
    const [turningOn, setTurningOn] = createSignal(0);
    // What AgentMux's own client may ask for in this build: the rest are "Coming soon" (Phase B spec §8).
    const [offered] = createResource(loadOfferedServices);
    const [early] = createResource(loadGmailEarly);
    const state = () => serviceState(props.info, props.account.context.granted_scopes ?? []);
    const stateText = () => ({ on: t("googleServices.stateOn"), partly: t("googleServices.statePartly"), off: t("googleServices.stateOff") })[state()];
    // A service Google hasn't approved for AgentMux's own client yet has no switch.
    const comingSoon = () =>
        state() !== "on" && !serviceOffered(props.info, props.account.context.oauth_client?.mode, offered() ?? null);
    // Gmail for early users runs on a client of its own, so it is never turned on here: it is a connection of its own.
    const ownConnection = () =>
        state() !== "on" &&
        gmailIsOwnConnection(props.info, early() ?? null, props.account.context.oauth_client?.mode, props.account.context.oauth_client?.client_id);
    // Pressed Turn on outside: this row takes the press as it arrives, so nothing mounted later can, and answers it once
    // what this build offers is known. It asks Google for nothing that has no switch or is a connection of its own.
    const [unanswered, setUnanswered] = createSignal(0);
    createEffect(() => {
        const press = props.start?.();
        if (press) setUnanswered(press);
    });
    createEffect(() => {
        const press = unanswered();
        if (!press || offered.loading || early.loading) return;
        setUnanswered(0);
        if (!ownConnection() && state() !== "on" && !comingSoon()) setTurningOn(press);
    });
    return (
        <>
            <div class="identity-detail-field">
                <span class="identity-detail-label">{props.info.label}</span>
                <span class="identity-detail-value">{stateText()}</span>
            </div>
            <div class="identity-detail-hint">{props.info.line}</div>
            {/* The Google tile says this once, under the row, beside its Connect (GmailOwnConnect). */}
            <Show when={ownConnection() && !props.tile}>
                <div class="identity-detail-hint">{t("googleServices.gmailOwnConnection")}</div>
            </Show>
            <Show when={ownConnection() && props.tile && props.gmailElsewhere}>
                <div class="identity-detail-hint">{t("googleServices.gmailOtherConnection")}</div>
            </Show>
            <Show when={props.info.service === "drive" && state() === "on" && canManageGrants()}>
                <DrivePicker account={props.account} />
            </Show>
            <Show when={comingSoon()}>
                <div class="identity-detail-hint">{t("googleServices.comingSoon")}</div>
            </Show>
            <Show when={props.info.write && state() === "on"}>
                <WriteRow account={props.account} info={props.info} asked={props.writeAsked} />
            </Show>
            <Show
                when={turningOn()}
                keyed
                fallback={
                    <Show when={state() !== "on" && !comingSoon() && !ownConnection()}>
                        <div class="identity-key-actions">
                            <Button density="compact" tone="accent" onClick={() => setTurningOn(-1)}>
                                {state() === "off" ? t("googleServices.turnOn", { service: props.info.label }) : t("googleServices.askAgain", { service: props.info.label })}
                            </Button>
                        </div>
                    </Show>
                }
            >
                <OAuthConnectPanel
                    provider={props.account.provider}
                    accountId={props.account.id}
                    scopes={props.info.readScopes}
                    clientIdHint={props.account.context.oauth_client?.client_id}
                    autoStart
                    onConnected={() => setTurningOn(0)}
                    onCancel={() => setTurningOn(0)}
                />
            </Show>
        </>
    );
}

/**
 * A service's write level: its own consent (more scopes), asked for only when the person allows it. Gmail on an account
 * made before Gmail had its own client can't be given more, so there it is a new connection for the same address.
 */
function WriteRow(props: { account: Account; info: ServiceInfo; asked: number }): JSX.Element {
    const [turningOn, setTurningOn] = createSignal(false);
    const home = createWriteHome(
        () => props.account,
        () => props.info
    );
    const write = () => props.info.write!;
    const state = () => (home.elsewhere() ? "on" : scopesState(write().scopes, props.account.context.granted_scopes ?? []));
    const stateText = () => ({ on: t("googleServices.stateOn"), partly: t("googleServices.statePartly"), off: t("googleServices.stateOff") })[state()];
    // Only a new ask opens the step: an account read again must not undo a Cancel.
    createEffect(
        on(
            () => props.asked,
            (asked) => {
                if (asked && state() !== "on") setTurningOn(true);
            }
        )
    );
    return (
        <>
            <div class="identity-detail-field">
                <span class="identity-detail-label">{write().label}</span>
                <span class="identity-detail-value">{stateText()}</span>
            </div>
            <div class="identity-detail-hint">{write().line}</div>
            <Show when={home.elsewhere()}>
                <div class="identity-detail-hint">{t("googleServices.gmailOtherConnection")}</div>
            </Show>
            <Show
                when={turningOn() && home.ready()}
                fallback={
                    <Show when={state() !== "on"}>
                        <div class="identity-key-actions">
                            <Button density="compact" tone="accent" onClick={() => setTurningOn(true)}>
                                {state() === "off" ? t("googleServices.allowWrite", { service: write().label.toLowerCase() }) : t("googleServices.askAgain", { service: write().label.toLowerCase() })}
                            </Button>
                        </div>
                    </Show>
                }
            >
                <Show
                    when={home.own()}
                    fallback={
                        <OAuthConnectPanel
                            provider={props.account.provider}
                            accountId={props.account.id}
                            scopes={write().scopes}
                            clientIdHint={props.account.context.oauth_client?.client_id}
                            autoStart
                            onConnected={() => setTurningOn(false)}
                            onCancel={() => setTurningOn(false)}
                        />
                    }
                >
                    <div class="identity-detail-hint">{t("googleServices.gmailSignInAgain", { address: googleAddress(props.account) })}</div>
                    <GoogleServiceConnect
                        info={props.info}
                        scopes={[...props.info.readScopes, ...write().scopes]}
                        accountId={home.connection()?.id}
                        loginHint={googleAddress(props.account)}
                        onClose={() => setTurningOn(false)}
                    />
                </Show>
            </Show>
        </>
    );
}
