// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Reveal a block: bring it on screen and focus it, whatever it takes — switch
 * the window tab, switch its pane to it when it's a background tab of a
 * multi-tab pane, un-magnify another pane that would hide it, focus the pane,
 * and put the caret in it.
 *
 * `focusBlock` (Swarm rows, the token popover) used to stop at "focus the
 * pane": `getNodeByBlockId` returns the PANE for a background member, and
 * `focusNode` never switches a pane's active tab, so the pane was selected but
 * kept showing another agent. This adds that step.
 *
 * SPEC_REVEAL_BLOCK_ONE_PATH_2026_09_27.md §4.1 (this window), §4.3 (another
 * window).
 */

import { giveBlockFocus } from "@/app/store/focusManager";
import { createEffect, createRoot } from "solid-js";
import { createRequestedTabs, createSelectionRunner, type SelectionDeps } from "@/app/selection/selection-effects";
import { failText, stillWaitingText, WINDOW_NOT_RAISED, WORKSPACE_CLOSED } from "@/app/selection/reveal-failure";
import { isFailure, type Intent, type RemoteOutcome, type SelectionResult } from "@/app/selection/selection-machine";
import { createSelectionTrace } from "@/app/selection/selection-trace";
import { atoms, getApi, MOS, pushNotification, workspace } from "@/app/store/global";
import { setActiveTab } from "@/app/store/tab-actions";
import { resolvePaneTabView } from "@/app/store/pane-tab-registry";
import { afterTwoFrames } from "./after-two-frames";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { ClientService, WorkspaceService } from "@/app/store/services";
import { LayoutTreeActionType, newLayoutNode, setActiveBlockInStack, type LayoutTreeInsertNodeAction } from "@/layout/index";
import { isParkedMeta } from "@/app/store/agent-parked";
import type { LayoutModel } from "@/layout/lib/layoutModel";
import { getLayoutModelForTabById } from "@/layout/lib/layoutModelHooks";
import type { LayoutNode } from "@/layout/lib/types";
import { withoutTrail } from "@/app/store/trail-hooks";
import { emitPaneLocate } from "./pane-locate";
import { paneIdentity } from "./pane-identity";
import { selectTrace } from "./select-trace";
import { t } from "@/app/i18n/i18n";

interface RevealOptions {
    /** The tab holding the block, when the caller already knows it. */
    tabId?: string;
    /** Put the caret in the block (its composer / terminal). Default true. */
    focusCaret?: boolean;
    /** Who asked, for the selection trace: "swarm", "tower", "tokens", "picker". */
    source?: string;
    /** This window only: a block that is not here is not found, and no other window is asked. */
    localOnly?: boolean;
    /** No failure notice: whoever handed this request over tells the user. */
    quiet?: boolean;
    /** Another window's reveal counts only when that window was actually brought to the front. */
    requireRaised?: boolean;
}

/** The tab in THIS window's workspace whose `blockids` include `blockId`.
 *  Reads Tab objects rather than layout models, so it also finds tabs whose
 *  layout hasn't been built yet. Pinned tabs first. */
export async function findTabHolding(blockId: string, hint?: string): Promise<string | null> {
    const ws = workspace();
    if (!ws) return null;
    const tabIds = [...(ws.pinnedtabids ?? []), ...(ws.tabids ?? [])];
    const candidates = hint && tabIds.includes(hint) ? [hint, ...tabIds.filter((t) => t !== hint)] : tabIds;
    for (const tabId of candidates) {
        const oref = MOS.makeORef("tab", tabId);
        const tab = MOS.getObjectValue<Tab>(oref) ?? (await MOS.reloadMuxObject<Tab>(oref));
        if (tab?.blockids?.includes(blockId)) return tabId;
    }
    return null;
}

/**
 * Whether `blockId` is one of the shown tab's blocks that no pane of its loaded layout holds (a stray: nothing on screen
 * can show it). False while the layout has not loaded, and for a block of another tab.
 */
export async function isUnplacedInShownTab(blockId: string): Promise<boolean> {
    const tabId = atoms.activeTabId();
    const model = getLayoutModelForTabById(tabId);
    if (!model?.treeState?.rootNode || model.getNodeByBlockId(blockId)?.id != null) return false;
    return (await findTabHolding(blockId, tabId)) === tabId;
}

/**
 * A pane of `view` open in THIS window: the first of this window's tabs (the shown one first) whose blocks
 * include one with that view. Read from the tabs' block lists, not from mounted components, so it also
 * finds a pane that is an inactive member of a pane's stack (not mounted) and a minimized one.
 * With `shownTabOnly`, only the shown tab is read. Null when none is open. A block saved under an old name of
 * the view (a Reviews pane, which renders as the Kanban) counts as a pane of the view the name now stands for.
 */
export async function findOpenBlockByView(view: string, identity?: string, opts: { shownTabOnly?: boolean } = {}): Promise<string | null> {
    const ws = workspace();
    if (!ws) return null;
    const tabIds = [...(ws.pinnedtabids ?? []), ...(ws.tabids ?? [])];
    const shown = atoms.activeTabId();
    const ordered = opts.shownTabOnly ? (tabIds.includes(shown) ? [shown] : []) : tabIds.includes(shown) ? [shown, ...tabIds.filter((t) => t !== shown)] : tabIds;
    for (const tabId of ordered) {
        const tabRef = MOS.makeORef("tab", tabId);
        const tab = MOS.getObjectValue<Tab>(tabRef) ?? (await MOS.reloadMuxObject<Tab>(tabRef));
        for (const blockId of tab?.blockids ?? []) {
            const blockRef = MOS.makeORef("block", blockId);
            const block = MOS.getObjectValue<Block>(blockRef) ?? (await MOS.reloadMuxObject<Block>(blockRef));
            const stored = block?.meta?.["view"];
            if (block == null || typeof stored !== "string" || resolvePaneTabView(stored) !== resolvePaneTabView(view)) continue;
            if (identity == null || paneIdentity(view, block.meta) === identity) return blockId;
        }
    }
    return null;
}

/**
 * Make `blockId` visible within its layout without switching the window tab,
 * moving layout focus or the caret: restore its pane if minimized, un-magnify
 * another pane that would hide it, and switch its pane to it when it's a
 * background member of a multi-tab pane. `node` is `getNodeByBlockId`'s
 * result (the shared pane node for a stack member).
 * SPEC_EDITOR_REUSE_RESTORES_MINIMIZED_PANE_2026_09_30.md.
 */
export function showBlockInPane(model: LayoutModel, node: LayoutNode, blockId: string): void {
    // minimizeNodeToggle is a toggle, so only call it on a minimized pane.
    // focusNode doesn't restore one either, which is why reveal needed this.
    if (node.minimized) model.minimizeNodeToggle(node.id);

    // Another pane magnified would keep the target hidden behind it. A plain
    // toggle requests node focus once committed; this one must not.
    const magnified = model.magnifiedNodeId;
    if (magnified && magnified !== node.id) model.magnifyNodeToggle(magnified, true, false);

    // A no-op for a single-block pane or the already-active tab.
    setActiveBlockInStack(model, node.id, blockId);
}

/**
 * `showBlockInPane` for a block in THIS window, found by id, WITHOUT switching
 * to its tab. For an agent opening a file into an existing Editor pane: show it,
 * but don't pull the user off the tab they're on or take their caret. Returns
 * false when the block isn't in a built layout in this window.
 */
export async function showBlockWithoutFocus(blockId: string, opts: { tabId?: string } = {}): Promise<boolean> {
    const tabId = await findTabHolding(blockId, opts.tabId);
    if (!tabId) return false;
    const model = getLayoutModelForTabById(tabId);
    const node = model?.getNodeByBlockId(blockId);
    if (!model || node?.id == null) return false;
    showBlockInPane(model, node, blockId);
    // The pane may be on screen already, or not mounted yet: it flashes where it is once it can be seen,
    // without taking the focus the caller chose not to move.
    emitPaneLocate(blockId, { focus: false });
    return true;
}

/** One text value of a pane's meta, trimmed, or nothing. */
function blockMetaText(blockId: string, key: string): string | undefined {
    const v = MOS.getObjectValue<Block>(MOS.makeORef("block", blockId))?.meta?.[key];
    return typeof v === "string" && v.trim() ? v.trim() : undefined;
}

/** The pane's own name, for the notice. */
function blockName(blockId: string): string {
    const meta = MOS.getObjectValue<Block>(MOS.makeORef("block", blockId))?.meta;
    const name = [meta?.["agentName"], meta?.["title"], meta?.["name"]].find((v) => typeof v === "string" && v.trim());
    return typeof name === "string" ? name.trim() : t("revealBlock.thatPane");
}

/** Two animation frames: what a tab switch schedules for after its RPC (a refocus) has had its turn. */
const twoFrames = () =>
    new Promise<void>((resolve) =>
        typeof requestAnimationFrame === "function"
            ? afterTwoFrames(resolve)
            : setTimeout(resolve, 32)
    );

const requestedTabs = createRequestedTabs();

/** How long after a switch to another window's pane a focus return to this window is watched for. Some window
 *  managers hand active back to the window the person clicked a couple of seconds after a programmatic raise. */
const KEEP_RAISED_WINDOW_MS = 5000;
/** Wait this long after this window regains focus for a real click's pointerdown to arrive; none means the OS moved it. */
const RAISE_RETRY_AFTER_MS = 250;
const MAX_RAISE_RETRIES = 2;

/**
 * After a switch to another window's pane that required the window brought to the front, watch briefly for this
 * (source) window getting focus back without the person pressing anything. When that happens (the manager or CEF
 * handing active back, rather than a click), ask the host to raise the revealed window again; say why if it still
 * cannot be kept in front.
 */
function keepRevealedWindowRaised(blockId: string, windowId: string): void {
    if (typeof window === "undefined" || typeof document === "undefined") return;
    const started = performance.now();
    let attempts = 0;
    let done = false;
    let retryTimer: ReturnType<typeof setTimeout> | null = null;
    let expiry: ReturnType<typeof setTimeout> | null = null;
    const cleanup = () => {
        if (done) return;
        done = true;
        window.removeEventListener("focus", onFocus);
        document.removeEventListener("pointerdown", onUserInput, true);
        document.removeEventListener("keydown", onUserInput, true);
        if (retryTimer != null) clearTimeout(retryTimer);
        if (expiry != null) clearTimeout(expiry);
    };
    const fail = () => {
        publishRevealFailure(
            { id: 0, blockId, source: "picker", focusCaret: true, localOnly: false, quiet: false },
            "remote-failed",
            WINDOW_NOT_RAISED
        );
        cleanup();
    };
    const raiseAgain = async () => {
        retryTimer = null;
        if (done) return;
        if (performance.now() - started > KEEP_RAISED_WINDOW_MS) return cleanup();
        if (attempts >= MAX_RAISE_RETRIES) return fail();
        attempts++;
        const again = await raiseWindowById(windowId);
        if (done) return;
        const notRaised =
            again &&
            typeof again === "object" &&
            (!again.found || !again.raised || again.foreground === false || again.timed_out === true);
        if (notRaised) fail();
    };
    const onUserInput = () => cleanup();
    const onFocus = () => {
        if (done) return;
        if (performance.now() - started > KEEP_RAISED_WINDOW_MS) return cleanup();
        // Let a real click deliver its pointerdown first; this window taking focus with no press is the OS/CEF.
        if (retryTimer == null) retryTimer = setTimeout(() => void raiseAgain(), RAISE_RETRY_AFTER_MS);
    };
    window.addEventListener("focus", onFocus);
    document.addEventListener("pointerdown", onUserInput, true);
    document.addEventListener("keydown", onUserInput, true);
    expiry = setTimeout(cleanup, KEEP_RAISED_WINDOW_MS);
}

/**
 * Give a pane its own node (a normal insert) when its tab lists it but the tab's layout has none, so it can be
 * shown. Not for a parked agent (it has no pane by design; opening it attaches one) and not before the tab's
 * layout has a tree to put it in.
 */
function adoptUnplacedBlock(tabId: string, blockId: string): boolean {
    if (atoms.activeTabId() !== tabId) return false;
    const model = getLayoutModelForTabById(tabId);
    if (!model?.treeState.rootNode || model.getNodeByBlockId(blockId)?.id != null) return false;
    if (!MOS.getObjectValue<Tab>(MOS.makeORef("tab", tabId))?.blockids?.includes(blockId)) return false;
    const block = MOS.getObjectValue<Block>(MOS.makeORef("block", blockId));
    if (!block || isParkedMeta(block.meta)) return false;
    console.warn(`[reveal] adopted a pane the tab lists but its layout had no node for: block=${blockId} tab=${tabId}`);
    const insert: LayoutTreeInsertNodeAction = {
        type: LayoutTreeActionType.InsertNode,
        node: newLayoutNode(undefined, undefined, undefined, { blockId }),
        magnified: false,
        focused: false,
    };
    model.treeReducer(insert);
    return true;
}

/** A parked agent the tab still lists, in a loaded layout with no node for it: it has no pane by design, and none is made. */
function parkedInTabWithoutNode(tabId: string, blockId: string): boolean {
    const model = getLayoutModelForTabById(tabId);
    if (atoms.activeTabId() !== tabId || !model?.treeState.rootNode || model.getNodeByBlockId(blockId)?.id != null) return false;
    return isParkedMeta(MOS.getObjectValue<Block>(MOS.makeORef("block", blockId))?.meta);
}

/** The real tabs, layouts and focus the selection machine drives. */
const liveDeps: SelectionDeps = {
    async resolve(intent) {
        const tabId = await findTabHolding(intent.blockId, intent.tabHint);
        // Not in this window's tabs: another window may show it (the handoff asks srv).
        if (!tabId) return { where: "other" };
        // The active tab is the committed one: an earlier request's switch to another tab may still be
        // on its way and would take the window off this one, so this request switches too.
        return { where: "here", tabId, active: atoms.activeTabId() === tabId && !requestedTabs.pendingElsewhere(tabId) };
    },
    switchTab(tabId) {
        requestedTabs.asked(tabId);
        return setActiveTab(tabId); // no-op when already active
    },
    // The tab must be the committed active one as well: a kept-alive layout is already there when the
    // switch replies, and the workspace push that makes the tab active can land after that reply.
    layoutHas: (tabId, blockId) =>
        atoms.activeTabId() === tabId && getLayoutModelForTabById(tabId)?.getNodeByBlockId(blockId)?.id != null,
    adoptUnplaced: adoptUnplacedBlock,
    cannotBePlaced: parkedInTabWithoutNode,
    stillListed: (tabId, blockId) => MOS.getObjectValue<Tab>(MOS.makeORef("tab", tabId))?.blockids?.includes(blockId) ?? true,
    stillWaiting(intent: Intent, on: string) {
        console.warn(`[select] still working on ${intent.blockId} (asked by ${intent.source}): waiting for ${on}`);
        // Said even for a `quiet` request: quiet keeps a failure to the caller, and this is not one. Without it a
        // request that waits has no word on screen.
        pushNotification({
            id: `reveal-waiting:${intent.blockId}`,
            icon: "fa-hourglass-half",
            title: blockName(intent.blockId),
            message: stillWaitingText(blockName(intent.blockId), on),
            timestamp: new Date().toISOString(),
            type: "info",
            expiration: Date.now() + 8000,
        });
    },
    show(tabId, blockId) {
        const model = getLayoutModelForTabById(tabId);
        const node = model?.getNodeByBlockId(blockId);
        if (!model || node?.id == null) throw new Error("the pane left its layout");
        showBlockInPane(model, node, blockId);
    },
    focus(tabId, blockId, caret) {
        const model = getLayoutModelForTabById(tabId);
        const node = model?.getNodeByBlockId(blockId);
        if (!model || node?.id == null) throw new Error("the pane left its layout");
        model.focusNode(node.id);
        // After the switch: a hidden kept-alive tab is still registered and would otherwise take the
        // caret while invisible. Also covers focusNode's early return when the pane was already focused.
        if (caret) giveBlockFocus(blockId);
    },
    settle: twoFrames,
    verify(tabId, blockId) {
        const model = getLayoutModelForTabById(tabId);
        const node = model?.getNodeByBlockId(blockId);
        if (!model || node?.id == null) return { gone: true };
        if (atoms.activeTabId() !== tabId) return { ok: false, detail: "the window tab is not the active one" };
        const active = node.data?.activeBlockId ?? node.data?.blockId;
        if (active && active !== blockId) return { ok: false, detail: "the pane shows another member" };
        if (node.minimized) return { ok: false, detail: "the pane is still minimized" };
        if (model.magnifiedNodeId && model.magnifiedNodeId !== node.id) return { ok: false, detail: "another pane is magnified" };
        if (model.treeState.focusedNodeId !== node.id) return { ok: false, detail: "the pane is not the focused one" };
        return { ok: true };
    },
    handoff: (blockId, requireRaised) => revealInOtherWindow(blockId, requireRaised === true),
    flash: (blockId) => emitPaneLocate(blockId),
    notify(intent: Intent, reason: string, detail?: string) {
        // A block that is not in this window, asked for in this window only, is not a failure to tell the
        // user about: the caller has the answer (false) and may look elsewhere.
        if (intent.quiet || (intent.localOnly && reason === "not-found")) return;
        publishRevealFailure(intent, reason, detail);
    },
    setTimer: (fn, ms) => setTimeout(fn, ms),
    clearTimer: (h) => clearTimeout(h as ReturnType<typeof setTimeout>),
    now: () => Date.now(),
};

/** The failure notice of a reveal (the selection machine's, or a caller's that held it back to decide first). */
function publishRevealFailure(intent: Intent, reason: string, detail?: string): void {
    pushNotification({
        icon: "fa-triangle-exclamation",
        title: t("revealBlock.couldNotShow", { name: blockName(intent.blockId) }),
        message: failText(reason, detail),
        timestamp: new Date().toISOString(),
        type: "info",
        expiration: Date.now() + 5000,
        debug: {
            blockId: intent.blockId,
            tabId: intent.tabHint,
            agentId: blockMetaText(intent.blockId, "agentId"),
            agentName: blockMetaText(intent.blockId, "agentName"),
            code: `reveal:${reason}`,
            detail: {
                source: intent.source,
                reason,
                intent: { id: intent.id, focusCaret: intent.focusCaret, localOnly: intent.localOnly },
                selectionTrace: selectionTrace.entries().slice(-20).map((e) => `${new Date(e.at).toISOString()} ${e.line}`),
            },
        },
    });
}

/**
 * Tell the person why a pane could not be shown, for a caller that asked for a `quiet` reveal so it could first
 * decide whether the failure is one (a block in no pane is replaced, and that is no failure).
 */
export function tellRevealFailure(blockId: string, failure: { reason: string; detail?: string }, source: string): void {
    if (failure.reason === "superseded" || failure.reason === "not-found") return;
    publishRevealFailure({ id: 0, blockId, source, focusCaret: true, localOnly: true, quiet: false }, failure.reason, failure.detail);
}

const selectionTrace = createSelectionTrace();
const selection = createSelectionRunner(liveDeps, selectionTrace);
let selectionEpochValue = 0;
/** A counter that advances when a newer selection starts in this window (a reveal request, or the user moving), not
 *  when an older request makes progress; a delayed follow-up compares it to see whether it was replaced since it began. */
export function selectionEpoch(): number {
    return selectionEpochValue;
}
(globalThis as { __selectionTrace?: () => string[] }).__selectionTrace = () =>
    selectionTrace.entries().map((e) => `${new Date(e.at).toISOString()} ${e.line}`);

// The user switched window tab on their own while a request was in flight: that request ends, not
// retried. Started with the first request, not at import: this module is loaded early, inside import
// cycles, where the window's atoms are not yet there to read.
let watchingUserMoves = false;
function watchUserMoves(): void {
    if (watchingUserMoves) return;
    watchingUserMoves = true;
    createRoot(() => {
        createEffect(() => {
            const active = atoms.activeTabId();
            const state = selection.state();
            // A tab this runner asked for (an earlier request's, committed late) is not the user moving.
            if ("tabId" in state && state.tabId !== active && !requestedTabs.isOurs(active)) {
                selectionEpochValue += 1;
                selection.userMoved();
            }
        });
    });
}

/**
 * Show `blockId` wherever it is, and resolve with whether it was shown: in this window if it's here,
 * else in the window that shows it. The selection machine (`app/selection`) owns it from the request to
 * a verified result: the newest request wins, a layout that is slow to arrive is waited for, what
 * was done is read back (one retry), the locate flash plays once it is settled, and a failure says
 * why in a quiet notice. A renderer can't drive another window's layout, so srv (`block.reveal`) tells
 * THAT window's renderer to reveal it (`block:reveal`, reveal-block-events.ts) and this one raises
 * that window. Spec §4.3.
 */
export function revealBlock(blockId: string, opts: RevealOptions = {}): Promise<SelectionResult> {
    // A reveal an agent or another window asked for moves the person's selection for them: not a step of the
    // window's trail of places (Back then returns to where the trail left the person).
    if (opts.source && NOT_THE_PERSON.has(opts.source)) return withoutTrail(() => revealBlockNow(blockId, opts));
    return revealBlockNow(blockId, opts);
}

/** The `source` of a reveal the person did not make. A click (the widget bar, a notice's Show button, the palette) is theirs. */
const NOT_THE_PERSON: ReadonlySet<string> = new Set(["api", "remote-window", "open"]);

async function revealBlockNow(blockId: string, opts: RevealOptions): Promise<SelectionResult> {
    watchUserMoves();
    const done = selectTrace.revealStarted(opts.source ?? "unknown", blockId);
    selectionEpochValue += 1;
    const result = await selection.select({
        blockId,
        source: opts.source,
        tabHint: opts.tabId,
        focusCaret: opts.focusCaret,
        localOnly: opts.localOnly,
        quiet: opts.quiet,
        requireRaised: opts.requireRaised,
    });
    done(!isFailure(result) || result.reason === "superseded", isFailure(result) ? result.reason : undefined);
    return result;
}

/**
 * Hand the block to the window that shows it and wait for that window's answer (`block:revealed`, through srv):
 * it showed the pane, could not, or its window closed first. srv waits for as long as that window is open, so the
 * call has a day, not the usual few seconds.
 */
export async function revealInOtherWindow(
    blockId: string,
    requireRaised = false
): Promise<{ outcome: RemoteOutcome; reason?: string; raise?: FocusWindowResult }> {
    let closedWorkspace: string | undefined;
    try {
        const r = await RpcApi.BlockRevealCommand(TabRpcClient, { block_id: blockId, await_ack: true, open_if_closed: true });
        closedWorkspace = r?.workspace_id;
        if (r?.found && r.window_id) {
            const raise = await raiseWindowById(r.window_id);
            if (r.revealed === true) {
                if (requireRaised) {
                    const notRaised =
                        raise &&
                        typeof raise === "object" &&
                        (!raise.found || !raise.raised || raise.foreground === false || raise.timed_out === true);
                    if (notRaised) return { outcome: "failed", reason: WINDOW_NOT_RAISED, raise };
                    keepRevealedWindowRaised(blockId, r.window_id);
                }
                return { outcome: "revealed", raise };
            }
            if (r.revealed === false) return { outcome: "failed", reason: r.reason, raise };
            return { outcome: "timeout", raise };
        }
    } catch (e) {
        // An older srv without block.reveal: fall back below.
        console.warn("[reveal-block] block.reveal failed", { blockId, error: String(e) });
    }
    const moved = await activateTabInOtherWorkspace(blockId);
    if (moved) return { outcome: "revealed", raise: moved.raise };
    return closedWorkspace ? openClosedWorkspace(closedWorkspace) : { outcome: "not-found" };
}

/**
 * The pane's workspace is open in no window: open a window on it, as a click on the pane's toast does. srv
 * parked the pane for that window (`notify.takeactivation`), which shows it once it has loaded.
 */
async function openClosedWorkspace(workspaceId: string): Promise<{ outcome: RemoteOutcome; reason?: string }> {
    try {
        await getApi().openWorkspaceInNewWindow(workspaceId);
        return { outcome: "revealed" };
    } catch (e) {
        console.warn("[reveal-block] couldn't open a window on the pane's workspace", { workspaceId, error: String(e) });
        return { outcome: "failed", reason: WORKSPACE_CLOSED };
    }
}

/**
 * Raise the window whose `Window` oid is `windowId`, and say what the host made of it (`undefined`: no
 * such window instance, or the host could not be asked).
 */
async function raiseWindowById(windowId: string): Promise<FocusWindowResult | undefined> {
    try {
        const instances = await getApi().listWindowInstances();
        const instance = instances.find((i) => i.windowId === windowId);
        return instance?.label ? await getApi().focusWindow(instance.label) : undefined;
    } catch (e) {
        console.warn("[reveal-block] focusWindow failed", { windowId, error: String(e) });
        return undefined;
    }
}

/** The object at `oref`, cached or fetched; `null` when srv has no such row
 *  (`Client.windowids` can hold stale ids), so one bad id doesn't end a scan. */
export async function loadObject<T extends MuxObj>(otype: string, oid: string): Promise<T | null> {
    const oref = MOS.makeORef(otype, oid);
    try {
        return MOS.getObjectValue<T>(oref) ?? (await MOS.reloadMuxObject<T>(oref)) ?? null;
    } catch {
        return null;
    }
}

/** Fallback when srv can't name an open window for the block: activate its
 *  tab in the workspace that holds it and raise that workspace's window.
 *  Selects the window tab, not the pane or its tab. */
async function activateTabInOtherWorkspace(blockId: string): Promise<{ raise?: FocusWindowResult } | null> {
    // We need Tab.blockids to find which tab holds the block: layout models for
    // other windows' tabs aren't available in this renderer.
    // Walk the open windows, not WorkspaceService.ListWorkspaces: that skips
    // unnamed workspaces, which is what an ordinary or torn-off window holds.
    const ws = workspace();
    const client = await ClientService.GetClientData();
    for (const windowId of client?.windowids ?? []) {
        const win = await loadObject<MuxWindow>("window", windowId);
        if (!win?.workspaceid || win.workspaceid === ws?.oid) continue;
        const wsData = await loadObject<Workspace>("workspace", win.workspaceid);
        if (!wsData) continue;
        const allTabIds = [...(wsData.pinnedtabids ?? []), ...(wsData.tabids ?? [])];
        for (const tabId of allTabIds) {
            const tab = await loadObject<Tab>("tab", tabId);
            if (!tab?.blockids?.includes(blockId)) continue;
            await WorkspaceService.SetActiveTab(wsData.oid, tabId);
            return { raise: await raiseWindowById(windowId) };
        }
    }
    return null;
}
