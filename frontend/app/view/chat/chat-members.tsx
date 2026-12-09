// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The members of one conversation, under its head: who is in it, add someone, remove someone, block someone (or take the block off),
// leave, and mute. A remove, a block or a leave asks inside this panel (a panel in the row or under the buttons, never over the window) and does nothing until it is confirmed.
// What srv refuses (only the owner may remove) is shown as it said it. A conversation a system makes (a repository's channel) has
// its members from that system: only mute is offered.

import { createEffect, createMemo, createSignal, For, onMount, Show, type JSX } from "solid-js";
import { Button, CloseButton, ConfirmPanel, Field, Notice, Switch, Tag } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { followAgentNames } from "@/app/store/agent-names";
import { addMember, blockPrincipal, candidatesFor, leaveConversation, loadBlockedKeys, loadChatPeople, removeMember, setMuted, unblockPrincipal } from "./chat-conversations";
import { principalKeyOf, type ChatConversation, type ChatMember, type ChatPerson, type ChatPrincipal } from "./chat-model";
import { MemberPicker } from "./chat-picker";
import { chatSelf } from "./chat-store";

export interface ChatMembersProps {
    conversation: ChatConversation;
    onClose: () => void;
}

interface MemberRowProps {
    member: ChatMember;
    isSelf: boolean;
    canRemove: boolean;
    blocked: boolean;
    onRemove: (member: ChatMember) => Promise<void>;
    onBlock: (member: ChatMember) => Promise<void>;
    onUnblock: (member: ChatMember) => Promise<void>;
}

/** Brings a question that has just opened into view: the panel scrolls, so a row near its bottom would otherwise ask out of sight. */
function showWhen(open: () => boolean, element: () => HTMLElement | undefined): void {
    createEffect(() => {
        if (open()) queueMicrotask(() => element()?.scrollIntoView?.({ block: "nearest" }));
    });
}

/** One member: the name, who owns, a Remove for the owner to use, a Block (or Unblock) for anyone but you, and the panels that ask before either. */
function MemberRow(props: MemberRowProps): JSX.Element {
    const [asking, setAsking] = createSignal(false);
    const [askingBlock, setAskingBlock] = createSignal(false);
    const name = () => props.member.principal.name;
    let item: HTMLLIElement | undefined;
    showWhen(() => asking() || askingBlock(), () => item);
    return (
        <li class="chat-members-item" ref={item}>
            <div class="chat-members-row">
                <span class="chat-members-name">{props.isSelf ? t("chat.timeline.you") : name()}</span>
                <Show when={props.member.role === "owner"}>
                    <Tag size="xs">{t("chat.members.owner")}</Tag>
                </Show>
                <Show when={props.blocked}>
                    <Tag size="xs">{t("chat.members.blocked")}</Tag>
                </Show>
                <Show when={!props.isSelf}>
                    <Show
                        when={props.blocked}
                        fallback={
                            <Button density="compact" onClick={() => setAskingBlock(true)}>
                                {t("chat.members.block")}
                            </Button>
                        }
                    >
                        <Button density="compact" onClick={() => props.onUnblock(props.member)}>
                            {t("chat.members.unblock")}
                        </Button>
                    </Show>
                </Show>
                <Show when={props.canRemove}>
                    <Button density="compact" onClick={() => setAsking(true)}>
                        {t("chat.members.remove")}
                    </Button>
                </Show>
            </div>
            <Show when={askingBlock()}>
                <ConfirmPanel
                    title={t("chat.members.blockAsk", { name: name() })}
                    confirmLabel={t("chat.members.block")}
                    cancelLabel={t("chat.members.cancel")}
                    onConfirm={async () => {
                        await props.onBlock(props.member);
                        setAskingBlock(false);
                    }}
                    onCancel={() => setAskingBlock(false)}
                >
                    {t("chat.members.blockBody")}
                </ConfirmPanel>
            </Show>
            <Show when={asking()}>
                <ConfirmPanel
                    title={t("chat.members.removeAsk", { name: name() })}
                    confirmLabel={t("chat.members.remove")}
                    cancelLabel={t("chat.members.cancel")}
                    destructive
                    onConfirm={() => props.onRemove(props.member)}
                    onCancel={() => setAsking(false)}
                >
                    {t("chat.members.removeBody")}
                </ConfirmPanel>
            </Show>
        </li>
    );
}

/** Leave, and the panel that asks first. */
function LeaveSection(props: { name: string; onLeave: () => Promise<void> }): JSX.Element {
    const [asking, setAsking] = createSignal(false);
    let section: HTMLDivElement | undefined;
    showWhen(asking, () => section);
    return (
        <div class="chat-members-leave" ref={section}>
            <Button tone="danger" icon="right-from-bracket" onClick={() => setAsking(true)}>
                {t("chat.members.leave")}
            </Button>
            <Show when={asking()}>
                <ConfirmPanel
                    title={t("chat.members.leaveAsk", { name: props.name })}
                    confirmLabel={t("chat.members.leave")}
                    cancelLabel={t("chat.members.cancel")}
                    destructive
                    onConfirm={props.onLeave}
                    onCancel={() => setAsking(false)}
                >
                    {t("chat.members.leaveBody")}
                </ConfirmPanel>
            </Show>
        </div>
    );
}

export function ChatMembers(props: ChatMembersProps): JSX.Element {
    followAgentNames();
    const [adding, setAdding] = createSignal(false);
    const [people, setPeople] = createSignal<readonly ChatPerson[]>([]);
    const [refused, setRefused] = createSignal<string | null>(null);
    const [blocked, setBlocked] = createSignal<ReadonlySet<string>>(new Set());
    onMount(() => {
        void loadChatPeople().then(setPeople);
        void loadBlockedKeys().then(setBlocked);
    });

    const selfKey = () => (chatSelf() ? principalKeyOf(chatSelf()!) : "");
    const isSelf = (m: ChatMember) => principalKeyOf(m.principal) === selfKey();
    const iOwn = () => props.conversation.members.some((m) => isSelf(m) && m.role === "owner");
    // A system's conversation and a message between two have fixed members.
    const fixed = () => props.conversation.kind === "dm" || props.conversation.kind === "system" || props.conversation.system_ref !== undefined;
    const candidates = createMemo(() =>
        candidatesFor(
            people(),
            props.conversation.members.map((m) => m.principal),
        ),
    );

    const remove = async (member: ChatMember) => {
        const result = await removeMember(props.conversation.id, member.principal);
        setRefused(result.ok ? null : result.refused);
    };
    const leave = async () => {
        const result = await leaveConversation(props.conversation.id);
        if (result.ok) props.onClose();
        else setRefused(result.refused);
    };
    const setBlock = async (member: ChatMember, on: boolean) => {
        const result = await (on ? blockPrincipal(member.principal) : unblockPrincipal(member.principal));
        setRefused(result.ok ? null : result.refused);
        if (!result.ok) return;
        const key = principalKeyOf(member.principal);
        setBlocked((was) => new Set(on ? [...was, key] : [...was].filter((k) => k !== key)));
    };
    const add = async (principal: ChatPrincipal) => {
        const result = await addMember(props.conversation.id, principal);
        setRefused(result.ok ? null : result.refused);
        if (result.ok) setAdding(false);
    };
    const mute = async (muted: boolean) => {
        const result = await setMuted(props.conversation.id, muted);
        setRefused(result.ok ? null : result.refused);
    };

    return (
        <section class="chat-members" aria-label={t("chat.members.title")}>
            <header class="chat-members-head">
                <h2 class="chat-members-title">{t("chat.members.titleCount", { count: props.conversation.members.length })}</h2>
                <CloseButton label={t("chat.members.close")} onClick={props.onClose} />
            </header>
            <ul class="chat-members-list">
                <For each={props.conversation.members}>
                    {(m) => (
                        <MemberRow
                            member={m}
                            isSelf={isSelf(m)}
                            canRemove={!fixed() && iOwn() && !isSelf(m) && m.role !== "owner"}
                            blocked={blocked().has(principalKeyOf(m.principal))}
                            onRemove={remove}
                            onBlock={(member) => setBlock(member, true)}
                            onUnblock={(member) => setBlock(member, false)}
                        />
                    )}
                </For>
            </ul>
            <Show when={!fixed()}>
                <div class="chat-members-add">
                    <Button density="compact" icon="user-plus" pressed={adding()} onClick={() => setAdding((on) => !on)}>
                        {t("chat.members.add")}
                    </Button>
                    <Show when={adding()}>
                        <MemberPicker candidates={candidates()} picked={new Set()} onPick={(c) => void add(c.principal)} label={t("chat.members.addLabel")} />
                    </Show>
                </div>
            </Show>
            <Show when={refused()}>
                <Notice tone="danger" icon="triangle-exclamation" onDismiss={() => setRefused(null)}>
                    {t("chat.members.refused", { why: refused()! })}
                </Notice>
            </Show>
            <Field label={t("chat.members.mute")} layout="compact">
                <Switch checked={props.conversation.muted} onChange={(on) => void mute(on)} />
            </Field>
            <Show when={!fixed()}>
                <LeaveSection name={props.conversation.name} onLeave={leave} />
            </Show>
        </section>
    );
}
ChatMembers.displayName = "ChatMembers";
