// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A People pane's instance, loaded with the first one (people.tsx). A rail of sections beside one thing at a time: a
// conversation (Chat) or a person's page. What the pane shows is in its own meta (`chat:conversation`, `people:person`), so it
// survives a restart and a move to another tab. In a narrow pane the rail is the first screen and the rest the second.
// Several at once are several panes.

import { createEffect, createMemo, createSignal, For, on, onCleanup, Show, type Accessor, type JSX } from "solid-js";
import { Button, EmptyState, IconButton } from "@/app/element/ui";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import { createNewPaneBlock, createBlockSplitHorizontally } from "@/app/store/block-layout-actions";
import type { PaneTabHostContext, PaneTabInstance } from "@/app/store/pane-tab-registry";
import { paneZoom } from "@/app/store/pane-zoom-local";
import { ChatComposer } from "../chat/chat-composer";
import { ChatMembers } from "../chat/chat-members";
import { ChatNew } from "../chat/chat-new";
import type { ChatConversation } from "../chat/chat-model";
import { ChatRail } from "../chat/chat-rail";
import { ChatSearch } from "../chat/chat-search";
import { ChatTimeline } from "../chat/chat-timeline";
import { chatPaneAsked, reportChatView } from "@/app/chat/chat-visibility";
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
        await createNewPaneBlock(blockDef);
    }
}

/** Each conversation's draft, kept in the pane's meta a moment after the person stops typing. */
function createDrafts(ctx: PaneTabHostContext) {
    const [drafts, setDrafts] = createSignal<Record<string, string>>(storedDrafts(ctx.meta()?.["chat:drafts"]));
    let saveTimer: ReturnType<typeof setTimeout> | undefined;
    const save = () => {
        clearTimeout(saveTimer);
        saveTimer = undefined;
        const kept = Object.fromEntries(Object.entries(drafts()).filter(([, v]) => v !== ""));
        void ctx.setMeta({ "chat:drafts": Object.keys(kept).length ? kept : null });
    };
    onCleanup(() => {
        if (saveTimer) save();
    });
    const onDraft = (id: string, text: string) => {
        setDrafts((d) => ({ ...d, [id]: text }));
        clearTimeout(saveTimer);
        saveTimer = setTimeout(save, DRAFT_SAVE_MS);
    };
    return { drafts, onDraft };
}

/** Tells what this pane has on screen, so that a message there raises no toast. */
function reportShownConversation(ctx: PaneTabHostContext, onScreen: Accessor<string | null>) {
    createEffect(() => reportChatView(ctx.blockId, ctx.visibility() === "active" ? onScreen() : null));
    onCleanup(() => reportChatView(ctx.blockId, null));
}

/** The pane's width, watched, and whether it is narrow. */
function createPaneWidth() {
    const [width, setWidth] = createSignal(Number.POSITIVE_INFINITY);
    const observe = (el: HTMLDivElement) => {
        setWidth(el.clientWidth || Number.POSITIVE_INFINITY);
        if (typeof ResizeObserver === "undefined") return;
        const observer = new ResizeObserver(() => setWidth(el.clientWidth || Number.POSITIVE_INFINITY));
        observer.observe(el);
        onCleanup(() => observer.disconnect());
    };
    return { narrow: () => width() < NARROW_PANE_PX, observe };
}

/** Which screen a narrow pane is on, and whether a new conversation is being started. */
function createScreens(blockId: string, shownId: Accessor<string | null>, personId: Accessor<string | null>) {
    // The narrow pane's screen: the rail until something is picked, and again on Back.
    const [onRail, setOnRail] = createSignal(shownId() === null && personId() === null);
    // A pane opened with something already chosen starts on it.
    createEffect(on([shownId, personId], ([c, p]) => (c !== null || p !== null) && setOnRail(false), { defer: true }));
    // Starting a conversation takes the place of the conversation until it is made or cancelled.
    const [creating, setCreating] = createSignal(false);
    // Picking a conversation or a person ends it.
    createEffect(on([shownId, personId], () => setCreating(false), { defer: true }));
    // So does being asked for the conversation from outside (a toast's Open), even the one it already had.
    createEffect(
        on(
            chatPaneAsked,
            (ask) => {
                if (ask?.paneId !== blockId) return;
                setCreating(false);
                setOnRail(false);
            },
            { defer: true },
        ),
    );
    return { onRail, setOnRail, creating, setCreating };
}

/** The rail: the registered sections and Conversations, in order, each under its heading. */
function RailColumn(props: {
    host: PeopleSectionHost;
    conversations: Accessor<readonly ChatConversation[]>;
    shown: Accessor<string | null>;
    openInPane: (id: string) => void;
    onNew: () => void;
}): JSX.Element {
    // Conversations is built in; People and Messengers come from the parts that register them.
    const conversationsSection: PeopleSection = {
        id: "conversations",
        labelKey: "people.rail.conversations",
        order: 20,
        render: () => <ChatRail conversations={props.conversations()} selected={props.shown()} onSelect={props.host.selectConversation} onOpenInPane={props.openInPane} onNew={props.onNew} />,
    };
    const sections = createMemo(() => [...registeredPeopleSections(), conversationsSection].sort((a, b) => a.order - b.order));
    return (
        <div class="people-rail-col">
            <For each={sections()}>
                {(section) => (
                    <section class="people-section" data-section={section.id}>
                        <h2 class="people-section-heading">{t(section.labelKey)}</h2>
                        {section.render(props.host)}
                    </section>
                )}
            </For>
        </div>
    );
}

/** The back button of a narrow pane, or the button that hides the rail in a wide one. */
function BackOrRail(props: { narrow: boolean; railOpen: boolean; onBack: () => void; onToggleRail: () => void }): JSX.Element {
    return (
        <Show
            when={!props.narrow}
            fallback={<IconButton density="compact" icon="chevron-left" label={t("chat.back")} onClick={props.onBack} />}
        >
            <IconButton
                density="compact"
                icon="table-columns"
                label={props.railOpen ? t("chat.rail.hide") : t("chat.rail.show")}
                pressed={props.railOpen}
                onClick={props.onToggleRail}
            />
        </Show>
    );
}

/** One conversation: its head, the timeline and the composer (the system feed has none). */
function ConversationView(props: {
    conversation: ChatConversation;
    active: boolean;
    draft: string;
    onDraft: (conversation: string, text: string) => void;
    head: JSX.Element;
}): JSX.Element {
    const [searching, setSearching] = createSignal(false);
    const [membersOpen, setMembersOpen] = createSignal(false);
    // The id as its own memo: the conversation object is replaced as counts change, and a search stays open through that.
    const conversationId = createMemo(() => props.conversation.id);
    createEffect(
        on(
            conversationId,
            () => {
                setSearching(false);
                setMembersOpen(false);
            },
            { defer: true },
        ),
    );
    return (
        <>
            <header class="chat-head">
                {props.head}
                <span class="chat-head-name">{props.conversation.name}</span>
                <Show when={props.conversation.topic}>
                    <span class="chat-head-topic" {...tip(props.conversation.topic)}>
                        {props.conversation.topic}
                    </span>
                </Show>
                <Show when={props.conversation.members.length > 0}>
                    <Button class="chat-head-members" density="compact" icon="user-group" pressed={membersOpen()} onClick={() => setMembersOpen((on) => !on)}>
                        {t("chat.head.members", { count: props.conversation.members.length })}
                    </Button>
                </Show>
                <IconButton
                    class="chat-head-search"
                    density="compact"
                    icon="magnifying-glass"
                    label={t("chat.search.open")}
                    pressed={searching()}
                    onClick={() => setSearching((on) => !on)}
                />
            </header>
            <Show when={membersOpen()}>
                <ChatMembers conversation={props.conversation} onClose={() => setMembersOpen(false)} />
            </Show>
            <Show when={searching()}>
                <ChatSearch conversation={conversationId()} onClose={() => setSearching(false)} />
            </Show>
            <ChatTimeline conversation={props.conversation} active={props.active} />
            <Show when={takesWords(props.conversation)}>
                <ChatComposer conversation={props.conversation} draft={props.draft} onDraft={props.onDraft} />
            </Show>
        </>
    );
}

/** Can the person write here? Of the System conversations only a repository's channel takes a post; the feed is read-only. */
function takesWords(c: ChatConversation): boolean {
    return c.kind !== "system" || c.system_ref?.startsWith("repo:") === true;
}

/** The screen that starts a conversation, under the pane's usual head. */
function NewConversationScreen(props: { head: JSX.Element; onDone: (id: string) => void; onCancel: () => void }): JSX.Element {
    return (
        <>
            <header class="chat-head">{props.head}</header>
            <ChatNew onDone={props.onDone} onCancel={props.onCancel} />
        </>
    );
}

/** What the pane shows while the chat store has nothing to show: not there, or not answering. */
function StoreState(props: { status: "unavailable" | "error" }): JSX.Element {
    return (
        <div class="chat-state">
            <Show
                when={props.status === "error"}
                fallback={
                    <EmptyState variant="fill" icon="plug-circle-xmark" title={t("chat.unavailable.title")}>
                        {t("chat.unavailable.body")}
                    </EmptyState>
                }
            >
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
            </Show>
        </div>
    );
}

export function create(ctx: PaneTabHostContext): PaneTabInstance {
    const release = retainChat();
    onCleanup(release);

    const stringMeta = (key: string): string | null => {
        const value = ctx.meta()?.[key];
        return typeof value === "string" && value ? value : null;
    };
    const shownId = createMemo(() => stringMeta("chat:conversation"));
    const personId = createMemo(() => stringMeta("people:person"));
    const railOpen = () => ctx.meta()?.["chat:rail"] !== false;
    const current = createMemo(() => conversationById(shownId()));
    const { narrow, observe } = createPaneWidth();
    const { drafts, onDraft } = createDrafts(ctx);
    const { onRail, setOnRail, creating, setCreating } = createScreens(ctx.blockId, shownId, personId);

    const host: PeopleSectionHost = {
        selectedPerson: personId,
        selectPerson: (id) => {
            setOnRail(false);
            void ctx.setMeta({ "people:person": id });
        },
        clearPerson: () => {
            setOnRail(true);
            void ctx.setMeta({ "people:person": null });
        },
        selectConversation: (id) => {
            setOnRail(false);
            void ctx.setMeta({ "chat:conversation": id, "people:person": null });
        },
    };
    const otherUnread = createMemo(() => chatConversations().reduce((n, c) => (c.id === shownId() || c.muted ? n : n + c.unread), 0));
    const startNew = () => {
        setCreating(true);
        setOnRail(false);
    };
    const openMade = (id: string) => {
        setCreating(false);
        host.selectConversation(id);
    };
    const showRail = () => (narrow() ? onRail() : railOpen());
    const showMain = () => !narrow() || !onRail();
    reportShownConversation(ctx, () => {
        const covered = creating() || Boolean(personId() && registeredPersonPage());
        return showMain() && !covered ? (current()?.id ?? null) : null;
    });
    const head = () => (
        <BackOrRail narrow={narrow()} railOpen={railOpen()} onBack={() => setOnRail(true)} onToggleRail={() => ctx.setMeta({ "chat:rail": railOpen() ? false : null })} />
    );

    const conversation = (): JSX.Element => (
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
            {(c) => <ConversationView conversation={c()} active={ctx.visibility() === "active"} draft={drafts()[c().id] ?? ""} onDraft={onDraft} head={head()} />}
        </Show>
    );
    const main = (): JSX.Element => (
        <div class="people-main">
            <Show when={!creating()} fallback={<NewConversationScreen head={head()} onDone={openMade} onCancel={() => setCreating(false)} />}>
            <Show when={personId() && registeredPersonPage()} fallback={conversation()}>
                <header class="chat-head">{head()}</header>
                {registeredPersonPage()?.(personId()!, host)}
            </Show>
            </Show>
        </div>
    );

    return {
        component: () => (
            <div class="people-pane" classList={{ "people-pane--narrow": narrow() }} ref={observe} style={{ zoom: paneZoom(ctx.blockId, ctx.meta()) }}>
                <Show when={chatStatus() === "unavailable" || chatStatus() === "error"} fallback={<>
                    <Show when={showRail()}>
                        <RailColumn host={host} conversations={chatConversations} shown={shownId} openInPane={(id) => void openConversationInNewPane(ctx.blockId, id)} onNew={startNew} />
                    </Show>
                    <Show when={showMain()}>{main()}</Show>
                </>}>
                    <StoreState status={chatStatus() === "error" ? "error" : "unavailable"} />
                </Show>
            </div>
        ),
        liveTitle: () => ({ text: peopleTitleOf(current()?.name ?? null, otherUnread()) }),
    };
}
