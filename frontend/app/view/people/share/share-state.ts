// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The state of one share control: your people, who the thing is shared with, and the revoke that can still be taken back.
// It reads srv's table (never keeps a copy of its own), reads again on people:changed, and polls nothing.

import { batch, createEffect, createSignal, on, onCleanup, type Accessor } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { personName, type Person } from "../people-model";
import { getShareApi, type ShareTarget } from "./share-api";

/** How long a revoke shows its Undo. */
export const SHARE_UNDO_MS = 10_000;

export interface ShareState {
    people: Accessor<Person[]>;
    /** The person ids the thing is shared with now. */
    sharedIds: Accessor<ReadonlySet<string>>;
    /** The people the thing is shared with, in the order they were given it. */
    sharedPeople: Accessor<Person[]>;
    loaded: Accessor<boolean>;
    /** A line saying the last change failed, or null. */
    error: Accessor<string | null>;
    /** The person whose share was just revoked and can still be put back, or null. */
    undo: Accessor<Person | null>;
    toggle: (person: Person) => Promise<void>;
    restore: () => Promise<void>;
    dismissUndo: () => void;
}

/** Reads and changes who `target()` is shared with. Create it inside a component: it listens for changes until that unmounts. */
export function createShareState(target: Accessor<ShareTarget>): ShareState {
    const [people, setPeople] = createSignal<Person[]>([]);
    const [ids, setIds] = createSignal<readonly string[]>([]);
    const [loaded, setLoaded] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const [undo, setUndo] = createSignal<Person | null>(null);
    let undoTimer: ReturnType<typeof setTimeout> | undefined;
    let stale = 0;

    const fail = () => setError(t("people.share.error"));

    async function reload(): Promise<void> {
        const api = getShareApi();
        const asked = target();
        const mine = ++stale;
        try {
            const [list, shared] = await Promise.all([api.people(), api.sharedWith(asked)]);
            if (mine !== stale) return;
            batch(() => {
                setPeople(list);
                setIds(shared);
                setLoaded(true);
                setError(null);
            });
        } catch {
            if (mine === stale) fail();
        }
    }

    function dismissUndo(): void {
        clearTimeout(undoTimer);
        setUndo(null);
    }

    async function toggle(person: Person): Promise<void> {
        const api = getShareApi();
        const asked = target();
        try {
            if (ids().includes(person.person_id)) {
                await api.revoke(person.person_id, asked);
                clearTimeout(undoTimer);
                setUndo(person);
                undoTimer = setTimeout(() => setUndo(null), SHARE_UNDO_MS);
            } else {
                await api.grant(person.person_id, asked);
                if (undo()?.person_id === person.person_id) dismissUndo();
            }
            await reload();
        } catch {
            // Read again first: a read that works clears the failure line, and this one has to stay.
            await reload();
            fail();
        }
    }

    async function restore(): Promise<void> {
        const who = undo();
        if (!who) return;
        dismissUndo();
        try {
            await getShareApi().restore(who.person_id, target());
            await reload();
        } catch {
            fail();
        }
    }

    void reload();
    // The control stays mounted when its pane moves to another board, so it reads again for the new one (and drops the old one's Undo).
    createEffect(
        on(
            () => `${target().kind}|${target().ref}`,
            () => {
                dismissUndo();
                void reload();
            },
            { defer: true },
        ),
    );
    const stop = getShareApi().subscribe(() => void reload());
    onCleanup(() => {
        stop();
        clearTimeout(undoTimer);
        stale++;
    });

    return {
        people,
        sharedIds: () => new Set(ids()),
        sharedPeople: () => ids().map((id) => people().find((p) => p.person_id === id)).filter((p): p is Person => !!p),
        loaded,
        error,
        undo,
        toggle,
        restore,
        dismissUndo,
    };
}

/** The line that names a revoke and offers the Undo. */
export function stoppedLine(person: Person): string {
    return t("people.share.stopped", { name: personName(person) });
}
