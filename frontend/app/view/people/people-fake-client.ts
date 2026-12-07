// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// An in-memory People client for the tests: the same calls as srv's store, with the same rules (a revoked share can be
// restored; a merge moves the shares and a split puts them back; a removed person takes their shares with them).

import type { PeopleClient } from "./people-client";
import type { Person, PersonDetail, Share } from "./people-model";

export interface FakePeople extends PeopleClient {
    /** What a person's page would read now. */
    sharesOf(personId: string): Share[];
    agentsOf(personId: string): string[];
    people(): Person[];
    /** Makes the next call of this name fail, with this message. */
    failNext(call: keyof PeopleClient, message: string): void;
    /** How many handlers are listening. */
    listeners(): number;
    /** Tells the listeners something changed (no id: everything). */
    changed(personId?: string): void;
}

export function person(over: Partial<Person> & { person_id: string }): Person {
    return { name: over.person_id, nickname: "", sources: ["lan"], added_ms: 1, you_share: 0, ...over };
}

export function share(over: Partial<Share> = {}): Share {
    return { kind: "kanban_board", ref: "board-1", mode: "read", granted_ms: 1, note: "", ...over };
}

/** What the fake keeps, and the small steps its calls are made of. */
class State {
    list: Person[];
    shares: Map<string, Share[]>;
    agents: Map<string, string[]>;
    revoked = new Map<string, Share>();
    merges = new Map<string, { person: Person; shares: Share[] }>();
    handlers = new Set<(personId?: string) => void>();
    failures = new Map<string, string>();

    constructor(initial: Person[], shares: Record<string, Share[]>, agents: Record<string, string[]>) {
        this.list = initial.map((p) => ({ ...p }));
        this.shares = new Map(Object.entries(shares).map(([id, s]) => [id, s.map((x) => ({ ...x }))]));
        this.agents = new Map(Object.entries(agents));
        for (const p of this.list) this.count(p.person_id);
    }

    sharesOf = (id: string): Share[] => {
        if (!this.shares.has(id)) this.shares.set(id, []);
        return this.shares.get(id)!;
    };

    count(id: string): void {
        const at = this.list.findIndex((p) => p.person_id === id);
        if (at >= 0) this.list[at] = { ...this.list[at], you_share: this.sharesOf(id).length };
    }

    changed = (personId?: string): void => this.handlers.forEach((h) => h(personId));

    guard(call: string): void {
        const message = this.failures.get(call);
        if (message === undefined) return;
        this.failures.delete(call);
        throw new Error(message);
    }
}

const keyOf = (id: string, kind: string, ref: string) => `${id}|${kind}|${ref}`;

/** The calls about what is shared with a person. */
function shareCalls(s: State): Pick<PeopleClient, "get" | "revoke" | "restore"> {
    return {
        async get(id): Promise<PersonDetail> {
            s.guard("get");
            const found = s.list.find((p) => p.person_id === id);
            if (!found) throw new Error("that person was not found");
            return { person: { ...found }, shares: s.sharesOf(id).map((x) => ({ ...x })), agents: [...(s.agents.get(id) ?? [])] };
        },
        async revoke(id, kind, ref) {
            s.guard("revoke");
            const at = s.sharesOf(id).findIndex((x) => x.kind === kind && x.ref === ref);
            if (at < 0) return false;
            const [gone] = s.sharesOf(id).splice(at, 1);
            s.revoked.set(keyOf(id, kind, ref), gone);
            s.count(id);
            s.changed(id);
            return true;
        },
        async restore(id, kind, ref) {
            s.guard("restore");
            const back = s.revoked.get(keyOf(id, kind, ref));
            if (!back) return false;
            s.revoked.delete(keyOf(id, kind, ref));
            s.shares.set(id, [...s.sharesOf(id), back]);
            s.count(id);
            s.changed(id);
            return true;
        },
    };
}

/** The calls about the people themselves. */
function personCalls(s: State): Pick<PeopleClient, "list" | "rename" | "remove" | "merge" | "split"> {
    return {
        async list() {
            s.guard("list");
            return s.list.map((p) => ({ ...p }));
        },
        async rename(id, nickname) {
            s.guard("rename");
            const at = s.list.findIndex((p) => p.person_id === id);
            if (at < 0) return false;
            s.list[at] = { ...s.list[at], nickname: nickname.trim() };
            s.changed(id);
            return true;
        },
        async remove(id) {
            s.guard("remove");
            const had = s.list.some((p) => p.person_id === id);
            s.list = s.list.filter((p) => p.person_id !== id);
            s.shares.delete(id);
            s.changed();
            return had;
        },
        async merge(fromId, intoId) {
            s.guard("merge");
            const from = s.list.find((p) => p.person_id === fromId);
            if (!from || fromId === intoId || !s.list.some((p) => p.person_id === intoId)) return false;
            s.merges.set(`${fromId}|${intoId}`, { person: from, shares: s.sharesOf(fromId) });
            s.shares.set(intoId, [...s.sharesOf(intoId), ...s.sharesOf(fromId)]);
            s.shares.delete(fromId);
            s.list = s.list.filter((p) => p.person_id !== fromId);
            s.count(intoId);
            s.changed();
            return true;
        },
        async split(fromId, intoId) {
            s.guard("split");
            const was = s.merges.get(`${fromId}|${intoId}`);
            if (!was) return false;
            s.merges.delete(`${fromId}|${intoId}`);
            s.list = [...s.list, was.person];
            s.shares.set(fromId, was.shares);
            s.shares.set(intoId, s.sharesOf(intoId).filter((x) => !was.shares.includes(x)));
            s.count(fromId);
            s.count(intoId);
            s.changed();
            return true;
        },
    };
}

export function createFakePeople(initial: Person[], shares: Record<string, Share[]> = {}, agents: Record<string, string[]> = {}): FakePeople {
    const s = new State(initial, shares, agents);
    return {
        ...shareCalls(s),
        ...personCalls(s),
        subscribe(handler) {
            s.handlers.add(handler);
            return () => s.handlers.delete(handler);
        },
        sharesOf: s.sharesOf,
        agentsOf: (id) => s.agents.get(id) ?? [],
        people: () => s.list,
        failNext: (call, message) => s.failures.set(call, message),
        listeners: () => s.handlers.size,
        changed: s.changed,
    };
}
