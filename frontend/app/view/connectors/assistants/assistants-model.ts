// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the Assistants section of Connectors keeps: the list of connected assistants (read from AgentMux Cloud through srv,
// which holds the person's sign-in) and the changes the person makes (pause, resume, end, scopes). The section is the
// person's window: srv takes these commands from it alone, so the widening of a connection (a scope switched on) is the
// person's click here and nowhere else (docs/specs/SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP_2026_12_15.md, D4 and D7).

import { createEffect, createSignal, onCleanup, type Accessor } from "solid-js";
import { createStore, reconcile } from "solid-js/store";

import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { AssistantList } from "@/types/rpc/AssistantList";

/** How often the list is read again while the section is shown: Cloud answers each read, so this is not fast. */
const ASSISTANTS_REFRESH_MS = 20_000;
/** ...and while the connect card waits for an assistant's sign-in to arrive. */
const ASSISTANTS_WATCH_MS = 3_000;

/** The things a connection can be allowed to do, in the order they are shown, with the words for each. */
export const ASSISTANT_SCOPES: readonly { id: string; label: () => string; tip: () => string; only?: readonly string[] }[] = [
    { id: "tasks", label: () => t("connectors.assistants.scope.tasks"), tip: () => t("connectors.assistants.scope.tasks.tip") },
    { id: "tasks:write", label: () => t("connectors.assistants.scope.tasksWrite"), tip: () => t("connectors.assistants.scope.tasksWrite.tip") },
    { id: "memory:own", label: () => t("connectors.assistants.scope.memoryOwn"), tip: () => t("connectors.assistants.scope.memoryOwn.tip") },
    { id: "memory:brief", label: () => t("connectors.assistants.scope.memoryBrief"), tip: () => t("connectors.assistants.scope.memoryBrief.tip") },
    { id: "message:leader", label: () => t("connectors.assistants.scope.messageLeader"), tip: () => t("connectors.assistants.scope.messageLeader.tip") },
    { id: "status", label: () => t("connectors.assistants.scope.status"), tip: () => t("connectors.assistants.scope.status.tip") },
    // Off until the person switches it on; offered only for the vendors whose terms were checked for it (the same rule AgentMux Cloud applies).
    { id: "dreams:propose", label: () => t("connectors.assistants.scope.dreams"), tip: () => t("connectors.assistants.scope.dreams.tip"), only: ["claude"] },
];

/** The switches a connection of this vendor is offered. */
export function scopesOfferedTo(vendor: string): typeof ASSISTANT_SCOPES {
    return ASSISTANT_SCOPES.filter((s) => !s.only || s.only.includes(vendor));
}

/** The words for a scope id; an id this build does not know is shown as it is. */
export function scopeLabel(id: string): string {
    return ASSISTANT_SCOPES.find((s) => s.id === id)?.label() ?? id;
}

/** One line for the row: what the connection may do, in the same order as the switches. */
export function permissionsLine(scopes: readonly string[]): string {
    if (scopes.length === 0) return t("connectors.assistants.permissions.none");
    const known = ASSISTANT_SCOPES.map((s) => s.id).filter((id) => scopes.includes(id));
    const rest = scopes.filter((id) => !known.includes(id));
    return t("connectors.assistants.permissions", { what: [...known, ...rest].map(scopeLabel).join(", ") });
}

/** The scopes after one is switched on or off, in the shown order, each once. */
export function scopesWith(current: readonly string[], id: string, on: boolean): string[] {
    const next = new Set(current);
    if (on) next.add(id);
    else next.delete(id);
    const known = ASSISTANT_SCOPES.map((s) => s.id).filter((s) => next.has(s));
    // What this build does not know about stays as the connection has it.
    return [...known, ...[...next].filter((s) => !known.includes(s))];
}

/** How long ago, as a short label ("5m", "3h", "2d"), from the seconds since 1970 Cloud gives. */
export function ageOf(sinceSec: number, nowMs: number): string {
    const s = Math.max(0, Math.floor(nowMs / 1000 - sinceSec));
    if (s < 60) return `${s}s`;
    if (s < 3600) return `${Math.floor(s / 60)}m`;
    if (s < 48 * 3600) return `${Math.floor(s / 3600)}h`;
    return `${Math.floor(s / 86400)}d`;
}

/** The one line about the assistant brief. Nothing when it has not changed and it was served.
 *  Never the brief's content. `changed_at` is milliseconds. */
export function briefStatus(brief: { changed_at: number | null; served: boolean; why_not: string | null }): string | null {
    const parts: string[] = [];
    if (brief.changed_at != null) {
        parts.push(t("connectors.assistants.briefChanged", { when: clockOf(Math.floor(brief.changed_at / 1000)) }));
    }
    if (!brief.served && brief.why_not) {
        const text = brief.why_not.trim();
        if (text) {
            const sentence = text.charAt(0).toLocaleUpperCase() + text.slice(1);
            const ended = sentence.endsWith(".") || sentence.endsWith("!") || sentence.endsWith("?");
            parts.push(ended ? sentence : `${sentence}.`);
        }
    }
    return parts.length ? parts.join(" ") : null;
}

/** A local clock time ("2026-12-17 14:05"), from the seconds since 1970 Cloud gives. */
export function clockOf(sinceSec: number): string {
    const d = new Date(sinceSec * 1000);
    const p = (n: number) => String(n).padStart(2, "0");
    return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

/** Connected, and the assistant has never called: the vendor has not finished, so the row says it is waiting. */
export function waitingForAssistant(row: { status: string; last_used_at: number | null }): boolean {
    return row.status === "active" && row.last_used_at == null;
}

/** Which computer answers the connection's calls. */
export function answersLine(row: { answers: string; answers_on: string }): string {
    if (row.answers === "here") return t("connectors.assistants.answers.here");
    if (row.answers === "this_computer") return t("connectors.assistants.answers.thisComputer");
    if (row.answers === "none") return t("connectors.assistants.answers.none");
    return row.answers_on
        ? t("connectors.assistants.answers.elsewhere", { name: row.answers_on })
        : t("connectors.assistants.answers.unnamed");
}

/** What srv answered, without its code ("UNAVAILABLE: sign in to ..." reads "sign in to ..."). */
export function plainError(e: unknown): string {
    const raw = e instanceof Error ? e.message : String(e);
    return raw.replace(/^Error:\s*/, "").replace(/^[A-Z_]{4,}:\s*/, "");
}

export interface AssistantsModel {
    list: Accessor<AssistantList | null>;
    error: Accessor<string>;
    /** The connection being changed now, or empty. */
    busy: Accessor<string>;
    /** Whether a connection's controls are off: it is being changed, or the list read after its change has not come back. */
    held: (id: string) => boolean;
    /** Bump when the person presses Refresh, so what hangs off a row (the tally) reads again too. Timer and shown-again reads do not bump it. */
    refreshEpoch: Accessor<number>;
    refresh: () => Promise<void>;
    /** Each change answers whether it was made; when it was not, `error()` says why and stays until the next change. */
    pause: (id: string) => Promise<boolean>;
    resume: (id: string) => Promise<boolean>;
    revoke: (id: string) => Promise<boolean>;
    dismiss: (id: string) => Promise<boolean>;
    /** Makes this computer the one that answers the connection's calls. */
    answerHere: (id: string) => Promise<boolean>;
    setScopes: (id: string, scopes: string[]) => Promise<boolean>;
    /** Marks the board of a public-only assistant as holding public work only (the person's), or takes the mark away. */
    setPublic: (id: string, on: boolean) => Promise<boolean>;
    /** Chooses which of this computer's leader agents receives its messages and may answer it. */
    setLeader: (id: string, leader: string) => Promise<boolean>;
}

/**
 * The list while `visible()`, read at once and then on a timer (quick while `watching()`: the connect card waits for a
 * sign-in to arrive), and the person's changes to it. Call inside a component.
 */
export function createAssistantsModel(visible: () => boolean, watching: () => boolean = () => false): AssistantsModel {
    // A store keyed by id: a row read again is the same row, so what the person has open on it (its scopes, a confirm)
    // stays open when the list is refreshed.
    const [shown, setShown] = createStore<{ list: AssistantList | null }>({ list: null });
    const [error, setError] = createSignal("");
    const [busy, setBusy] = createSignal("");
    // The rows whose change went through but whose list could not be read after it: what is on screen for them is the
    // list as it was, so their controls stay off until a read succeeds.
    const [unread, setUnread] = createSignal<string[]>([]);
    const [refreshEpoch, setRefreshEpoch] = createSignal(0);

    // Only the read that started last may show its answer: one that began before a change and lands after it holds the
    // list as it was, and would put the old scopes back on screen. A read answers its number: the list on screen is at least
    // as new as it once `shownRead` has reached that number.
    let latestRead = 0;
    let shownRead = 0;
    const read = async (wake: boolean): Promise<number> => {
        const mine = ++latestRead;
        try {
            const next = await RpcApi.ListAssistantsCommand(TabRpcClient, wake ? { refresh: true } : null);
            if (mine !== latestRead) return mine;
            shownRead = mine;
            setShown("list", reconcile(next, { key: "id" }));
            setUnread([]);
            setError("");
        } catch (e) {
            if (mine === latestRead) setError(plainError(e));
        }
        return mine;
    };

    createEffect(() => {
        if (!visible()) return;
        void read(false);
        // A change reads the list itself when it is done: a poll that began inside it would land on the list as it was.
        const timer = window.setInterval(() => { if (busy() === "") void read(false); }, watching() ? ASSISTANTS_WATCH_MS : ASSISTANTS_REFRESH_MS);
        onCleanup(() => window.clearInterval(timer));
    });

    // A change, then the list again with a wake, so the computer's gate holds what the person just set. The row stays busy
    // until that read has landed: a switch built from the row on screen must not be sent while the row still shows the
    // list as it was. The reason a change failed is shown after that read: a read that succeeds clears the error, and
    // must not clear this one.
    const change = async (id: string, run: () => Promise<unknown>): Promise<boolean> => {
        setBusy(id);
        setError("");
        let failure = "";
        try {
            try {
                await run();
            } catch (e) {
                failure = plainError(e);
            }
            const mine = await read(true);
            if (shownRead < mine) setUnread((rows) => [...rows, id]);
        } finally {
            setBusy("");
        }
        if (failure) setError(failure);
        return !failure;
    };
    const act = (action: string) => (id: string) => change(id, () => RpcApi.AssistantActCommand(TabRpcClient, { id, action }));

    return {
        list: () => shown.list,
        error,
        busy,
        held: (id) => busy() === id || unread().includes(id),
        refreshEpoch,
        refresh: () => {
            setRefreshEpoch((n) => n + 1);
            return read(true).then(() => {});
        },
        pause: act("pause"),
        resume: act("resume"),
        revoke: act("revoke"),
        dismiss: act("dismiss"),
        answerHere: act("answer_here"),
        setPublic: (id, on) => act(on ? "public" : "private")(id),
        setLeader: (id, leader) => change(id, () => RpcApi.AssistantActCommand(TabRpcClient, { id, action: "leader", leader })),
        setScopes: (id, scopes) => change(id, () => RpcApi.AssistantScopesCommand(TabRpcClient, { id, scopes })),
    };
}
