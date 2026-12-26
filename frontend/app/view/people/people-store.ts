// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The one store of the People section, shared by every People pane in the window: the people, each person's page as it was
// last read, and the short-lived things that can still be taken back (a revoked share, a merge). It listens to people:changed
// once while any pane holds it, and polls nothing.

import { batch, createSignal } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { onReconnectRefresh } from "@/app/store/domain-store";
import { getPeopleClient, onPeopleClientChange, type PeopleClient } from "./people-client";
import { shareKey, type Person, type PersonDetail, type Share } from "./people-model";

/** How long a revoked share or a merge shows its Undo. */
export const UNDO_MS = 10_000;

export type PeopleStatus = "loading" | "ready" | "error" | "unavailable";

/** What became of an action: done, turned down (the reason is shown), or nothing done because the entry is not what the page showed. */
export type Outcome = "done" | "failed" | "stale";

const [status, setStatus] = createSignal<PeopleStatus>("loading");
const [people, setPeople] = createSignal<Person[]>([]);
const [details, setDetails] = createSignal<Record<string, PersonDetail>>({});
const [detailFailed, setDetailFailed] = createSignal<Record<string, boolean>>({});
const [revoked, setRevoked] = createSignal<Record<string, Share>>({});
const [merged, setMerged] = createSignal<{ from: string; into: string; name: string } | null>(null);
const [notice, setNotice] = createSignal<string | null>(null);
const [stale, setStale] = createSignal<string | null>(null);

export const peopleStatus = status;
export const peopleList = people;
export const peopleNotice = notice;
/** Said over the list after an action found its entry changed, or null. */
export const peopleStale = stale;
/** The merge that can still be taken back, or null. */
export const lastMerge = merged;

const timers = new Map<string, ReturnType<typeof setTimeout>>();
/** The people whose page was asked for: read again on a change, also while there is nothing to show of one. */
const asked = new Set<string>();
let holders = 0;
let unsubscribe: (() => void) | null = null;
let offClient: (() => void) | null = null;

export function personById(id: string | null): Person | undefined {
    return id ? people().find((p) => p.person_id === id) : undefined;
}

/** A person's page as it was last read, or undefined until it has been. */
export function detailOf(id: string): PersonDetail | undefined {
    return details()[id];
}

export function detailFailedFor(id: string): boolean {
    return detailFailed()[id] === true;
}

/** A person's shares as the page lists them: the ones now, and the ones just revoked (still showing their Undo). */
export function shareRows(id: string): { share: Share; revoked: boolean }[] {
    const now = (details()[id]?.shares ?? []).map((share) => ({ share, revoked: false }));
    const gone = Object.entries(revoked())
        .filter(([key]) => key.startsWith(`${id}\u0000`))
        .map(([, share]) => ({ share, revoked: true }));
    return [...now, ...gone].sort((a, b) => a.share.granted_ms - b.share.granted_ms || a.share.ref.localeCompare(b.share.ref));
}

export function clearNotice(): void {
    setNotice(null);
}

export function clearStale(): void {
    setStale(null);
}

/** Says that nothing was done, and reads the list again: the page that asked goes back to it. */
async function outdated(message: string): Promise<Outcome> {
    setStale(message);
    await refresh();
    return "stale";
}

function failed(e: unknown): void {
    setNotice(e instanceof Error ? e.message : String(e));
}

export async function loadDetail(id: string): Promise<void> {
    const client = getPeopleClient();
    if (!client) return;
    asked.add(id);
    try {
        const detail = await client.get(id);
        batch(() => {
            setDetails((all) => ({ ...all, [id]: detail }));
            setDetailFailed((all) => ({ ...all, [id]: false }));
        });
    } catch {
        setDetailFailed((all) => ({ ...all, [id]: true }));
    }
}

async function refresh(): Promise<void> {
    const client = getPeopleClient();
    if (!client) {
        setStatus("unavailable");
        return;
    }
    try {
        const list = await client.list();
        const listed = new Set(list.map((p) => p.person_id));
        const gone = people().filter((p) => !listed.has(p.person_id));
        batch(() => {
            // An entry that left the list is not shown from what was read of it before.
            if (gone.length > 0) setDetails((all) => Object.fromEntries(Object.entries(all).filter(([id]) => !gone.some((p) => p.person_id === id))));
            setPeople(list);
            setStatus("ready");
        });
    } catch {
        // A list that was read stays on screen; a first read that failed says so.
        if (people().length === 0) setStatus("error");
    }
}

/** Reads the people again (the section's Retry). */
export function reloadPeople(): Promise<void> {
    setStatus("loading");
    return refresh();
}

function onChanged(personId?: string): void {
    void refresh();
    const pages = [...asked];
    for (const id of personId ? pages.filter((l) => l === personId) : pages) void loadDetail(id);
}

function connect(): void {
    unsubscribe?.();
    unsubscribe = null;
    const client = getPeopleClient();
    if (!client) {
        setStatus("unavailable");
        return;
    }
    unsubscribe = client.subscribe(onChanged);
    void refresh();
}

/** A pane holds the store while it shows; the last to let go stops the listening. Returns the way to let go. */
export function retainPeople(): () => void {
    holders += 1;
    if (holders === 1) {
        connect();
        const stops = [onPeopleClientChange(connect), onReconnectRefresh(() => onChanged())];
        offClient = () => stops.forEach((stop) => stop());
    }
    let released = false;
    return () => {
        if (released) return;
        released = true;
        holders -= 1;
        if (holders === 0) {
            unsubscribe?.();
            unsubscribe = null;
            offClient?.();
            offClient = null;
        }
    };
}

function after(key: string, ms: number, run: () => void): void {
    clearTimeout(timers.get(key));
    timers.set(
        key,
        setTimeout(() => {
            timers.delete(key);
            run();
        }, ms),
    );
}

/** Takes a share away at once, with no confirm (it only takes away), and leaves its Undo for UNDO_MS. */
export async function revokeShare(personId: string, share: Share): Promise<Outcome> {
    const key = shareKey(personId, share);
    const outcome = await act((c) => c.revoke(personId, share.kind, share.ref));
    if (outcome !== "done") return outcome;
    setRevoked((all) => ({ ...all, [key]: share }));
    after(key, UNDO_MS, () => {
        setRevoked(({ [key]: _gone, ...rest }) => rest);
    });
    await loadDetail(personId);
    return outcome;
}

export async function undoRevoke(personId: string, share: Share): Promise<void> {
    const client = getPeopleClient();
    if (!client) return;
    const key = shareKey(personId, share);
    try {
        if (!(await client.restore(personId, share.kind, share.ref))) {
            setNotice(t("people.notice.restoreLate"));
            return;
        }
    } catch (e) {
        failed(e);
        return;
    }
    clearTimeout(timers.get(key));
    timers.delete(key);
    setRevoked(({ [key]: _gone, ...rest }) => rest);
    await loadDetail(personId);
}

async function act(call: (client: PeopleClient) => Promise<boolean>, nothing = "people.notice.entryChanged"): Promise<Outcome> {
    const client = getPeopleClient();
    if (!client) return "failed";
    setStale(null);
    try {
        if (await call(client)) return "done";
    } catch (e) {
        failed(e);
        return "failed";
    }
    return outdated(t(nothing));
}

/** Your own name for them; an empty one clears it. */
export async function renamePerson(personId: string, nickname: string): Promise<Outcome> {
    const outcome = await act((c) => c.rename(personId, nickname));
    if (outcome === "done") await Promise.all([refresh(), loadDetail(personId)]);
    return outcome;
}

/** Removes a person and everything shared with them, both ways. */
export async function removePerson(personId: string): Promise<Outcome> {
    const outcome = await act((c) => c.remove(personId), "people.notice.notRemoved");
    if (outcome === "done") {
        setDetails(({ [personId]: _gone, ...rest }) => rest);
        await refresh();
    }
    return outcome;
}

/** Makes `fromId` part of `intoId`; the merge can be taken back for UNDO_MS. */
export async function mergePeople(fromId: string, intoId: string): Promise<Outcome> {
    const name = personById(fromId)?.nickname || personById(fromId)?.name || fromId;
    const outcome = await act((c) => c.merge(fromId, intoId));
    if (outcome !== "done") return outcome;
    setDetails(({ [fromId]: _gone, ...rest }) => rest);
    setMerged({ from: fromId, into: intoId, name });
    after("merge", UNDO_MS, () => setMerged(null));
    await Promise.all([refresh(), loadDetail(intoId)]);
    return outcome;
}

export async function undoMerge(): Promise<void> {
    const m = merged();
    if (!m) return;
    const outcome = await act((c) => c.split(m.from, m.into));
    clearTimeout(timers.get("merge"));
    timers.delete("merge");
    setMerged(null);
    if (outcome === "done") await Promise.all([refresh(), loadDetail(m.into)]);
}

/** Forgets everything (a test's tidy-up). */
export function resetPeopleStore(): void {
    for (const t of timers.values()) clearTimeout(t);
    timers.clear();
    asked.clear();
    unsubscribe?.();
    offClient?.();
    unsubscribe = null;
    offClient = null;
    holders = 0;
    batch(() => {
        setStatus("loading");
        setPeople([]);
        setDetails({});
        setDetailFailed({});
        setRevoked({});
        setMerged(null);
        setNotice(null);
        setStale(null);
    });
}
