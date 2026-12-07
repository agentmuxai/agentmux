// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the People section and a person's page show. These follow the types the store's RPC returns (people.list, people.get),
// and a client (people-client.ts) maps the wire onto them, so a change of the wire is one file.

/** How a person reaches you: on the LAN (paired), or as a teammate on AgentMux Cloud. */
export type PersonSource = "lan" | "cloud";

export type ShareKind = "kanban_board" | "audit_agents" | "editor_path" | "atlas" | "agent_message";
export type ShareMode = "read" | "write" | "co-edit" | "message";

/** One of your people, as the section lists them. */
export interface Person {
    /** `acct:…` when they are signed in, `loc:…` when they are not. */
    person_id: string;
    /** The name their machine claims. */
    name: string;
    /** Your own name for them; empty when you have not set one. Never sent to them. */
    nickname: string;
    sources: string[];
    added_ms: number;
    /** How many things you share with them now. */
    you_share: number;
}

/** One thing shared with a person. */
export interface Share {
    kind: ShareKind;
    /** A board id, an agent uid, a canonical path (a folder ends in `/`), or `*` (the whole Atlas). */
    ref: string;
    mode: ShareMode;
    granted_ms: number;
    note: string;
}

export interface PersonDetail {
    person: Person;
    shares: Share[];
    /** The agents of yours they may message, by agent uid. */
    agents: string[];
}

/** The name you see for a person: your own name for them, else the one their machine claims. */
export function personName(person: Pick<Person, "name" | "nickname">): string {
    return person.nickname.trim() || person.name;
}

/** The one-letter face of a person with no picture. */
export function initialOf(person: Pick<Person, "name" | "nickname">): string {
    const first = [...personName(person).trim()][0];
    return first ? first.toUpperCase() : "?";
}

/** The trust chips of a person, one for each way they reach you: Paired (LAN) and Teammate (AgentMux Cloud). */
export function trustChips(person: Pick<Person, "sources">): ("paired" | "teammate")[] {
    const chips: ("paired" | "teammate")[] = [];
    if (person.sources.includes("lan")) chips.push("paired");
    if (person.sources.includes("cloud")) chips.push("teammate");
    return chips;
}

/** A key that names one share of one person. */
export function shareKey(personId: string, share: Pick<Share, "kind" | "ref">): string {
    return `${personId}\u0000${share.kind}\u0000${share.ref}`;
}

/** People who match what was typed in the filter: by your name for them, their name, or their id. */
export function filterPeople(people: readonly Person[], query: string): Person[] {
    const needle = query.trim().toLowerCase();
    const sorted = people.slice().sort((a, b) => personName(a).localeCompare(personName(b)));
    if (!needle) return sorted;
    return sorted.filter((p) => [p.nickname, p.name, p.person_id].some((s) => s.toLowerCase().includes(needle)));
}
