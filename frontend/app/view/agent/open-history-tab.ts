// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Open (or focus, if already open) the Agent History tab for a given agent,
 * as a sibling tab in the SAME pane as `currentBlockId`. Replaces the old
 * `bodyMode: "history"` in-place content swap — history is now a normal
 * blockStack tab (same mechanism forks and the "+" new-tab button already
 * use), never a toggle inside one tab's own component tree.
 *
 * Shared by every entry point so "already open → focus, don't duplicate"
 * lives in exactly one place: the scrolling `history_link` row
 * (DocumentRow.tsx), AgentControlBar's menu entry, and the right-click
 * context menu (AgentViewModel.getBodyContextMenuItems).
 *
 * Standalone (not a component/hook) — `getLayoutModelForStaticTab()` reads
 * a plain global atom, not SolidJS component context, so this is safely
 * callable from anywhere, including a ViewModel method that has no
 * reactive-owner scope of its own.
 *
 * Spec: SPEC_AGENT_HISTORY_AS_TAB_AND_DRAFT_PRESERVATION_2026_08_11.md §3.1,
 * SPEC_PANE_BLOCK_STACK_MOUNT_FLICKER_2026_08_22.md (the leaf-scoped reveal
 * gate wrapping both the create-new and switch-to-existing paths below).
 */

import { errorDetail } from "@/app/notification/toast-debug";
import { getLayoutModelForStaticTab, openBlockInStack, setActiveBlockInStack } from "@/layout/index";
import { isParkedMeta } from "@/app/store/agent-parked";
import { setBlockMeta } from "@/app/store/block-meta";
import { pushNotification, MOS } from "@/app/store/global";
import { holdLeafRevealGate, scheduleLeafRevealLift } from "@/app/store/tab-reveal";
import { keepKeysAt, KEPT_AT_MOST_MS, keepTabInFront, tabKeptInFront } from "@/app/store/tab-kept-in-front";
import { revealBlock } from "@/app/util/reveal-block";
import { focusArrow, focusedArrow, markIsInView } from "./jump-place";
import { messageJumpControlsFor } from "./message-jump-bridge";
import { historyLanded } from "./history/history-landing";
import { HISTORY_AT_META_KEY, type HistoryAt } from "./history/history-start-at";
import { getProvider } from "./providers";
import { retiredProviderFormat } from "./providers/retired-providers";
import { t } from "@/app/i18n/i18n";

/** Block-meta key marking a block as a read-only history reader for the
 *  named agent, rather than a live launch. Never set alongside a live
 *  conversation's own launch meta. */
export const HISTORY_TAB_FOR_META_KEY = "agent:historyTabFor";

/** Tab / pane title for a history reader. Carries the agent's name so it
 *  can't be mistaken for (or lost among) other agents' history tabs. */
export function historyTabLabel(agentName: unknown): string {
    const name = typeof agentName === "string" && agentName.length > 0 ? agentName : t("historyTab.unnamedAgent");
    return t("historyTab.label", { name });
}

/** Block-meta key carrying the ORIGINAL live block's id — the history
 *  tab's own block is never actually launched, so it has no local output
 *  of its own; `AgentHistoryView` reads transcripts through this id
 *  instead of its own (`sourceBlockId` — see that component's doc
 *  comment), so the backend's own-block fallback path (when the global
 *  transcript zone lookup itself comes up empty) can't silently land on
 *  an empty block. codex P1 on PR #2539. */
export const HISTORY_SOURCE_BLOCK_ID_META_KEY = "agent:historySourceBlockId";

/** True if `blockId` is (or has ever been opened as) a history-tab block
 *  for `agentId`. Reads persisted meta directly (MOS store), not a
 *  reactive block atom — this runs outside any component's reactive scope
 *  and only needs a point-in-time answer. */
function isHistoryTabFor(blockId: string, agentId: string): boolean {
    const meta = MOS.getObjectValue<Block>(MOS.makeORef("block", blockId))?.meta;
    return meta?.[HISTORY_TAB_FOR_META_KEY] === agentId;
}

// In-flight opens, keyed by `${currentBlockId}|${agentId}`. Without this,
// two near-simultaneous calls (a double-click, or the link row and the
// context menu entry both firing before the first `pane.open` RPC
// resolves) each read the same pre-RPC blockStack, both miss the
// not-yet-created tab, and both push a duplicate — violating the
// open-OR-focus guarantee. codex P2 / reagent P2 on PR #2539. A second
// call while the first is still in flight AWAITS THE SAME PROMISE instead
// of re-running the body, so it can't race; the newest position asked for
// meanwhile (`next`) goes to the tab once it is there.
const inFlightOpens = new Map<string, { done: Promise<void>; next?: HistoryAt }>();

/** What [`openOrFocusHistoryTab`] opens. `currentBlockId` is the pane the tab
 *  joins; `provider` and `agentName` fill in the tab's display fields when that
 *  pane isn't one of the agent's own (Warden, the agent picker). */
interface HistoryTabTarget {
    currentBlockId: string;
    agentId: string;
    provider?: string;
    agentName?: string;
    /** Scroll the reader to this position once it shows (the Audit's "In history"). */
    at?: HistoryAt;
    /** With `at.prompt` (Up from the conversation): the person has moved on meanwhile, so the conversation stays in front. */
    left?: () => boolean;
    /** With `at.prompt`: how many messages further back the person has asked for by now, while the conversation is in front. */
    further?: () => number;
}

export async function openOrFocusHistoryTab(opts: HistoryTabTarget): Promise<void> {
    const key = `${opts.currentBlockId}|${opts.agentId}`;
    const inFlight = inFlightOpens.get(key);
    if (inFlight) {
        // Up again after the person had moved on from the one that is opening: a press of its own, once that has ended.
        if (opts.at?.prompt === "before") return inFlight.done.then(() => (opts.left?.() ? undefined : openOrFocusHistoryTab(opts)));
        inFlight.next = opts.at ?? inFlight.next;
        return inFlight.done;
    }

    const open: { done: Promise<void>; next?: HistoryAt } = { done: Promise.resolve() };
    open.done = (async () => {
        try {
            const tab = await openOrFocusHistoryTabImpl(opts);
            for (let at = open.next; tab && at; at = open.next) {
                open.next = undefined;
                await setBlockMeta(tab, { [HISTORY_AT_META_KEY]: at });
            }
        } finally {
            inFlightOpens.delete(key);
        }
    })();
    inFlightOpens.set(key, open);
    return open.done;
}

/** Whether the conversation's tab is in the pane the history reader is in. */
export function conversationIsBeside(historyBlockId: string, conversationBlockId: string | undefined): boolean {
    const stack = getLayoutModelForStaticTab().getNodeByBlockId(historyBlockId)?.data?.blockStack;
    return !!conversationBlockId && !!stack?.includes(conversationBlockId);
}

/**
 * Whether the conversation has a pane to go back to, in this window or another: its block is there, still shows `agentId`,
 * and is not that of an agent running with no pane.
 */
export function conversationHasPane(conversation: Block | null | undefined, agentId: string | undefined): boolean {
    return !!conversation && !isParkedMeta(conversation.meta) && conversation.meta?.["agentId"] === agentId;
}

/** Back from a history reader to the conversation: its tab in the same pane, else its pane, in whatever tab or window. */
export function returnToConversation(historyBlockId: string, conversationBlockId: string): void {
    const layoutModel = getLayoutModelForStaticTab();
    const node = layoutModel.getNodeByBlockId(historyBlockId);
    if (!node || !conversationIsBeside(historyBlockId, conversationBlockId)) {
        void revealBlock(conversationBlockId, { source: "history" });
        return;
    }
    // No reveal gate: a pane's tabs stay laid out, so there is nothing to hide, and the gate would show an empty pane.
    const arrow = focusedArrow();
    setActiveBlockInStack(layoutModel, node.id, conversationBlockId);
    focusArrow(conversationBlockId, arrow);
}

/** Frames in a row that show the message in its place: by then its rows are measured and nothing moves any more. */
const SETTLED_FRAMES = 4;

const nextFrame = (): Promise<void> => new Promise((resolve) => requestAnimationFrame(() => resolve()));

/** Resolves when `tab` stands still on its message, and when `waiting` says that nobody waits any more. */
async function settledOn(tab: string, waiting: () => boolean): Promise<void> {
    for (let still = 0; still < SETTLED_FRAMES && waiting(); still = markIsInView(tab) ? still + 1 : 0) {
        await nextFrame();
    }
}

/** Shows the tab, and answers its block; undefined when it could not be opened. */
async function openOrFocusHistoryTabImpl(opts: HistoryTabTarget): Promise<string | undefined> {
    return opts.at?.prompt === "before" ? openLanded(opts, opts.at) : openBehindGate(opts);
}

/** Up from the conversation: it stays in front until History stands on the message, then they change places in one step. */
async function openLanded(opts: HistoryTabTarget, at: HistoryAt): Promise<string | undefined> {
    const conversation = opts.currentBlockId;
    const layoutModel = getLayoutModelForStaticTab();
    const node = layoutModel.getNodeByBlockId(conversation);
    // The person may have chosen another tab of the pane since the press, and may still while the tab is being added.
    const onConversation = (): boolean => {
        const data = layoutModel.getNodeByBlockId(conversation)?.data;
        // A pane that never had a second tab names only its block.
        return (data?.activeBlockId ?? data?.blockId) === conversation;
    };
    if (!node || !onConversation()) return;
    let history: string | undefined;
    let giveKeys = (): void => {};
    const showNow = keepTabInFront(node.id, conversation, (id) => id === history);
    const landed = historyLanded(at.n, KEPT_AT_MOST_MS);
    try {
        const tab = await showHistoryTab(opts, node.id, (id) => {
            history = id;
            if (!onConversation()) return false;
            // History is the active tab from here on. A press of Alt+Up finds nobody there at first, and later one whose
            // landing undoes it.
            giveKeys = keepKeysAt(conversation, id);
            return true;
        });
        if (!tab) return;
        // Whether the person has not chosen another tab of the pane meanwhile.
        const active = (): boolean => layoutModel.getNodeByBlockId(tab)?.data?.activeBlockId === tab;
        if (!active()) return tab;
        let gone = 0;
        // The presses made on the conversation's Up while it is still the one drawn: History goes on with them.
        const goOn = (): void => {
            for (; active() && !opts.left?.() && gone < (opts.further?.() ?? 0); gone++) messageJumpControlsFor(tab)?.previous();
        };
        await landed;
        // Also past the time the conversation is kept in front: a press must find somebody to take it.
        while (active() && !opts.left?.() && !messageJumpControlsFor(tab)) await nextFrame();
        goOn();
        await settledOn(tab, () => active() && !opts.left?.() && tabKeptInFront(node.id, tab) === conversation);
        if (!active()) return tab;
        goOn();
        if (opts.left?.()) setActiveBlockInStack(layoutModel, node.id, conversation);
        else focusArrow(tab, focusedArrow());
        return tab;
    } finally {
        giveKeys();
        showNow();
    }
}

async function openBehindGate(opts: HistoryTabTarget): Promise<string | undefined> {
    const node = getLayoutModelForStaticTab().getNodeByBlockId(opts.currentBlockId);
    if (!node) return;

    // Hide this pane while it settles — both branches below
    // (setActiveBlockInStack for an already-open history tab, or
    // pane.open + pushBlockOntoStack for a fresh one) force the same
    // remount `layoutStack.ts`'s own doc comment describes.
    // SPEC_PANE_BLOCK_STACK_MOUNT_FLICKER_2026_08_22.md.
    const revealGen = holdLeafRevealGate(node.id);
    try {
        return await showHistoryTab(opts, node.id);
    } finally {
        // Pair with holdLeafRevealGate above — runs on every exit path.
        scheduleLeafRevealLift(node.id, revealGen);
    }
}

/** Makes the History tab the pane's active one, opening it when there is none; with `show`, only if that says so then. */
async function showHistoryTab(opts: HistoryTabTarget, nodeId: string, show?: (tab: string) => boolean): Promise<string | undefined> {
    const { currentBlockId, agentId } = opts;
    const layoutModel = getLayoutModelForStaticTab();
    const node = layoutModel.getNodeByBlockId(currentBlockId);
    const stack = node?.data?.blockStack?.length ? node.data.blockStack : [currentBlockId];
    const existing = stack.find((id) => isHistoryTabFor(id, agentId));
    if (existing) {
        if (show && !show(existing)) return existing;
        setActiveBlockInStack(layoutModel, nodeId, existing);
        if (opts.at) await setBlockMeta(existing, { [HISTORY_AT_META_KEY]: opts.at });
        return existing;
    }

    // Copy the display fields AgentHistoryTabView reads off ITS OWN block
    // meta (mirrors how the live pane reads its own `agentOutputFormat`/
    // `agentName` — same read shape, different block) — a bare
    // `agent:historyTabFor` block otherwise has no provider/name info of
    // its own, since it's never actually launched.
    const liveMeta = MOS.getObjectValue<Block>(MOS.makeORef("block", currentBlockId))?.meta;
    // The transcript is read through a block whose `agentId` names the agent
    // (the server resolves its shared zone from it). The pane it joins is
    // that block only when it is one of this agent's own panes; otherwise
    // the history tab reads through itself, which carries `agentId`.
    const ownPane = liveMeta?.["agentId"] === agentId;
    const format = ownPane ? liveMeta?.["agentOutputFormat"] : opts.provider ? (getProvider(opts.provider)?.styledOutputFormat ?? retiredProviderFormat(opts.provider)) : undefined;

    try {
        const opened = await openBlockInStack(layoutModel, { blockId: currentBlockId }, "agent", {
            view: "agent",
            agentId,
            [HISTORY_TAB_FOR_META_KEY]: agentId,
            ...(ownPane ? { [HISTORY_SOURCE_BLOCK_ID_META_KEY]: currentBlockId } : {}),
            agentOutputFormat: format,
            agentName: ownPane ? liveMeta?.["agentName"] : opts.agentName,
            ...(opts.at ? { [HISTORY_AT_META_KEY]: opts.at } : {}),
        }, ...(show ? [show] : []));
        return opened ?? undefined;
    } catch (e: unknown) {
        pushNotification({
            icon: "fa-triangle-exclamation",
            title: t("historyTab.openFailed"),
            message: e instanceof Error ? e.message : String(e),
            timestamp: new Date().toISOString(),
            type: "error",
            expiration: Date.now() + 8000,
            debug: { agentName: opts.agentName, code: "agent-history-open", detail: errorDetail(e) },
        });
    }
}
