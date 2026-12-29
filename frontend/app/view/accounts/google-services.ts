// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A Google account's services and who may use them
// (docs/specs/SPEC_GOOGLE_CONNECTORS_GMAIL_CALENDAR_DRIVE_2026_10_14.md D4, D7,
// §7 "Turn a service on" and "Give agents access"). Grants are changed only
// through the host (`approvals.google`), never an RPC an agent could call.

import { getApi } from "@/util/app-api";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { t } from "@/app/i18n/i18n";
import type { GmailEarlyInfo } from "@/types/rpc/GmailEarlyInfo";

const PREFIX = "https://www.googleapis.com/auth/";

export type GoogleService = "calendar" | "drive" | "gmail";
export type GrantLevel = "read" | "write";

export interface ServiceInfo {
    service: GoogleService;
    label: string;
    /** What turning it on lets agents do, in one line. */
    line: string;
    /** The scopes "Turn on" asks for (srv's `Service::scopes` at read). */
    readScopes: string[];
    /** What a "read and write" level adds, with its own consent: the scopes it asks for when the
     *  person allows writing. A service without this has no write level to offer. */
    write?: { label: string; line: string; scopes: string[] };
}

export const SERVICES: ServiceInfo[] = [
    {
        service: "calendar",
        label: "Calendar",
        get line() {
            return t("googleServices.calendarLine");
        },
        readScopes: ["calendar.calendarlist.readonly", "calendar.events.readonly", "calendar.events.freebusy"].map(
            (s) => PREFIX + s
        ),
    },
    {
        service: "drive",
        label: "Drive",
        get line() {
            return t("googleServices.driveLine");
        },
        readScopes: [PREFIX + "drive.file"],
    },
    {
        service: "gmail",
        label: "Gmail",
        get line() {
            return t("googleServices.gmailLine");
        },
        readScopes: [PREFIX + "gmail.readonly"],
        write: {
            get label() {
                return t("googleServices.gmailWriteLabel");
            },
            get line() {
                return t("googleServices.gmailWriteLine");
            },
            scopes: [PREFIX + "gmail.compose", PREFIX + "gmail.modify"],
        },
    },
];

/**
 * Whether a service can be turned on for an account. A client the person brought is reviewed against their
 * own project, so it offers everything; AgentMux's own offers what Google has approved for it in this build
 * (`offered`, srv's list). `null` is "not known yet": srv still refuses a service the build does not offer.
 */
export function serviceOffered(info: ServiceInfo, clientMode: string | undefined, offered: readonly string[] | null): boolean {
    if (clientMode === "byo" || clientMode === "workspace" || offered == null) return true;
    return offered.includes(info.service);
}

interface ClientOffer {
    /** The services AgentMux's own Google client offers in this build, or null when srv doesn't say. */
    offered: string[] | null;
    /** Gmail for early users, on a client of its own; null when srv doesn't say. */
    gmailEarly: GmailEarlyInfo | null;
}

let offerAsked: Promise<ClientOffer | null> | null = null;

/** What AgentMux's own Google client offers in this build. It is fixed for a running srv, so every row of every
 *  account shares one question; an unanswered one is asked again. */
function loadClientOffer(): Promise<ClientOffer | null> {
    offerAsked ??= RpcApi.AccountOAuthClientGetCommand(TabRpcClient, { provider: "google" }).then(
        (info): ClientOffer => ({ offered: info.offeredServices ?? null, gmailEarly: info.gmailEarly ?? null }),
        () => null,
    ).then((offer) => {
        if (offer == null || offer.offered == null) offerAsked = null;
        return offer;
    });
    return offerAsked;
}

/** The services AgentMux's own Google client offers in this build, or null when srv doesn't say. */
export function loadOfferedServices(): Promise<string[] | null> {
    return loadClientOffer().then((offer) => offer?.offered ?? null);
}

/** Gmail early access in this build, or null when srv doesn't say. */
export function loadGmailEarly(): Promise<GmailEarlyInfo | null> {
    return loadClientOffer().then((offer) => offer?.gmailEarly ?? null);
}

/** Whether the person saved a Google client of their own. Asked each time: it can be saved or cleared while this runs. */
export function loadSavedGoogleClient(): Promise<boolean> {
    return RpcApi.AccountOAuthClientGetCommand(TabRpcClient, { provider: "google" }).then(
        (info) => info.saved === true,
        () => false,
    );
}

/** Forget the answer, so the next question goes to srv (tests). */
export function forgetOfferedServices(): void {
    offerAsked = null;
}

/** Whether a Gmail connect runs on the early-access client: the build has it, and the person has not brought a client of their own. */
export function gmailRunsOnEarlyClient(clientMode: string | undefined, early: GmailEarlyInfo | null): boolean {
    return early?.available === true && clientMode !== "byo" && clientMode !== "workspace";
}

/**
 * Whether Gmail is its own connection for `account`: the build connects Gmail on the early-access client, and
 * this account is a Drive or Calendar one made on AgentMux's other client, which Gmail is never added to.
 */
export function gmailIsOwnConnection(
    info: ServiceInfo,
    early: GmailEarlyInfo | null,
    clientMode: string | undefined,
    clientId: string | undefined,
): boolean {
    if (info.service !== "gmail" || !early?.available) return false;
    if (clientMode === "byo" || clientMode === "workspace") return false;
    return clientId !== early.clientId;
}

/** A Google address is one account to the person, however many times it signed in. */
export const googleAddress = (a: { name: string; context: { email?: string } }): string =>
    (a.context.email || a.name).toLowerCase();

/** Whether any sign-in for `account`'s address has `info`'s service, in whole or in part. */
export function addressHas(
    info: ServiceInfo,
    account: { name: string; context: { email?: string } },
    accounts: readonly { name: string; context: { email?: string; granted_scopes?: string[] } }[],
): boolean {
    const address = googleAddress(account);
    return accounts.some((a) => googleAddress(a) === address && serviceState(info, a.context.granted_scopes ?? []) !== "off");
}

/**
 * Whether another sign-in for `account`'s address, on the early-access Gmail client, has all of `scopes`: the
 * connection Gmail lives on once an address has one of its own.
 */
export function otherConnectionHas(
    scopes: readonly string[],
    account: { id: string; name: string; context: { email?: string } },
    accounts: readonly { id: string; name: string; context: { email?: string; granted_scopes?: string[]; oauth_client?: { client_id?: string } } }[],
    early: GmailEarlyInfo | null,
): boolean {
    const address = googleAddress(account);
    return accounts.some(
        (a) =>
            a.id !== account.id &&
            googleAddress(a) === address &&
            !!early &&
            a.context.oauth_client?.client_id === early.clientId &&
            scopesState(scopes, a.context.granted_scopes ?? []) === "on",
    );
}

/** Whether the account's token covers `scopes`: all, some or none of them. */
export function scopesState(scopes: readonly string[], granted: readonly string[]): "on" | "partly" | "off" {
    const have = scopes.filter((s) => granted.includes(s)).length;
    if (have === scopes.length) return "on";
    return have === 0 ? "off" : "partly";
}

/** Whether the account's token covers a service: all, some or none of its scopes. */
export function serviceState(info: ServiceInfo, granted: readonly string[]): "on" | "partly" | "off" {
    return scopesState(info.readScopes, granted);
}

export interface PanelAgent {
    agentId: string;
    name: string;
    levels: Partial<Record<GoogleService, GrantLevel>>;
}

/** The levels the person can give an agent on a service: Off, Read, and for a service with a write
 *  level, Read and write. */
export function levelOptions(info: ServiceInfo): { value: GrantLevel | "off"; label: string }[] {
    const base: { value: GrantLevel | "off"; label: string }[] = [
        { value: "off", label: t("googleServices.stateOff") },
        { value: "read", label: t("googleServices.levelRead") },
    ];
    return info.write ? [...base, { value: "write", label: t("googleServices.levelWrite") }] : base;
}

export interface GoogleCall {
    at: number;
    agent_id: string;
    agent_name: string;
    service: string;
    action: string;
    ids: string;
    outcome: string;
}

export interface GooglePanel {
    agents: PanelAgent[];
    calls: GoogleCall[];
    services: GoogleService[];
}

/** One log line in words: "Naki: list_events (primary)". */
export function callLine(c: GoogleCall): string {
    const who = c.agent_name || c.agent_id || t("browser.attention.anAgent");
    return `${who}: ${c.action}${c.ids ? ` (${c.ids})` : ""}`;
}

/** The host relay, absent outside the desktop app. */
function relay(): ((op: string, args?: Record<string, unknown>) => Promise<unknown>) | undefined {
    return getApi()?.approvals?.google;
}

export function canManageGrants(): boolean {
    return typeof relay() === "function";
}

export async function loadGooglePanel(accountId: string): Promise<GooglePanel> {
    const r = relay();
    if (!r) throw new Error(t("googleServices.openDesktop"));
    const data = (await r("account", { account_id: accountId })) as Partial<GooglePanel> | null;
    return { agents: data?.agents ?? [], calls: data?.calls ?? [], services: data?.services ?? [] };
}

export async function setGoogleGrant(
    accountId: string,
    agentId: string,
    service: GoogleService,
    level: GrantLevel | "off"
): Promise<void> {
    const r = relay();
    if (!r) throw new Error(t("googleServices.openDesktop"));
    await r("set", { account_id: accountId, agent_id: agentId, service, level });
}


/** How often the picker's session is asked whether the person has chosen, and for how long. */
const PICK_POLL_MS = 1500;
const PICK_WAIT_MS = 6 * 60 * 1000;

/**
 * Open Google's file picker for `accountId` in the system browser and wait for the person to
 * choose. Resolves with the ids picked (none if they closed it without choosing); rejects with
 * a sentence when it can't start or Google refuses. `cancelled()` is asked between polls.
 */
export async function pickDriveFiles(accountId: string, cancelled: () => boolean = () => false): Promise<string[]> {
    const r = relay();
    if (!r) throw new Error(t("googleServices.needDesktopDrive"));
    const started = (await r("pick", { account_id: accountId })) as { session_id?: string } | null;
    const sessionId = started?.session_id;
    if (!sessionId) throw new Error(t("googleServices.pickerNotOpen"));
    const until = Date.now() + PICK_WAIT_MS;
    while (Date.now() < until) {
        if (cancelled()) {
            void RpcApi.AccountOAuthCancelCommand(TabRpcClient, { sessionId });
            return [];
        }
        const s = (await RpcApi.AccountOAuthPollCommand(TabRpcClient, { sessionId })) as { status: string; fileIds?: string[]; error?: string };
        if (s.status === "picked") return s.fileIds ?? [];
        if (s.status === "failed") throw new Error(s.error || t("googleServices.pickerFailed"));
        await new Promise((resolve) => setTimeout(resolve, PICK_POLL_MS));
    }
    void RpcApi.AccountOAuthCancelCommand(TabRpcClient, { sessionId });
    throw new Error(t("googleServices.pickerTimeout"));
}
