// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What Connectors' one list shows: a card per connector, from the service catalog, the stored accounts and the AgentMux
// Cloud session (docs/specs/SPEC_CONNECTORS_ONE_LIST_2026_11_19.md §4.2, §4.3). Pure: the components only draw it.

import { t } from "@/app/i18n/i18n";
import type { StatusTone } from "@/app/element/ui";
import { matchesEveryWord } from "@/app/util/fuzzysearch";
import { accountSearchText, accountStatus, cardStatus, sortAccounts } from "@/app/view/accounts/account-card";
import { SERVICE_CATALOG, type ServiceTile } from "@/app/view/accounts/accounts-catalog";
import { isMuxBusSessionOk, muxbusNeedsSignInAgain } from "@/app/view/accounts/muxbus-session";
import { SERVICES, serviceState, type GoogleService } from "@/app/view/accounts/google-services";
import { canReconnect } from "@/app/view/accounts/oauth-account-state";
import { brandForProvider } from "@/app/view/accounts/provider-brand";
import { accountLabel, type Account } from "@/app/view/identity/identity-model";

/** What the AgentMux Cloud session says about itself (`muxbus.status`). */
export interface CloudSession {
    connected: boolean;
    valid: boolean;
    needsReauth?: boolean;
    email?: string;
    /** A locked keyring keeps the sign-in from being read: it is there, and `connected` can't say so. */
    keyringLocked?: boolean;
}

/**
 * The one control at the card's right (§4.2). `connect` is Connect: on a card that is not connected it starts the first
 * sign-in, and on one that is it stays, to add another account (§4.10).
 */
export type ConnectorControl = "connect" | "howto" | "open" | "reconnect" | "unlock";

export interface ConnectorEntry {
    /** The catalog tile's id; the card's key. */
    key: string;
    tile: ServiceTile;
    name: string;
    /** What it is for, one line. */
    line: string;
    /** This connector's stored accounts, in the list's order. Empty for AgentMux Cloud, which is no stored account. */
    accounts: Account[];
    connected: boolean;
    /** The state's tone; `idle` before anything is connected. */
    tone: StatusTone;
    /** The state as words, never colour alone; `null` before anything is connected. */
    state: string | null;
    control: ConnectorControl;
    /** The account the card's Reconnect re-runs, when exactly one needs it. */
    reconnect?: Account;
    /** No way to connect from here: the agent signs in inside its own pane (xAI, Moonshot). */
    textOnly: boolean;
    /** Another account can be connected, so its Connect stays once it is connected (§4.10). Not AgentMux Cloud: one sign-in. */
    canAdd: boolean;
    /** A Google service's card (Gmail, Calendar, Drive): which service it is, and so what its Connect asks for. */
    service?: GoogleService;
}

/** AgentMux Cloud's card is named for the service, not the catalog's short name. */
function connectorName(tile: ServiceTile): string {
    return tile.id === "agentmux" ? t("connectors.name.agentmux") : tile.displayName;
}

/** One plain line of what the connector is for. */
function connectorLine(id: string): string {
    switch (id) {
        case "agentmux":
            return t("connectors.line.agentmux");
        case "github":
            return t("connectors.line.github");
        case "gmail":
            return t("connectors.line.gmail");
        case "calendar":
            return t("connectors.line.calendar");
        case "drive":
            return t("connectors.line.drive");
        case "aws":
            return t("connectors.line.aws");
        case "openai":
            return t("connectors.line.openai");
        case "anthropic":
            return t("connectors.line.anthropic");
        case "xai":
            return t("connectors.line.xai");
        case "slack":
            return t("connectors.line.slack");
        case "custom":
            return t("connectors.line.custom");
        default:
            return "";
    }
}

const WORST: Record<StatusTone, number> = { ok: 0, idle: 1, busy: 2, warn: 3, error: 4 };

/** One account's state in words, and its tone. */
export function accountState(a: Pick<Account, "id" | "kind" | "status">): { tone: StatusTone; word: string } {
    const s = cardStatus(a);
    switch (s.tone) {
        case "ok":
            return { tone: "ok", word: t("connectors.state.connected") };
        case "warn":
            return { tone: "warn", word: t("connectors.state.needsSignIn") };
        case "error":
            return { tone: "error", word: s.label === accountStatus("invalid").label ? t("connectors.state.failed") : t("connectors.state.blocked") };
        case "busy":
            return { tone: "busy", word: t("connectors.state.checking") };
        default:
            return { tone: "idle", word: t("connectors.state.notChecked") };
    }
}

/** The state of a connector holding `accounts`: one account says who, several say how many and what is wrong. */
function accountsState(accounts: readonly Account[]): { tone: StatusTone; state: string } {
    const states = accounts.map((a) => accountState(a));
    const tone = states.reduce<StatusTone>((worst, s) => (WORST[s.tone] > WORST[worst] ? s.tone : worst), "ok");
    if (accounts.length === 1) {
        return { tone, state: t("connectors.state.withWho", { state: states[0].word, who: accountLabel(accounts[0], accounts) }) };
    }
    const signIn = states.filter((s) => s.tone === "warn").length;
    const failed = states.filter((s) => s.tone === "error").length;
    const extra = [
        signIn > 0 ? t("connectors.state.alsoSignIn", { count: signIn }) : "",
        failed > 0 ? t("connectors.state.alsoFailed", { count: failed }) : "",
    ].filter(Boolean);
    const many = t("connectors.state.accounts", { count: accounts.length });
    return { tone, state: extra.length > 0 ? `${many} · ${extra.join(" · ")}` : many };
}

function cloudState(s: CloudSession): { tone: StatusTone; state: string; signIn: boolean } {
    if (isMuxBusSessionOk(s)) {
        const who = s.email ? t("connectors.state.withWho", { state: t("connectors.state.connected"), who: s.email }) : t("connectors.state.connected");
        return { tone: "ok", state: who, signIn: false };
    }
    return { tone: "warn", state: t("connectors.state.needsSignIn"), signIn: muxbusNeedsSignInAgain(s) || !s.valid };
}

/** The Google cards, in this order, from Google's services (§4.10). */
const GOOGLE_CARDS: GoogleService[] = ["gmail", "calendar", "drive"];

interface Face {
    key: string;
    name: string;
    line: string;
    accounts: Account[];
    service?: GoogleService;
}

const serviceOn = (a: Account, service: GoogleService): boolean =>
    serviceState(SERVICES.find((x) => x.service === service)!, a.context.granted_scopes ?? []) !== "off";

/**
 * A Google card listing only accounts with that service off (the Gmail card holds those with every service off, such as
 * a sign-in made for the Gemini CLI): it says so, not "Connected", which would read as if agents could use it.
 */
function serviceOffState(face: Face): string | null {
    const { service, accounts } = face;
    if (!service || accounts.length !== 1 || serviceOn(accounts[0], service) || accountState(accounts[0]).tone !== "ok") return null;
    const state = t("connectors.state.serviceOff", { service: face.name });
    return t("connectors.state.withWho", { state, who: accountLabel(accounts[0], accounts) });
}

/**
 * The cards one catalog tile makes: one, except Google, which is one account per sign-in but three connectors (§4.10).
 * A Google service's card holds the accounts that have that service on, so one account can show under several cards. An
 * account with none on (signed in before a service was asked for) is listed under Gmail, the first, so it can still be
 * opened, turned on or deleted.
 */
function facesOf(tile: ServiceTile, sorted: readonly Account[]): Face[] {
    const mine = tile.id === "agentmux" ? [] : sorted.filter((a) => brandForProvider(a.provider) === tile.id);
    if (tile.id !== "google") return [{ key: tile.id, name: connectorName(tile), line: connectorLine(tile.id), accounts: mine }];
    return GOOGLE_CARDS.map((service, i) => {
        const info = SERVICES.find((x) => x.service === service)!;
        const accounts = mine.filter((a) => serviceOn(a, service) || (i === 0 && !GOOGLE_CARDS.some((s) => serviceOn(a, s))));
        return { key: service, name: info.label, line: connectorLine(service), accounts, service };
    });
}

/**
 * Every connector as a card entry: Connected first (AgentMux Cloud, then the catalog's order), then Available in the
 * catalog's order with the text-only agents last (§3, D6). Not by use, so cards don't reshuffle.
 */
export function connectorEntries(accounts: readonly Account[], cloud: CloudSession | null | undefined): ConnectorEntry[] {
    const sorted = sortAccounts(accounts);
    const entries = SERVICE_CATALOG.flatMap((tile) =>
        facesOf(tile, sorted).map((face): ConnectorEntry => {
            const mine = face.accounts;
            const textOnly = tile.id !== "agentmux" && tile.authModes.length === 0;
            const base = { ...face, tile, textOnly, canAdd: tile.id !== "agentmux" && !textOnly };
            if (tile.id === "agentmux" && cloud?.keyringLocked) {
                // The card stays where it was, with the unlock on it.
                const word = t("connectors.state.keyringLocked");
                const state = cloud.email ? t("connectors.state.withWho", { state: word, who: cloud.email }) : word;
                return { ...base, connected: true, tone: "warn", state, control: "unlock" };
            }
            if (tile.id === "agentmux" && cloud?.connected) {
                const c = cloudState(cloud);
                return { ...base, connected: true, tone: c.tone, state: c.state, control: c.signIn ? "reconnect" : "open" };
            }
            if (mine.length > 0) {
                const s = accountsState(mine);
                const needing = mine.filter((a) => accountState(a).tone !== "ok" && canReconnect(a));
                const reconnect = mine.length === 1 && needing.length === 1 ? needing[0] : undefined;
                // Reconnect stands in for Connect while a sign-in has run out; otherwise Connect stays (§4.10).
                const control = reconnect ? "reconnect" : base.canAdd ? "connect" : "open";
                const off = serviceOffState(face);
                return { ...base, connected: true, tone: off ? "idle" : s.tone, state: off ?? s.state, control, reconnect };
            }
            return { ...base, connected: false, tone: "idle", state: null, control: textOnly ? "howto" : "connect" };
        })
    );
    const rank = (e: ConnectorEntry) => (e.connected ? 0 : e.textOnly ? 2 : 1);
    return entries
        .map((e, i) => ({ e, i }))
        .sort((a, b) => rank(a.e) - rank(b.e) || a.i - b.i)
        .map((x) => x.e);
}

/** Whether a card matches every word of the filter: its name, its line, its state, its accounts. */
export function connectorMatches(e: ConnectorEntry, query: string, cloudEmail?: string): boolean {
    const accounts = e.accounts.flatMap((a) => accountSearchText(a, e.accounts));
    return matchesEveryWord(query, e.name, e.line, e.state ?? "", cloudEmail ?? "", ...accounts);
}
