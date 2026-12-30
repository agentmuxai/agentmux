// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What every Chat pane of the window shares: the conversation list with its counts, the messages read so far of each
// conversation, and one subscription to the store's pushed event. A pane holds the store while it is open (`retainChat`)
// and the subscription lives as long as one does. Nothing polls (spec §4.6).

import { onReconnectRefresh } from "@/app/store/domain-store";
import { batch, createSignal } from "solid-js";
import { ChatRefusal, getChatClient, onChatClientChange, type ChatClient, type ChatSearchPage } from "./chat-client";
import { mentionsIn } from "./chat-mentions";
import { CHAT_MAX_BODY, principalKeyOf, type ChatAttachmentRef, type ChatChanged, type ChatConversation, type ChatMessage, type ChatPrincipal } from "./chat-model";

/** How many messages one read returns, newest page first. */
export const CHAT_PAGE = 50;

type ChatStatus = "unavailable" | "loading" | "ready" | "error";

const [conversations, setConversations] = createSignal<ChatConversation[]>([]);
const [status, setStatus] = createSignal<ChatStatus>("unavailable");
const [self, setSelf] = createSignal<ChatPrincipal | null>(null);
const [messages, setMessages] = createSignal<Record<string, ChatMessage[]>>({});
const [more, setMore] = createSignal<Record<string, boolean>>({});
/** Why a message the pane sent did not go, by its client id. */
const [failures, setFailures] = createSignal<Record<string, string>>({});

export const chatConversations = conversations;
export const chatStatus = status;
export const chatSelf = self;
export const chatFailures = failures;

export function messagesOf(conversation: string): ChatMessage[] {
    return messages()[conversation] ?? [];
}

/** True while an older page than the one shown may exist. */
export function hasOlder(conversation: string): boolean {
    return more()[conversation] === true;
}

export function conversationById(id: string | null | undefined): ChatConversation | null {
    return id ? (conversations().find((c) => c.id === id) ?? null) : null;
}

let holders = 0;
/** Conversations cached when the last pane closed: nothing was heard of them since, so they are read again. */
const stale = new Set<string>();
/** Conversations a reconnect marked stale: they are read again as far back as they had been read. */
const rejoin = new Set<string>();
/** How often the last pane has closed: a read that was under way through one is stale too. */
let closes = 0;
/** Moves at a reconnect and when the last pane closes: a read started before is not the one to wait for. */
let epoch = 0;
/** The read of each conversation that is under way. */
const reading = new Map<string, { epoch: number; done: Promise<void> }>();
let stop: (() => void) | null = null;
let stopWatch: (() => void) | null = null;
let stopReconnect: (() => void) | null = null;
let generation = 0;

function client(): ChatClient | null {
    return getChatClient();
}

async function refresh(): Promise<void> {
    const c = client();
    const mine = ++generation;
    if (!c) {
        batch(() => {
            setStatus("unavailable");
            setConversations([]);
            setSelf(null);
        });
        return;
    }
    setStatus("loading");
    try {
        const [who, list] = await Promise.all([c.whoami(), c.list()]);
        if (mine !== generation) return;
        batch(() => {
            setSelf(who);
            setConversations(list);
            setStatus("ready");
        });
    } catch {
        if (mine === generation) setStatus("error");
    }
}

/** A message the pane made and the store has not taken: its id is the pane's own, not a store id, so it is no cursor. */
export function isLocalOnly(m: ChatMessage): boolean {
    return m.state === "sending" || m.state === "failed";
}

function byId(a: ChatMessage, b: ChatMessage): number {
    return a.id < b.id ? -1 : a.id > b.id ? 1 : 0;
}

/** One message of an id (or of the pane's own client id) is one message: a stored message replaces its pending copy. */
function merge(list: ChatMessage[], incoming: ChatMessage): ChatMessage[] {
    const at = list.findIndex((m) => m.id === incoming.id || (incoming.client_id && m.client_id === incoming.client_id));
    if (at >= 0) {
        const next = list.slice();
        next[at] = incoming;
        return next;
    }
    // Pending messages stay at the end, where they were sent; stored ones are in id (time) order before them.
    const stored = list.filter((m) => !isLocalOnly(m));
    const pending = list.filter(isLocalOnly);
    return isLocalOnly(incoming) ? [...stored, ...pending, incoming] : [...stored, incoming].sort(byId).concat(pending);
}

/**
 * The answer to a send: the stored message takes the place of the pending copy. The chat:changed event of the same message
 * can arrive first and add it under its own id, so the pending copy is dropped by its client id before the merge.
 */
function settle(list: ChatMessage[], stored: ChatMessage, client_id: string): ChatMessage[] {
    return merge(
        list.filter((m) => !(isLocalOnly(m) && m.client_id === client_id)),
        { ...stored, client_id },
    );
}

/** Late messages that arrived while a page of older ones was being read: that page may have been read without them. */
const passedOver = new Map<string, ChatMessage[]>();

/** The System feed's own reference: its bulletins are replaced under their key, so a change to it is read again, not merged. */
const FEED_REF = "feed:system";

/** Reads the newest page of the System feed again, in place of what was cached: a bulletin replaced by a newer one is gone from it. */
async function reloadFeed(conversation: string): Promise<void> {
    const page = await client()?.read({ conversation, limit: CHAT_PAGE });
    if (!page) return;
    batch(() => {
        setMessages((all) => (all[conversation] ? { ...all, [conversation]: page } : all));
        setMore((m) => ({ ...m, [conversation]: page.length >= CHAT_PAGE }));
    });
}

/**
 * Reads the shown messages again for which of them are folded: a block or an unblock changes that and names no message.
 * Only that flag is taken, so a change that arrives during the read is not undone.
 */
async function rereadFolded(conversation: string): Promise<void> {
    const c = client();
    const oldest = messages()[conversation]?.find((m) => !isLocalOnly(m))?.id;
    if (!c || !oldest) return;
    const folded = new Map<string, boolean | undefined>();
    let before: string | undefined;
    do {
        const page = await c.read({ conversation, before, limit: CHAT_PAGE });
        for (const m of page) folded.set(m.id, m.collapsed);
        before = page.length >= CHAT_PAGE ? page[0].id : undefined;
    } while (before && before > oldest);
    const stale = (m: ChatMessage) => folded.has(m.id) && !!folded.get(m.id) !== !!m.collapsed;
    setMessages((all) =>
        all[conversation]?.some(stale)
            ? { ...all, [conversation]: all[conversation].map((m) => (stale(m) ? { ...m, collapsed: folded.get(m.id) } : m)) }
            : all,
    );
}

/** Reads in flight per conversation, each collecting message updates pushed while its cached page is read. */
const refreshing = new Map<string, Set<Map<string, ChatMessage>>>();

function trackRefresh(conversation: string): Map<string, ChatMessage> {
    const updates = new Map<string, ChatMessage>();
    const active = refreshing.get(conversation);
    if (active) active.add(updates);
    else refreshing.set(conversation, new Set([updates]));
    return updates;
}

function untrackRefresh(conversation: string, updates: Map<string, ChatMessage>): void {
    const active = refreshing.get(conversation);
    if (!active) return;
    active.delete(updates);
    if (!active.size) refreshing.delete(conversation);
}

function noteRefreshUpdate(conversation: string, message: ChatMessage): void {
    const active = refreshing.get(conversation);
    if (active) for (const updates of active) updates.set(message.id, message);
}

/**
 * A pushed message belongs in the shown page when it updates one already there, or when the page is the whole
 * conversation. On a full page with older pages still to load, a message older than the first shown is left out so
 * the window stays contiguous and loadOlder does not skip what lies between.
 */
function shownCanTake(list: ChatMessage[], incoming: ChatMessage, hasOlderPages: boolean): boolean {
    if (list.some((m) => m.id === incoming.id || (incoming.client_id && m.client_id === incoming.client_id))) return true;
    if (!hasOlderPages || isLocalOnly(incoming)) return true;
    const first = list.find((m) => !isLocalOnly(m));
    return !first || incoming.id >= first.id;
}

function onChanged(event: ChatChanged): void {
    const feed = conversations().find((c) => c.id === event.conversation)?.system_ref === FEED_REF;
    if (event.conversation_changed && messages()[event.conversation]) {
        if (feed) void reloadFeed(event.conversation);
        else if (!event.message) void rereadFolded(event.conversation);
    }
    batch(() => {
        const known = conversations().some((c) => c.id === event.conversation);
        if (!known || event.conversation_changed) {
            void refresh();
        } else {
            setConversations((list) =>
                list.map((c) =>
                    c.id === event.conversation
                        ? { ...c, unread: event.unread, mentions: event.mentions, last_message_at: event.message?.created ?? c.last_message_at }
                        : c,
                ),
            );
        }
        const message = event.message;
        if (message) {
            noteRefreshUpdate(event.conversation, message);
            const shown = messages()[event.conversation];
            if (shown && shownCanTake(shown, message, hasOlder(event.conversation))) {
                setMessages((all) => ({ ...all, [event.conversation]: merge(all[event.conversation], message) }));
            } else if (shown) {
                passedOver.get(event.conversation)?.push(message);
            }
        }
    });
}

/** The websocket came back: what was pushed while it was down is lost, so the list and the cached messages are read again. */
function catchUp(): void {
    void refresh();
    epoch += 1;
    for (const conversation of Object.keys(messages())) {
        stale.add(conversation);
        rejoin.add(conversation);
        // A read that fails leaves it stale: it is read again when it is next opened.
        void loadMessages(conversation).catch(() => {});
    }
}

function connect(): void {
    stop?.();
    stop = client()?.subscribe(onChanged) ?? null;
    void refresh();
}

/** A pane that shows chat calls this when it opens and calls the result when it closes. */
export function retainChat(): () => void {
    holders += 1;
    if (holders === 1) {
        connect();
        stopReconnect = onReconnectRefresh(catchUp);
        stopWatch = onChatClientChange(() => {
            // A different client: what was read from the old one is not this one's.
            stale.clear();
            reading.clear();
            batch(() => {
                setMessages({});
                setMore({});
            });
            connect();
        });
    }
    let released = false;
    return () => {
        if (released) return;
        released = true;
        holders -= 1;
        if (holders === 0) {
            stop?.();
            stop = null;
            stopWatch?.();
            stopWatch = null;
            stopReconnect?.();
            stopReconnect = null;
            for (const conversation of Object.keys(messages())) stale.add(conversation);
            rejoin.clear();
            closes += 1;
            epoch += 1;
            // The list's counts go out of date too. A pane opened later waits for the list as it is then: a timeline
            // reads its unread count as it opens, and an old count of none would open it at the end and mark all read.
            generation += 1;
            setConversations([]);
        }
    };
}

/**
 * The newest page, over a cache that stopped being told of changes: the page, then only what it can't hold, which is
 * what arrived during the read and the pane's own unsent messages. Older pages go, as messages may be missing between.
 */
function freshened(cached: ChatMessage[], page: ChatMessage[]): ChatMessage[] {
    const newest = page[page.length - 1]?.id ?? "";
    const kept = cached.filter((m) => (isLocalOnly(m) ? !page.some((p) => m.client_id && p.client_id === m.client_id) : m.id > newest));
    return kept.reduce((list, m) => merge(list, m), page);
}

/**
 * The newest page of a conversation, and the pages before it as far as the message `until` when one is named. `older`
 * says whether there may be more before them.
 */
async function readNewest(c: ChatClient, conversation: string, until: string | undefined): Promise<{ page: ChatMessage[]; older: boolean }> {
    let page = await c.read({ conversation, limit: CHAT_PAGE });
    let older = page.length >= CHAT_PAGE;
    for (let pages = 1; until && older && page[0].id > until && pages < MAX_JUMP_PAGES; pages++) {
        const before = await c.read({ conversation, before: page[0].id, limit: CHAT_PAGE });
        older = before.length >= CHAT_PAGE;
        page = [...before, ...page];
    }
    return { page, older };
}

/** Reads the newest page of a conversation if none has been read, or none since the last pane closed. */
export function loadMessages(conversation: string): Promise<void> {
    const under = reading.get(conversation);
    // One read at a time: a second, shallower one would end first and drop the older messages this one is bringing.
    if (under?.epoch === epoch) return under.done;
    const mine = { epoch, done: Promise.resolve() };
    reading.set(conversation, mine);
    mine.done = readConversation(conversation, mine).finally(() => {
        if (reading.get(conversation) === mine) reading.delete(conversation);
    });
    return mine.done;
}

async function readConversation(conversation: string, mine: { done: Promise<void> }): Promise<void> {
    const c = client();
    if (!c || (messages()[conversation] && !stale.has(conversation))) return;
    const closed = closes;
    const until = rejoin.has(conversation) ? messages()[conversation]?.find((m) => !isLocalOnly(m))?.id : undefined;
    // Changes pushed while the pages are read, which a page read before them does not hold.
    const updates = trackRefresh(conversation);
    let read: { page: ChatMessage[]; older: boolean };
    try {
        read = await readNewest(c, conversation, until);
    } finally {
        untrackRefresh(conversation, updates);
    }
    const { page, older } = read;
    const latest = reading.get(conversation);
    // A later read replaced this one: what that one brings is what there is.
    if (latest !== mine) return latest?.done;
    // Only now: a read that failed must leave the next one to go as far back.
    rejoin.delete(conversation);
    const again = stale.delete(conversation);
    batch(() => {
        setMessages((all) => {
            const cached = all[conversation];
            const fresh = !cached ? page : again ? freshened(cached, page) : cached;
            const merged = [...updates.values()].reduce((list, m) => (shownCanTake(list, m, older) ? merge(list, m) : list), fresh);
            return { ...all, [conversation]: merged };
        });
        setMore((m) => ({ ...m, [conversation]: older }));
    });
    if (closed !== closes) stale.add(conversation);
}

/** Reads the page before the oldest one shown. */
export async function loadOlder(conversation: string): Promise<void> {
    const c = client();
    const shown = messages()[conversation];
    const oldest = shown?.find((m) => !isLocalOnly(m));
    if (!c || !oldest || stale.has(conversation)) return;
    const late: ChatMessage[] = [];
    passedOver.set(conversation, late);
    let page: ChatMessage[];
    try {
        page = await c.read({ conversation, before: oldest.id, limit: CHAT_PAGE });
    } finally {
        passedOver.delete(conversation);
    }
    // Those that fall inside the page just read, or anywhere when it was the last one.
    const within = late.filter((m) => page.length < CHAT_PAGE || m.id > page[0].id);
    batch(() => {
        setMessages((all) => ({
            ...all,
            [conversation]: within.reduce(merge, [...page.filter((p) => !all[conversation].some((m) => m.id === p.id)), ...all[conversation]]),
        }));
        setMore((m) => ({ ...m, [conversation]: page.length >= CHAT_PAGE }));
    });
}

/** How many matches one page of a search holds. */
export const SEARCH_PAGE = 20;

/** The messages of a conversation that hold the words, newest first; the page after `before` when it is given. */
export async function searchConversation(conversation: string, query: string, before?: string): Promise<ChatSearchPage> {
    const c = client();
    if (!c) throw new Error("Chat is not available");
    return c.search({ conversation, query, before, limit: SEARCH_PAGE });
}

/** The message a search just showed, for the timeline to scroll to and mark for a moment. */
interface ChatJump {
    conversation: string;
    id: string;
    /** Counts up, so asking for the same message again is a new jump. */
    n: number;
}

const JUMP_MARK_MS = 2500;
/** The most pages read to reach a message far back. */
const MAX_JUMP_PAGES = 100;
const [jump, setJump] = createSignal<ChatJump | null>(null);
export const chatJump = jump;
let jumpCounter = 0;
let jumpTimer: ReturnType<typeof setTimeout> | undefined;

/** Shows a message a search found: reads older pages until it is there, then asks the timeline to scroll to it. False if it is not to be had. */
export async function jumpToMessage(conversation: string, id: string): Promise<boolean> {
    const present = () => (messages()[conversation] ?? []).some((m) => m.id === id);
    await loadMessages(conversation);
    for (let pages = 0; !present() && hasOlder(conversation) && pages < MAX_JUMP_PAGES; pages++) await loadOlder(conversation);
    if (!present()) return false;
    setJump({ conversation, id, n: ++jumpCounter });
    clearTimeout(jumpTimer);
    jumpTimer = setTimeout(() => setJump(null), JUMP_MARK_MS);
    return true;
}

let pendingCounter = 0;

/** What a post says it mentions; nothing is added to one that mentions nobody. */
function mentionsFor(conversation: string, body: string): { mentions?: string[] } {
    const c = conversationById(conversation);
    const me = self();
    const keys = c && me ? mentionsIn(body, c, principalKeyOf(me)) : [];
    return keys.length > 0 ? { mentions: keys } : {};
}

export type SendResult = { ok: true } | { ok: false; refused: string };

/**
 * Sends a message. It shows at once as "sending"; the stored message replaces it. A refusal (the credential guard, the
 * size cap) leaves nothing behind and is returned so the composer can say why and keep the text; any other failure
 * leaves the message in the timeline as "failed", to send again.
 */
export async function sendMessage(conversation: string, text: string, replyTo?: string, attachments: ChatAttachmentRef[] = []): Promise<SendResult> {
    const body = text.trim();
    const c = client();
    const me = self();
    if (!body && attachments.length === 0) return { ok: false, refused: "empty" };
    if (!c || !me) return { ok: false, refused: "unavailable" };
    if (body.length > CHAT_MAX_BODY) return { ok: false, refused: "too-long" };
    const client_id = `pane-${Date.now().toString(36)}-${++pendingCounter}`;
    const mentions = mentionsFor(conversation, body);
    const pending: ChatMessage = {
        id: client_id,
        client_id,
        conversation,
        author: me,
        body,
        reply_to: replyTo,
        created: Date.now(),
        deleted: false,
        state: "sending",
        reactions: [],
    };
    setMessages((all) => (all[conversation] ? { ...all, [conversation]: [...all[conversation], pending] } : all));
    try {
        const stored = await c.post({ conversation, body, reply_to: replyTo, client_id, ...mentions, ...(attachments.length > 0 ? { attachments } : {}) });
        setMessages((all) => (all[conversation] ? { ...all, [conversation]: settle(all[conversation], stored, client_id) } : all));
        return { ok: true };
    } catch (e) {
        if (e instanceof ChatRefusal) {
            setMessages((all) => (all[conversation] ? { ...all, [conversation]: all[conversation].filter((m) => m.client_id !== client_id) } : all));
            return { ok: false, refused: e.message };
        }
        // The files were taken from the draft: kept with the failed message so resending sends them too.
        if (attachments.length > 0) unsentFiles.set(client_id, attachments);
        batch(() => {
            setMessages((all) =>
                all[conversation]
                    ? { ...all, [conversation]: all[conversation].map((m) => (m.client_id === client_id ? { ...m, state: "failed" as const } : m)) }
                    : all,
            );
            setFailures((f) => ({ ...f, [client_id]: e instanceof Error ? e.message : String(e) }));
        });
        return { ok: true };
    }
}

/** The files of messages that failed to send (not refused), by client id, for the resend. */
const unsentFiles = new Map<string, ChatAttachmentRef[]>();

/**
 * Sends a failed message again, as the same message in the timeline. It is named by its own id: a message srv stored
 * carries no client id (srv answers the sender's own message named this way), and one still local to this pane has its
 * client id as its id.
 */
export async function resendMessage(message: ChatMessage): Promise<void> {
    const c = client();
    if (!c) return;
    const { id, conversation, body } = message;
    const mark = (state: "sending" | "failed") =>
        setMessages((all) => ({ ...all, [conversation]: (all[conversation] ?? []).map((m) => (m.id === id ? { ...m, state } : m)) }));
    mark("sending");
    try {
        const files = unsentFiles.get(id);
        const stored = await c.post({ conversation, body, reply_to: message.reply_to, client_id: id, ...mentionsFor(conversation, body), ...(files ? { attachments: files } : {}) });
        unsentFiles.delete(id);
        setMessages((all) => ({ ...all, [conversation]: settle(all[conversation] ?? [], stored, id) }));
        setFailures((f) => {
            const { [id]: _gone, ...rest } = f;
            return rest;
        });
    } catch (e) {
        mark("failed");
        setFailures((f) => ({ ...f, [id]: e instanceof Error ? e.message : String(e) }));
    }
}

/** Marks a conversation read up to a message: the counts drop at once, the store is told. */
export async function markRead(conversation: string, upTo: string): Promise<void> {
    const c = client();
    if (!c) return;
    const list = messages()[conversation] ?? [];
    const last = [...list].reverse().find((m) => !isLocalOnly(m));
    if (last && upTo >= last.id) {
        setConversations((all) => all.map((x) => (x.id === conversation ? { ...x, unread: 0, mentions: 0 } : x)));
    }
    try {
        await c.markRead(conversation, upTo);
    } catch {
        // The next pushed count corrects the rail.
    }
}

/** The id the "new messages" divider goes before: the first of the other people's last `unread` messages, or null. */
export function firstUnreadId(list: readonly ChatMessage[], unread: number, selfId: string | undefined): string | null {
    if (unread <= 0) return null;
    const others = list.filter((m) => m.author.id !== selfId && !isLocalOnly(m));
    if (!others.length) return null;
    return others[Math.max(0, others.length - unread)].id;
}

/** Runs a change to a stored message and shows what srv answers; a refusal comes back with its reason. */
async function change(conversation: string, run: (c: ChatClient) => Promise<ChatMessage>): Promise<SendResult> {
    const c = client();
    if (!c) return { ok: false, refused: "unavailable" };
    try {
        const changed = await run(c);
        setMessages((all) => (all[conversation] ? { ...all, [conversation]: merge(all[conversation], changed) } : all));
        return { ok: true };
    } catch (e) {
        return { ok: false, refused: e instanceof Error ? e.message : String(e) };
    }
}

export async function editMessage(message: ChatMessage, text: string): Promise<SendResult> {
    const body = text.trim();
    if (!body) return { ok: false, refused: "empty" };
    if (body.length > CHAT_MAX_BODY) return { ok: false, refused: "too-long" };
    return change(message.conversation, (c) => c.edit(message.id, body));
}

export function deleteMessage(message: ChatMessage): Promise<SendResult> {
    return change(message.conversation, (c) => c.remove(message.id));
}

export function setReaction(message: ChatMessage, emoji: string, on: boolean): Promise<SendResult> {
    return change(message.conversation, (c) => c.react(message.id, emoji, on));
}

/** Asks the store again (the error state's Try again). */
export function reloadChat(): void {
    void refresh();
}

/** For tests: forgets everything. */
export function resetChatStore(): void {
    holders = 0;
    stop?.();
    stop = null;
    stopWatch?.();
    stopWatch = null;
    stopReconnect?.();
    stopReconnect = null;
    generation += 1;
    stale.clear();
    rejoin.clear();
    reading.clear();
    clearTimeout(jumpTimer);
    batch(() => {
        setJump(null);
        setConversations([]);
        setStatus("unavailable");
        setSelf(null);
        setMessages({});
        setMore({});
        setFailures({});
    });
}
