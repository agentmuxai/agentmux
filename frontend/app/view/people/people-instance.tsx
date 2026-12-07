// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A People pane's instance, loaded with the first one (people.tsx). A rail of sections beside one thing at a time: a
// conversation (Chat) or a person's page. What the pane shows is in its own meta (`chat:conversation`, `people:person`), so it
// survives a restart and a move to another tab. In a narrow pane the rail is the first screen and the rest the second.
// Several at once are several panes.

import { createEffect, createMemo, createSignal, For, on, onCleanup, Show, type JSX } from "solid-js";
import { Button, EmptyState, IconButton } from "@/app/element/ui";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import { createBlock, createBlockSplitHorizontally } from "@/app/store/block-layout-actions";
import type { PaneTabHostContext, PaneTabInstance } from "@/app/store/pane-tab-registry";
import { paneZoom } from "@/app/store/pane-zoom-local";
import { ChatComposer } from "../chat/chat-composer";
import { ChatRail } from "../chat/chat-rail";
import { ChatTimeline } from "../chat/chat-timeline";
import { chatConversations, chatStatus, conversationById, reloadChat, retainChat } from "../chat/chat-store";
import { registeredPeopleSections, registeredPersonPage, type PeopleSection, type PeopleSectionHost } from "./people-sections";
import "../chat/chat.scss";
import "./people.scss";

/** Below this width the rail and the rest are two screens. */
export const NARROW_PANE_PX = 480;

const DRAFT_SAVE_MS = 500;

/** The pane's title: People, the conversation shown, and how many messages wait in the others. */
export function peopleTitleOf(name: string | null, otherUnread: number): string {
    const base = name ? t("people.title.named", { name }) : t("people.title.plain");
    return otherUnread > 0 ? t("people.title.unread", { title: base, count: otherUnread }) : base;
}

function storedDrafts(value: unknown): Record<string, string> {
    if (!value || typeof value !== "object" || Array.isArray(value)) return {};
    return Object.fromEntries(Object.entries(value as Record<string, unknown>).filter((e): e is [string, string] => typeof e[1] === "string"));
}

/** Opens a conversation as a pane of its own beside this one; a pane that cannot be split from falls back to a plain new pane. */
export async function openConversationInNewPane(blockId: string, conversation: string): Promise<void> {
    const blockDef = { meta: { view: "people", "chat:conversation": conversation } } as BlockDef;
    try {
        await createBlockSplitHorizontally(blockDef, blockId, "after");
    } catch {
        await createBlock(blockDef);
    }
}

export function create(ctx: PaneTabHostContext): PaneTabInstance {
    const release = retainChat();
    onCleanup(release);

    const [width, setWidth] = createSignal(Number.POSITIVE_INFINITY);
    const narrow = () => width() < NARROW_PANE_PX;
    const stringMeta = (key: string): string | null => {
        const value = ctx.meta()?.[key];
        return typeof value === "string" && value ? value : null;
    };
    const shownId = createMemo(() => stringMeta("chat:conversation"));
    const personId = createMemo(() => stringMeta("people:person"));
    const railOpen = () => ctx.meta()?.["chat:rail"] !== false;
    // The narrow pane's screen: the rail until something is picked, and again on Back.
    const [onRail, setOnRail] = createSignal(shownId() === null && personId() === null);
    const current = createMemo(() => conversationById(shownId()));

    // Drafts: each conversation's own, kept in the pane's meta a moment after the person stops typing.
    const [drafts, setDrafts] = createSignal<Record<string, string>>(storedDrafts(ctx.meta()?.["chat:drafts"]));
    let saveTimer: ReturnType<typeof setTimeout> | undefined;
    const saveDrafts = () => {
        clearTimeout(saveTimer);
        saveTimer = undefined;
        const kept = Object.fromEntries(Object.entries(drafts()).filter(([, v]) => v !== ""));
        void ctx.setMeta({ "chat:drafts": Object.keys(kept).length ? kept : null });
    };
    onCleanup(() => {
        if (saveTimer) saveDrafts();
    });
    const onDraft = (id: string, text: string) => {
        setDrafts((d) => ({ ...d, [id]: text }));
        clearTimeout(saveTimer);
        saveTimer = setTimeout(saveDrafts, DRAFT_SAVE_MS);
    };

    const selectConversation = (id: string) => {
        setOnRail(false);
        void ctx.setMeta({ "chat:conversation": id, "people:person": null });
    };
    const selectPerson = (id: string) => {
        setOnRail(false);
        void ctx.setMeta({ "people:person": id });
    };
    const host: PeopleSectionHost = { selectedPerson: personId, selectPerson, selectConversation };
    const otherUnread = createMemo(() => chatConversations().reduce((n, c) => (c.id === shownId() || c.muted ? n : n + c.unread), 0));

    let root: HTMLDivElement | undefined;
    const observe = (el: HTMLDivElement) => {
        root = el;
        setWidth(el.clientWidth || Number.POSITIVE_INFINITY);
        if (typeof ResizeObserver === "undefined") return;
        const observer = new ResizeObserver(() => setWidth(root?.clientWidth || Number.POSITIVE_INFINITY));
        observer.observe(el);
        onCleanup(() => observer.disconnect());
    };
    // A pane opened with something already chosen starts on it.
    createEffect(on([shownId, personId], ([c, p]) => (c !== null || p !== null) && setOnRail(false), { defer: true }));

    const showRail = () => (narrow() ? onRail() : railOpen());
    const showMain = () => !narrow() || !onRail();

    // Conversations is built in; People and Messengers come from the parts that register them.
    const conversationsSection: PeopleSection = {
        id: "conversations",
        labelKey: "people.rail.conversations",
        order: 20,
        render: () => (
            <ChatRail conversations={chatConversations()} selected={shownId()} onSelect={selectConversation} onOpenInPane={(id) => void openConversationInNewPane(ctx.blockId, id)} />
        ),
    };
    const sections = createMemo(() => [...registeredPeopleSections(), conversationsSection].sort((a, b) => a.order - b.order));

    const rail = (): JSX.Element => (
        <div class="people-rail-col">
            <For each={sections()}>
                {(section) => (
                    <section class="people-section" data-section={section.id}>
                        <h2 class="people-section-heading">{t(section.labelKey)}</h2>
                        {section.render(host)}
                    </section>
                )}
            </For>
        </div>
    );

    const backAndRail = (): JSX.Element => (
        <>
            <Show when={narrow()}>
                <IconButton density="compact" icon="chevron-left" label={t("chat.back")} onClick={() => setOnRail(true)} />
            </Show>
            <Show when={!narrow()}>
                <IconButton
                    density="compact"
                    icon="table-columns"
                    label={railOpen() ? t("chat.rail.hide") : t("chat.rail.show")}
                    pressed={railOpen()}
                    onClick={() => ctx.setMeta({ "chat:rail": railOpen() ? false : null })}
                />
            </Show>
        </>
    );

    const conversationView = (): JSX.Element => (
        <Show
            when={current()}
            fallback={
                <div class="chat-state">
                    <EmptyState variant="fill" icon="comments">
                        {shownId() && chatStatus() === "ready" ? t("chat.gone") : t("chat.pick")}
                    </EmptyState>
                </div>
            }
        >
            {(conversation) => (
                <>
                    <header class="chat-head">
                        {backAndRail()}
                        <span class="chat-head-name">{conversation().name}</span>
                        <Show when={conversation().topic}>
                            <span class="chat-head-topic" {...tip(conversation().topic)}>
                                {conversation().topic}
                            </span>
                        </Show>
                        <Show when={conversation().kind !== "dm" && conversation().members.length > 0}>
                            <span class="chat-head-members">{t("chat.head.members", { count: conversation().members.length })}</span>
                        </Show>
                    </header>
                    <ChatTimeline conversation={conversation()} active={ctx.visibility() === "active"} />
                    <Show when={conversation().kind !== "system"}>
                        <ChatComposer conversation={conversation()} draft={drafts()[conversation().id] ?? ""} onDraft={(text) => onDraft(conversation().id, text)} />
                    </Show>
                </>
            )}
        </Show>
    );

    const main = (): JSX.Element => (
        <div class="people-main">
            <Show when={personId() && registeredPersonPage()} fallback={conversationView()}>
                <header class="chat-head">{backAndRail()}</header>
                {registeredPersonPage()?.(personId()!, host)}
            </Show>
        </div>
    );

    return {
        component: () => (
            <div class="people-pane" classList={{ "people-pane--narrow": narrow() }} ref={observe} style={{ zoom: paneZoom(ctx.blockId, ctx.meta()) }}>
                <Show
                    when={chatStatus() !== "unavailable"}
                    fallback={
                        <div class="chat-state">
                            <EmptyState variant="fill" icon="plug-circle-xmark" title={t("chat.unavailable.title")}>
                                {t("chat.unavailable.body")}
                            </EmptyState>
                        </div>
                    }
                >
                    <Show
                        when={chatStatus() !== "error"}
                        fallback={
                            <div class="chat-state">
                                <EmptyState
                                    variant="fill"
                                    icon="triangle-exclamation"
                                    title={t("chat.error.title")}
                                    actions={
                                        <Button tone="accent" icon="rotate-right" onClick={() => reloadChat()}>
                                            {t("chat.error.retry")}
                                        </Button>
                                    }
                                >
                                    {t("chat.error.body")}
                                </EmptyState>
                            </div>
                        }
                    >
                        <Show when={showRail()}>{rail()}</Show>
                        <Show when={showMain()}>{main()}</Show>
                    </Show>
                </Show>
            </div>
        ),
        liveTitle: () => ({ text: peopleTitleOf(current()?.name ?? null, otherUnread()) }),
    };
}
