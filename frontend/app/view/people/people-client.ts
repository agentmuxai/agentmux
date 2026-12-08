// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The People section's way to the store: the calls it makes and the event it listens to. The section and its store
// (people-store.ts) know only this interface; an RPC client maps it onto srv's people.* RPCs and the people:changed event,
// and the tests give it an in-memory one (people-fake-client.ts). Until a client is set the section says People is not
// available, never shows made-up data.

import type { Person, PersonDetail, ShareKind } from "./people-model";

export interface PeopleClient {
    list(): Promise<Person[]>;
    get(personId: string): Promise<PersonDetail>;
    /** Takes a share away. It can be put back for a short time (`restore`). */
    revoke(personId: string, kind: ShareKind, ref: string): Promise<boolean>;
    restore(personId: string, kind: ShareKind, ref: string): Promise<boolean>;
    /** Your own name for them; an empty one clears it. */
    rename(personId: string, nickname: string): Promise<boolean>;
    /** Unpairs and drops every share both ways. */
    remove(personId: string): Promise<boolean>;
    /** `from` becomes part of `into`; `split` is the undo of that. */
    merge(fromId: string, intoId: string): Promise<boolean>;
    split(fromId: string, intoId: string): Promise<boolean>;
    /** Calls back for every people:changed (no id: reload everything); returns the way to stop. */
    subscribe(handler: (personId?: string) => void): () => void;
}

let current: PeopleClient | null = null;
const listeners = new Set<() => void>();

/** The client in use, or null when this build has none (the section then says so). */
export function getPeopleClient(): PeopleClient | null {
    return current;
}

/** Sets the client (the app's startup, or a test's). Sections already open pick it up. */
export function setPeopleClient(client: PeopleClient | null): void {
    current = client;
    for (const listener of [...listeners]) listener();
}

/** Calls back when the client is set or removed. */
export function onPeopleClientChange(listener: () => void): () => void {
    listeners.add(listener);
    return () => listeners.delete(listener);
}
