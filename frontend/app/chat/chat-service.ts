// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Chat's part that runs with the window, not with a pane (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 4.5
 * and 4.6): the unread total and the toast (`chat-notify.ts`), who is here and typing (`chat-presence.ts`), and this
 * window saying it is here. It reads `chat.list` once and follows `chat:changed` and `chat:presence`; nothing polls.
 *
 * It starts with the app and works whether or not a Chat pane is open, which is what makes the status bar's count and
 * the toast possible.
 */

import { pushNotification } from "@/app/store/flash-notifications";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { setNotificationAction } from "@/app/notification/usenotification";
import { makeWindowFocusSignal } from "@/app/window/window-focus";
import type { ChatMessage } from "@/types/rpc/ChatMessage";
import type { ChatPrincipal } from "@/types/rpc/ChatPrincipal";
import { ChatNotifier, type ChatToast } from "./chat-notify";
import { ChatPresenceStore, PresenceReporter, TypingSender } from "./chat-presence";
import { startChatAttachments } from "./chat-attachment-slots";
import { askChatPane, conversationInViewAndFocused } from "./chat-visibility";
import { t } from "@/app/i18n/i18n";

/** How long a chat toast stays. */
const TOAST_MS = 10_000;
/** A burst of presence events is answered with one read, this long after the first. */
const ASK_AGAIN_MS = 250;
/** How often this window looks at whether it is idle, and whether to repeat its state. */
const TICK_MS = 30_000;

/** Opens the Chat pane on a conversation (or on its rail, with null). Set when the service starts; absent, a toast has no button. */
type ChatOpener = (conversation: string | null) => void;
let opener: ChatOpener | null = null;

export function setChatOpener(open: ChatOpener | null): void {
    opener = open;
}

/** Opens Chat on `conversation`, when a pane can; returns whether it could. */
export function openChat(conversation: string | null): boolean {
    if (!opener) return false;
    opener(conversation);
    return true;
}

/** The People pane, brought to the front (or made) and showing `conversation`, or left as it is with null. */
function openChatPane(conversation: string | null): void {
    const show = conversation ? { "chat:conversation": conversation, "people:person": null } : undefined;
    const meta = { view: "people", ...(conversation ? { "chat:conversation": conversation } : {}) };
    // Loaded here: the pane registry reaches most of the app, and the status bar and the composer read this module.
    void import("@/app/store/block-component-registry")
        .then((r) => r.openOrFocusPaneIdByView("people", { meta } as BlockDef, show as MetaType | undefined, { switchTabs: true }))
        .then((pane) => {
            if (pane && conversation) askChatPane(pane);
        })
        .catch((e) => console.warn("[chat] couldn't open the People pane", e));
}

function showToast(toast: ChatToast): void {
    const id = `chat:${toast.conversation}`;
    const actionKey = `chat:open:${toast.conversation}`;
    const canOpen = opener !== null;
    if (canOpen) setNotificationAction(actionKey, () => openChat(toast.conversation));
    pushNotification({
        id,
        icon: toast.mention ? "fa-at" : "fa-message",
        title: toast.title,
        message: toast.preview,
        timestamp: new Date().toISOString(),
        type: "info",
        expiration: Date.now() + TOAST_MS,
        // The preview is the person's own message: chat keeps it (its list and the chat item), the history does not.
        history: false,
        actions: canOpen ? [{ label: t("kanban.drawer.open"), actionKey }] : undefined,
    });
}

async function readMessage(id: string): Promise<ChatMessage | null> {
    try {
        return await RpcApi.ChatMessageCommand(TabRpcClient, { message_id: id });
    } catch {
        return null;
    }
}

export const chatNotifier = new ChatNotifier({ toast: showToast, inViewAndFocused: conversationInViewAndFocused, readMessage });
export const chatPresence = new ChatPresenceStore();

let me: ChatPrincipal | null = null;
/** Who the signed-in person is here, once `chat.list` has answered. */
export const chatMe = (): ChatPrincipal | null => me;

const typingSender = new TypingSender((conversation) => {
    void RpcApi.ChatTypingCommand(TabRpcClient, { conversation }).catch(() => {});
});

/** The person typed in `conversation` (the composer's keystroke): sent at most once every three seconds. */
export function sendChatTyping(conversation: string): void {
    typingSender.hint(conversation, Date.now());
}

/** The person sent a message in `conversation`: their typing hint ends, and the next key sends one again at once. */
export function noteChatSent(conversation: string): void {
    typingSender.sent(conversation);
}

/** Reads who is here in `conversation` (a pane calls it when it shows one). */
export async function loadChatPresence(conversation: string): Promise<void> {
    try {
        chatPresence.setConversation(conversation, await RpcApi.ChatPresenceCommand(TabRpcClient, { conversation }), Date.now());
    } catch {
        // Not a member any more, or Chat is not available in this build: no dots.
    }
}

async function readList(): Promise<void> {
    try {
        const list = await RpcApi.ChatListCommand(TabRpcClient, {});
        me = list.me;
        chatNotifier.applyList(list.me, list.conversations);
    } catch {
        // Chat is not available here (an older srv, or none yet): the count stays at nothing.
    }
}

let started: (() => void) | null = null;

/** Starts the service for this window; returns what stops it. Calling it again returns the same stop. */
export function startChat(): () => void {
    if (started) return started;
    const stops: (() => void)[] = [];
    setChatOpener(openChatPane);
    stops.push(() => setChatOpener(null));
    void readList();
    stops.push(
        onMuxEvent(WpsEvent.ChatChanged, (event) => {
            void chatNotifier.applyChanged(event);
            // A change to the conversation itself (renamed, members, muted) is read again: the counts alone do not carry it.
            if (event.conversation_changed) void readList();
        })
    );
    // The event names the conversation only; a conversation this window shows is asked again (a burst is asked once).
    stops.push(onMuxEvent(WpsEvent.ChatPresence, (event) => askAgain(event.conversation)));
    stops.push(startReporting());
    stops.push(startChatAttachments());
    stops.push(startTypingExpiry());
    started = () => {
        for (const stop of stops.splice(0)) stop();
        started = null;
    };
    return started;
}

const asking = new Set<string>();

/** Reads `conversation`'s presence again if this window shows it, once for a burst of events. */
function askAgain(conversation: string): void {
    if (!chatPresence.isKnown(conversation) || asking.has(conversation)) return;
    asking.add(conversation);
    window.setTimeout(() => {
        asking.delete(conversation);
        void loadChatPresence(conversation);
    }, ASK_AGAIN_MS);
}

/** This window says it is here, away after ten idle minutes, and repeats it so srv knows it is still open. */
function startReporting(): () => void {
    const inFront = makeWindowFocusSignal();
    const send = (state: "online" | "away") => void RpcApi.ChatSetPresenceCommand(TabRpcClient, { state }).catch(() => {});
    const reporter = new PresenceReporter(send, Date.now());
    const onInput = () => reporter.activity(Date.now());
    const events = ["keydown", "pointerdown", "wheel", "pointermove"] as const;
    for (const name of events) window.addEventListener(name, onInput, { passive: true, capture: true });
    reporter.tick(Date.now(), inFront());
    const timer = window.setInterval(() => reporter.tick(Date.now(), inFront()), TICK_MS);
    return () => {
        window.clearInterval(timer);
        for (const name of events) window.removeEventListener(name, onInput, { capture: true });
    };
}

/** Lets a typing hint lapse on screen: a one-second look that does nothing while none shows. */
function startTypingExpiry(): () => void {
    const timer = window.setInterval(() => void chatPresence.expire(Date.now()), 1000);
    return () => window.clearInterval(timer);
}
