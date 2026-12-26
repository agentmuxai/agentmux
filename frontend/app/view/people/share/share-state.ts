// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The state of one share control: your people, who the thing is shared with, and the revoke that can still be taken back.
// It reads srv's table (never keeps a copy of its own), reads again on people:changed, and polls nothing.

import { batch, createEffect, createSignal, on, onCleanup, type Accessor } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { onReconnectRefresh } from "@/app/store/domain-store";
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

const keyOf = (target: ShareTarget): string => `${target.kind}|${target.ref}`;

/** The revoke that can still be taken back: for SHARE_UNDO_MS, and on the thing it was made on. */
function createRevokeUndo(target: Accessor<ShareTarget>) {
    const [offered, setOffered] = createSignal<{ person: Person; target: ShareTarget } | null>(null);
    let timer: ReturnType<typeof setTimeout> | undefined;
    function dismiss(): void {
        clearTimeout(timer);
        setOffered(null);
    }
    function offer(person: Person, revokedOn: ShareTarget): void {
        // The control may have moved to another thing meanwhile; its panel does not offer this Undo.
        if (keyOf(target()) !== keyOf(revokedOn)) return;
        clearTimeout(timer);
        setOffered({ person, target: revokedOn });
        timer = setTimeout(() => setOffered(null), SHARE_UNDO_MS);
    }
    onCleanup(() => clearTimeout(timer));
    return { offered, offer, dismiss };
}

/** Reads and changes who `target()` is shared with. Create it inside a component: it listens for changes until that unmounts. */
export function createShareState(target: Accessor<ShareTarget>): ShareState {
    const [people, setPeople] = createSignal<Person[]>([]);
    const [ids, setIds] = createSignal<readonly string[]>([]);
    const [loaded, setLoaded] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const undo = createRevokeUndo(target);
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

    async function toggle(person: Person): Promise<void> {
        const api = getShareApi();
        const asked = target();
        try {
            if (ids().includes(person.person_id)) {
                await api.revoke(person.person_id, asked);
                undo.offer(person, asked);
            } else {
                await api.grant(person.person_id, asked);
                if (undo.offered()?.person.person_id === person.person_id) undo.dismiss();
            }
            await reload();
        } catch {
            // Read again first: a read that works clears the failure line, and this one has to stay.
            await reload();
            fail();
        }
    }

    async function restore(): Promise<void> {
        const revoked = undo.offered();
        if (!revoked) return;
        undo.dismiss();
        try {
            await getShareApi().restore(revoked.person.person_id, revoked.target);
            await reload();
        } catch {
            fail();
        }
    }

    void reload();
    // The control stays mounted when its pane moves to another board, so it reads again for the new one (and drops the old one's Undo).
    createEffect(
        on(
            () => keyOf(target()),
            () => {
                undo.dismiss();
                void reload();
            },
            { defer: true },
        ),
    );
    const stops = [getShareApi().subscribe(() => void reload()), onReconnectRefresh(() => void reload())];
    onCleanup(() => {
        for (const stop of stops) stop();
        stale++;
    });

    return {
        people,
        sharedIds: () => new Set(ids()),
        sharedPeople: () => ids().map((id) => people().find((p) => p.person_id === id)).filter((p): p is Person => !!p),
        loaded,
        error,
        undo: () => undo.offered()?.person ?? null,
        toggle,
        restore,
        dismissUndo: undo.dismiss,
    };
}

/** The line that names a revoke and offers the Undo. */
export function stoppedLine(person: Person): string {
    return t("people.share.stopped", { name: personName(person) });
}
