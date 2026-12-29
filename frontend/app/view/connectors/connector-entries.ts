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
import { muxbusNeedsSignInAgain } from "@/app/view/accounts/muxbus-session";
import { googleAddress } from "@/app/view/accounts/google-services";
import { canReconnect } from "@/app/view/accounts/oauth-account-state";
import { brandForProvider } from "@/app/view/accounts/provider-brand";
import { accountLabel, type Account } from "@/app/view/identity/identity-model";
import { servicesOn } from "./google-tile";

/** What the AgentMux Cloud session says about itself (`muxbus.status`). */
export interface CloudSession {
    connected: boolean;
    valid: boolean;
    needsReauth?: boolean;
    email?: string;
    /** A locked keyring keeps the sign-in from being read: it is there, and `connected` can't say so. */
    keyringLocked?: boolean;
    /** This server is a workspace's: its account comes from AgentMux Cloud, and nobody signs in or out here. */
    workspace?: boolean;
}

/**
 * The one control at the card's right (§4.2). `connect` is Connect: on a card that is not connected it starts the first
 * sign-in, and on one that is it stays, to add another account (§4.10).
 */
export type ConnectorControl = "connect" | "howto" | "open" | "reconnect" | "unlock";

/** A state in parts, for a card that draws them apart. Joined with " · " they read as the state. */
export interface StateParts {
    lead: string;
    /** The one account's name. It can be long, and is what gives way when the line is short of room. */
    who?: string;
    services?: string;
}

export interface ConnectorEntry {
    /** The catalog tile's id; the card's key. */
    key: string;
    tile: ServiceTile;
    name: string;
    /** What it is for, one line. */
    line: string;
    /** This connector's stored accounts, in the list's order. Empty for AgentMux, whose sign-in is no stored account. */
    accounts: Account[];
    connected: boolean;
    /** The state's tone; `idle` before anything is connected. */
    tone: StatusTone;
    /** The state as words, never colour alone; `null` before anything is connected. */
    state: string | null;
    /** The state in parts, on Google's card: its service names stay in sight however long the address is. */
    parts?: StateParts;
    control: ConnectorControl;
    /** The account the card's Reconnect re-runs, when exactly one needs it. */
    reconnect?: Account;
    /** No way to connect from here: the agent signs in inside its own pane (xAI, Moonshot). */
    textOnly: boolean;
    /** Another account can be connected, so its Connect stays once it is connected (§4.10). Not AgentMux: one sign-in. */
    canAdd: boolean;
    /** More words the filter finds the card by: what a vendor's tile holds. */
    keywords?: string;
}

/** AgentMux's tile is named for the vendor, like any other (SPEC_CONNECTORS_AGENTMUX_TILE_2026_12_28.md §1). */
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
        case "google":
            return t("connectors.line.google");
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

/** What a vendor's tile holds, for the filter. */
const KEYWORDS: Record<string, string | undefined> = {
    agentmux: "Cloud messages GitHub assistants",
    google: "Gmail Calendar Drive Gemini Vertex Antigravity",
};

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

/**
 * The state of a connector holding `accounts`: one account says who, several say how many and what is wrong. Records
 * with the same `keyOf` are one account to the person, in the worst state any of them is in.
 */
function accountsState(
    accounts: readonly Account[],
    keyOf: (a: Account) => string = (a) => a.id
): { tone: StatusTone; state: string; parts: StateParts } {
    type AccountState = ReturnType<typeof accountState>;
    const worse = (a: AccountState, b: AccountState) => (WORST[b.tone] > WORST[a.tone] ? b : a);
    const byKey = new Map<string, AccountState>();
    for (const a of accounts) {
        const state = accountState(a);
        byKey.set(keyOf(a), worse(byKey.get(keyOf(a)) ?? state, state));
    }
    const states = [...byKey.values()];
    const { tone, word } = states.reduce(worse);
    if (states.length === 1) {
        const who = accountLabel(accounts[0], accounts);
        return { tone, state: t("connectors.state.withWho", { state: word, who }), parts: { lead: word, who } };
    }
    const signIn = states.filter((s) => s.tone === "warn").length;
    const failed = states.filter((s) => s.tone === "error").length;
    const extra = [
        signIn > 0 ? t("connectors.state.alsoSignIn", { count: signIn }) : "",
        failed > 0 ? t("connectors.state.alsoFailed", { count: failed }) : "",
    ].filter(Boolean);
    const many = t("connectors.state.accounts", { count: states.length });
    const state = extra.length > 0 ? `${many} · ${extra.join(" · ")}` : many;
    return { tone, state, parts: { lead: state } };
}

/** A state word with the address it is about, when one is known: in parts too, so the card shortens the address and
 *  keeps the whole of it in a tooltip, as on an account's tile. */
const withWho = (word: string, who: string | undefined): { state: string; parts?: StateParts } =>
    who ? { state: t("connectors.state.withWho", { state: word, who }), parts: { lead: word, who } } : { state: word };

function cloudState(s: CloudSession): { tone: StatusTone; state: string; parts?: StateParts; signIn: boolean } {
    if (s.workspace) return { tone: "ok", state: t("connectors.state.fromWorkspace"), signIn: false };
    // An expired token that renews itself is still a sign-in: only one that can't work anymore asks for a new one.
    if (muxbusNeedsSignInAgain(s)) {
        return { tone: "warn", ...withWho(t("connectors.state.needsSignIn"), s.email), signIn: true };
    }
    return { tone: "ok", ...withWho(t("connectors.state.connected"), s.email), signIn: false };
}

/**
 * Google's tile says which services its accounts have on. A sign-in with none on is not called Connected: agents can use
 * nothing with it.
 */
function googleState(accounts: readonly Account[], s: ReturnType<typeof accountsState>): ReturnType<typeof accountsState> {
    if (s.tone !== "ok") return s;
    const on = servicesOn(accounts);
    if (on.length > 0) {
        const services = on.join(", ");
        return { tone: "ok", state: `${s.state} · ${services}`, parts: { ...s.parts, services } };
    }
    const noService = t("connectors.state.noService");
    const one = new Set(accounts.map(googleAddress)).size === 1;
    const who = one ? accountLabel(accounts[0], accounts) : s.state;
    const state = t("connectors.state.withWho", { state: noService, who });
    return { tone: "idle", state, parts: one ? { lead: noService, who } : { lead: state } };
}

/**
 * Every connector as a card entry: Connected first (AgentMux, then the catalog's order), then Available in the
 * catalog's order with the text-only agents last (§3, D6). Not by use, so cards don't reshuffle.
 */
export function connectorEntries(accounts: readonly Account[], cloud: CloudSession | null | undefined): ConnectorEntry[] {
    const sorted = sortAccounts(accounts);
    const entries = SERVICE_CATALOG.map((tile): ConnectorEntry => {
        const mine = tile.id === "agentmux" ? [] : sorted.filter((a) => brandForProvider(a.provider) === tile.id);
        const textOnly = tile.id !== "agentmux" && tile.authModes.length === 0;
        const base = {
            key: tile.id,
            name: connectorName(tile),
            line: connectorLine(tile.id),
            accounts: mine,
            tile,
            textOnly,
            canAdd: tile.id !== "agentmux" && !textOnly,
            keywords: KEYWORDS[tile.id],
        };
        if (tile.id === "agentmux" && cloud?.keyringLocked) {
            // The card stays where it was, with the unlock on it.
            const said = withWho(t("connectors.state.keyringLocked"), cloud.email);
            return { ...base, connected: true, tone: "warn", ...said, control: "unlock" };
        }
        if (tile.id === "agentmux" && cloud?.connected) {
            const c = cloudState(cloud);
            const control = c.signIn ? "reconnect" : "open";
            return { ...base, connected: true, tone: c.tone, state: c.state, parts: c.parts, control };
        }
        if (mine.length > 0) {
            const plain = accountsState(mine, tile.id === "google" ? googleAddress : undefined);
            const s = tile.id === "google" ? googleState(mine, plain) : plain;
            const needing = mine.filter((a) => accountState(a).tone !== "ok" && canReconnect(a));
            // Google's one tile holds every account: it offers it when exactly one of them needs it.
            const reconnect = needing.length === 1 && (mine.length === 1 || tile.id === "google") ? needing[0] : undefined;
            // Reconnect stands in for Connect while a sign-in has run out; otherwise Connect stays (§4.10).
            const control = reconnect ? "reconnect" : base.canAdd ? "connect" : "open";
            const parts = tile.id === "google" ? s.parts : undefined;
            return { ...base, connected: true, tone: s.tone, state: s.state, parts, control, reconnect };
        }
        return { ...base, connected: false, tone: "idle", state: null, control: textOnly ? "howto" : "connect" };
    });
    const rank = (e: ConnectorEntry) => (e.connected ? 0 : e.textOnly ? 2 : 1);
    return entries
        .map((e, i) => ({ e, i }))
        .sort((a, b) => rank(a.e) - rank(b.e) || a.i - b.i)
        .map((x) => x.e);
}

/** Whether a card matches every word of the filter: its name, its line, its state, its accounts. */
export function connectorMatches(e: ConnectorEntry, query: string, cloudEmail?: string): boolean {
    const accounts = e.accounts.flatMap((a) => accountSearchText(a, e.accounts));
    return matchesEveryWord(query, e.name, e.line, e.keywords ?? "", e.state ?? "", cloudEmail ?? "", ...accounts);
}
