// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What a person does to the conversations themselves: start one, add or remove a member, leave, mute. Each is one call to the
// store and then a fresh list (the store also pushes chat:changed, so another pane of the window follows). A refusal (a name
// taken, a person that cannot be sealed to) comes back as the reason to show; the pane never guesses at one.

import { agentRoster } from "@/app/store/agent-names";
import { ChatRefusal, getChatClient, type ChatClient, type ChatCreateRequest } from "./chat-client";
import { principalKeyOf, type ChatConversation, type ChatPerson, type ChatPrincipal } from "./chat-model";
import { chatSelf, reloadChat } from "./chat-store";

// Each side names the other's field (as undefined) so `result.refused` reads on either: this project's compiler settings do not narrow on `ok`.
export type ActionResult<T = void> = { ok: true; value: T; refused?: undefined } | { ok: false; refused: string; value?: undefined };

async function act<T>(run: (client: ChatClient) => Promise<T>): Promise<ActionResult<T>> {
    const client = getChatClient();
    if (!client) return { ok: false, refused: "unavailable" };
    try {
        const value = await run(client);
        reloadChat();
        return { ok: true, value };
    } catch (e) {
        return { ok: false, refused: e instanceof ChatRefusal ? e.message : "failed" };
    }
}

/** Makes a conversation; the answer holds it, so the pane can open it. */
export function createConversation(request: ChatCreateRequest): Promise<ActionResult<ChatConversation>> {
    return act((c) => c.create(request));
}

export function addMember(conversation: string, member: ChatPrincipal): Promise<ActionResult<ChatConversation>> {
    return act((c) => c.addMember(conversation, member));
}

export function removeMember(conversation: string, member: ChatPrincipal): Promise<ActionResult<ChatConversation | null>> {
    return act((c) => c.removeMember(conversation, principalKeyOf(member)));
}

/** The signed-in person leaves: the conversation is gone for them. */
export function leaveConversation(conversation: string): Promise<ActionResult<ChatConversation | null>> {
    const me = chatSelf();
    if (!me) return Promise.resolve({ ok: false, refused: "unavailable" });
    return removeMember(conversation, me);
}

export function setMuted(conversation: string, muted: boolean): Promise<ActionResult<ChatConversation>> {
    return act((c) => c.setMuted(conversation, muted));
}

/** Stops showing this person's or agent's messages folded in. A block is the signed-in person's own: nobody is told. */
export function blockPrincipal(principal: ChatPrincipal): Promise<ActionResult> {
    return act((c) => c.block(principalKeyOf(principal)));
}

export function unblockPrincipal(principal: ChatPrincipal): Promise<ActionResult> {
    return act((c) => c.unblock(principalKeyOf(principal)));
}

/** The keys (`kind:id`) of who is blocked, or none when they cannot be read. */
export async function loadBlockedKeys(): Promise<Set<string>> {
    try {
        return new Set(((await getChatClient()?.blocked()) ?? []).map(principalKeyOf));
    } catch {
        return new Set();
    }
}

/** The people of paired machines, or none when they cannot be read (the picker then offers the agents alone). */
export async function loadChatPeople(): Promise<ChatPerson[]> {
    try {
        return (await getChatClient()?.people()) ?? [];
    } catch {
        return [];
    }
}

/** Someone who may be put in a conversation, and why not when they cannot. */
export interface Candidate {
    principal: ChatPrincipal;
    /** Their machine is not on the network now (shown, still addable). */
    offline: boolean;
    /** Why they cannot be added, when they cannot. */
    blocked?: "no-code";
}

/** The agents of this machine: the others in a conversation are named by the agent's route name, lower case. */
export function agentCandidates(): Candidate[] {
    return agentRoster()
        .map((a) => {
            const id = (a.slug || a.id || "").trim().toLowerCase();
            return { principal: { kind: "agent" as const, id, name: a.name?.trim() || id }, offline: false };
        })
        .filter((c) => c.principal.id !== "")
        .sort((a, b) => a.principal.name.localeCompare(b.principal.name));
}

/** Everyone who may be picked: the agents, then the people of paired machines, minus those already in (and the person themselves). */
export function candidatesFor(people: readonly ChatPerson[], taken: readonly ChatPrincipal[]): Candidate[] {
    const out = new Set([...taken.map(principalKeyOf), ...(chatSelf() ? [principalKeyOf(chatSelf()!)] : [])]);
    const agents = agentCandidates();
    const remote: Candidate[] = people
        .map((p) => ({ principal: p.principal, offline: !p.reachable, ...(p.can_chat ? {} : { blocked: "no-code" as const }) }))
        .sort((a, b) => a.principal.name.localeCompare(b.principal.name));
    return [...agents, ...remote].filter((c) => !out.has(principalKeyOf(c.principal)));
}

/** What a conversation needs before Create is on: a direct message has one other, a group two or more, a channel a name. */
export function createProblem(kind: ChatCreateRequest["kind"], name: string, picked: readonly ChatPrincipal[]): "name" | "one" | "two" | null {
    if (kind === "channel") return name.trim() === "" ? "name" : null;
    if (kind === "dm") return picked.length === 1 ? null : "one";
    return picked.length >= 2 ? null : "two";
}
