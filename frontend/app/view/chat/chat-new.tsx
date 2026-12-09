// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Starting a conversation: a message to one, a group of several, or a named channel; who is in it; Create. It takes the place of
// the conversation in the pane while it is open, and opens the new conversation when srv has made it. srv's refusal is shown as it
// gave it, and what was typed stays.

import { createMemo, createSignal, onMount, Show, type JSX } from "solid-js";
import { Button, Field, Notice, SegmentedControl, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { followAgentNames } from "@/app/store/agent-names";
import type { ChatCreateRequest } from "./chat-client";
import { candidatesFor, createConversation, createProblem, loadChatPeople } from "./chat-conversations";
import { principalKeyOf, type ChatPerson, type ChatPrincipal } from "./chat-model";
import { MemberPicker } from "./chat-picker";

type Kind = ChatCreateRequest["kind"];

export interface ChatNewProps {
    /** The new conversation's id, once it is made. */
    onDone: (conversation: string) => void;
    onCancel: () => void;
}

export function ChatNew(props: ChatNewProps): JSX.Element {
    followAgentNames();
    const [kind, setKind] = createSignal<Kind>("dm");
    const [name, setName] = createSignal("");
    const [picked, setPicked] = createSignal<ChatPrincipal[]>([]);
    const [people, setPeople] = createSignal<readonly ChatPerson[]>([]);
    const [refused, setRefused] = createSignal<string | null>(null);
    const [busy, setBusy] = createSignal(false);
    onMount(() => void loadChatPeople().then(setPeople));

    const keys = createMemo(() => new Set(picked().map(principalKeyOf)));
    const problem = createMemo(() => createProblem(kind(), name(), picked()));
    const changeKind = (next: Kind) => {
        setKind(next);
        // A message is to one person: keep the first picked.
        if (next === "dm") setPicked((p) => p.slice(0, 1));
    };
    const toggle = (principal: ChatPrincipal) => {
        const key = principalKeyOf(principal);
        setRefused(null);
        setPicked((list) => {
            if (list.some((p) => principalKeyOf(p) === key)) return list.filter((p) => principalKeyOf(p) !== key);
            return kind() === "dm" ? [principal] : [...list, principal];
        });
    };
    const create = async () => {
        if (problem() || busy()) return;
        setBusy(true);
        const result = await createConversation({ kind: kind(), ...(kind() === "dm" ? {} : { name: name().trim() }), members: picked() });
        setBusy(false);
        if (result.ok) props.onDone(result.value.id);
        else setRefused(result.refused);
    };
    const hint = () => {
        const p = problem();
        return p ? t(`chat.new.need.${p}`) : undefined;
    };
    const candidates = createMemo(() => candidatesFor(people(), []));

    return (
        <section class="chat-new" aria-label={t("chat.new.title")}>
            <h2 class="chat-new-title">{t("chat.new.title")}</h2>
            <SegmentedControl
                ariaLabel={t("chat.new.kind")}
                value={kind()}
                onChange={changeKind}
                options={[
                    { value: "dm", label: t("chat.new.kind.dm") },
                    { value: "group", label: t("chat.new.kind.group") },
                    { value: "channel", label: t("chat.new.kind.channel") },
                ]}
            />
            <Show when={kind() !== "dm"}>
                <Field label={t(kind() === "channel" ? "chat.new.channelName" : "chat.new.groupName")} layout="compact">
                    <TextInput value={name()} onInput={(e) => setName(e.currentTarget.value)} maxLength={80} />
                </Field>
            </Show>
            <MemberPicker candidates={candidates()} picked={keys()} onPick={(c) => toggle(c.principal)} label={t("chat.new.members")} />
            <Show when={refused()}>
                <Notice tone="danger" icon="triangle-exclamation">
                    {t("chat.new.refused", { why: refused()! })}
                </Notice>
            </Show>
            <div class="chat-new-actions">
                <Show when={hint()}>
                    <span class="chat-new-hint">{hint()}</span>
                </Show>
                <Button onClick={props.onCancel}>{t("chat.new.cancel")}</Button>
                <Button tone="accent" disabled={problem() !== null} busy={busy()} onClick={() => create()}>
                    {t("chat.new.create")}
                </Button>
            </div>
        </section>
    );
}
ChatNew.displayName = "ChatNew";
