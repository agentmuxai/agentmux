// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Block component model registry — split out of global.ts. Import it from
// here: global.ts does not re-export it.

import { takeFloatRequest } from "./float-modifier";
import { recordBlockOpened } from "./shortcuts-recent";
import { createSignal, type Accessor } from "solid-js";
import { getLayoutModelForStaticTab } from "@/layout/index";
import { cleanupBlockAtomCache } from "./block-atom-cache";
import { createBlock } from "./block-layout-actions";
import { blockComponentModelMap } from "./block-component-models";
import { setBlockMeta, setBlockMetaClaiming } from "./block-meta";
import { giveBlockFocus } from "./focusManager";


// Codex P1/P2 on PR #3187: `pane-leaf-chrome.tsx`'s keep-alive terminal tabs
// (SPEC_PANE_TAB_SWITCH_CHROME_STABILITY_2026_09_07.md's keep-alive
// follow-up) mount EVERY stack member's `<Block>` simultaneously, not just
// the active one — each still registers itself here under its own blockId,
// same as always. Every existing consumer of the two "all panes" functions
// below (`TermViewModel.multiInputHandler`'s keystroke broadcast,
// `zoom.ts`'s all-panes stepper, `keymodel.ts`'s multi-input-eligible
// terminal count) assumes one registry entry == one currently-visible pane
// — true before keep-alive (a dormant stack member was simply unmounted and
// therefore never registered at all), no longer true now that a hidden
// terminal tab stays mounted AND registered.
//
// ReAgent P1 on this PR: a first version of this fix filtered via
// `getLayoutModelForStaticTab().getNodeByBlockId(blockId)`, comparing the
// found leaf's own (always-active) `data.blockId` — but
// `getLayoutModelForStaticTab()` only resolves the CURRENTLY ACTIVE TAB's
// own tree (`atoms.activeTabId()`). A block belonging to any OTHER (open
// but not front-most) tab can never be found by that lookup at all, so
// that version silently excluded every pane in every background TAB too —
// far broader than the actual dormant-stack-member scope this exists to
// cover, and a real regression for `stepAllPanes` (which its own spec,
// SPEC_CTRL_SHIFT_SCROLL_ZOOM_ALL_PANES_2026_09_07.md, defines as
// "every pane in the current window", not just the active tab).
//
// Fixed by tracking dormancy explicitly instead of re-deriving it from a
// tab-scoped layout lookup: `pane-leaf-chrome.tsx`'s keep-alive rendering
// is the ONE place that actually knows "this blockId is a currently-hidden
// stack member," so it marks that directly via `setKeepAliveBlockDormant`
// below — no layout/tab resolution involved at all, so cross-tab panes are
// never touched by this filter. A no-op for every non-keep-alive pane
// type and for a block in any other tab: nothing ever marks those,
// so they're never excluded.
const dormantKeepAliveBlockIds = new Set<string>();

// Reactive mirror of `dormantKeepAliveBlockIds`, per-blockId, lazily
// created. `dormantKeepAliveBlockIds` itself stays a plain Set — every
// existing reader of it (`getAllBlockComponentModels` etc.) is a point-in-time
// snapshot read, not a reactive one, and changing that isn't needed here.
// This exists for the opposite kind of consumer: something reactively
// watching ONE specific blockId's own dormancy — added for agent keep-alive
// (SPEC_PANE_TAB_SWITCH_CHROME_STABILITY_2026_09_07.md's follow-up) so a
// backgrounded-but-mounted agent tab can pause user-facing side effects
// (auto-timeout answers, auto-retry) that must not fire while nobody can see
// or interrupt them, and resume when the tab becomes visible again.
const dormantSignals = new Map<string, [Accessor<boolean>, (v: boolean) => void]>();

function dormantSignalFor(blockId: string): [Accessor<boolean>, (v: boolean) => void] {
    let sig = dormantSignals.get(blockId);
    if (!sig) {
        sig = createSignal<boolean>(dormantKeepAliveBlockIds.has(blockId));
        dormantSignals.set(blockId, sig);
    }
    return sig;
}

/**
 * Reactive read of whether `blockId` is CURRENTLY a hidden, kept-alive stack
 * member — see `setKeepAliveBlockDormant`'s doc comment for what that means.
 * Defaults to `false` (not dormant) for any blockId never marked, which is
 * correct both for a block that's simply active/visible and for one that
 * doesn't live under a keep-alive pane type at all.
 */
export function isBlockDormant(blockId: string): Accessor<boolean> {
    return dormantSignalFor(blockId)[0];
}

/**
 * Marks `blockId` as a currently-HIDDEN, kept-alive stack member (a
 * terminal/agent tab that isn't the active one but stays mounted+registered
 * anyway) — called only by `pane-leaf-chrome.tsx`'s keep-alive rendering,
 * reactively, as a stack member's own visibility toggles. Clearing this
 * (dormant=false, including on that member's own unmount/tab-close) is
 * just as load-bearing as setting it: a stale `true` entry would silently
 * exclude an ordinary, currently-visible pane from every "all panes"
 * consumer forever.
 */
export function setKeepAliveBlockDormant(blockId: string, dormant: boolean) {
    if (dormant) {
        dormantKeepAliveBlockIds.add(blockId);
    } else {
        dormantKeepAliveBlockIds.delete(blockId);
    }
    dormantSignals.get(blockId)?.[1](dormant);
}

export function registerBlockComponentModel(blockId: string, bcm: BlockComponentModel) {
    blockComponentModelMap.set(blockId, bcm);
}

export function unregisterBlockComponentModel(blockId: string, owner?: BlockComponentModel) {
    // Owner-checked delete (SPEC_DRAG_SESSION_ARCHITECTURE_REFACTOR §3.4):
    // every tab stays mounted, so a block can be transiently mounted twice
    // (e.g. a dangling layout leaf during a cross-tab move). Registration is
    // last-writer-wins; without this check the FIRST mount's unmount deletes
    // the SECOND mount's live registration and tears down its atom cache —
    // leaving the surviving pane unreachable by focus routing (the
    // "non-responsive tab"). Callers pass the exact bcm they registered; the
    // delete only proceeds if that bcm still owns the key.
    if (owner !== undefined && blockComponentModelMap.get(blockId) !== owner) {
        return;
    }
    blockComponentModelMap.delete(blockId);
    // Safety net alongside pane-leaf-chrome.tsx's own onCleanup-driven
    // clear: a real unregistration means the dormancy marker (if any) can
    // never become meaningful again for this blockId.
    dormantKeepAliveBlockIds.delete(blockId);
    dormantSignals.delete(blockId);
    cleanupBlockAtomCache(blockId);
}

export function getBlockComponentModel(blockId: string): BlockComponentModel {
    return blockComponentModelMap.get(blockId);
}

/**
 * Diagnostic-only snapshot — added while investigating a 2026-09-20
 * latency/memory report. `dormantCount` is how many registered blocks are
 * currently marked as hidden-but-mounted keep-alive stack members
 * (`setKeepAliveBlockDormant`) — these stay registered (and keep pinning
 * their `block-atom-cache.ts`/`mos.ts` entries) until their stack member is
 * actually removed (tab closed within that pane), not just while dormant.
 * A `dormantCount` that only ever grows across a long session, for a
 * pane-stacking-heavy workflow, would point at that as a real (if narrower
 * than "every tab ever opened") contributor. See
 * `frontend/app/diag/atom-cache-diagnostic.ts`, which reports this
 * alongside the two atom-cache modules' own stats.
 */
export function getBlockComponentRegistryStats(): { registeredCount: number; dormantCount: number } {
    return { registeredCount: blockComponentModelMap.size, dormantCount: dormantKeepAliveBlockIds.size };
}

export function getAllBlockComponentModels(): BlockComponentModel[] {
    return Array.from(blockComponentModelMap.entries())
        .filter(([blockId]) => !dormantKeepAliveBlockIds.has(blockId))
        .map(([, bcm]) => bcm);
}

// `ViewModel`'s base interface does not declare `blockId` (concrete view
// models each carry it as their own implementation detail, not a common
// interface field), so a caller that needs BOTH the id and the model — e.g.
// zoom.ts's all-panes stepper — cannot recover it from a plain
// getAllBlockComponentModels() value. The map is already keyed on blockId;
// this just exposes that key alongside its value instead of discarding it.
export function getAllBlockComponentModelEntries(): [string, BlockComponentModel][] {
    return Array.from(blockComponentModelMap.entries()).filter(([blockId]) => !dormantKeepAliveBlockIds.has(blockId));
}

export function getFocusedBlockId(): string {
    const layoutModel = getLayoutModelForStaticTab();
    const focusedLayoutNode = layoutModel.focusedNode();
    return focusedLayoutNode?.data?.blockId;
}

export function refocusNode(blockId: string) {
    if (blockId == null) {
        blockId = getFocusedBlockId();
        if (blockId == null) return;
    }
    const layoutModel = getLayoutModelForStaticTab();
    const layoutNodeId = layoutModel.getNodeByBlockId(blockId);
    if (layoutNodeId?.id == null) return;
    layoutModel.focusNode(layoutNodeId.id);
    // Explicit, not left to focusNode()'s reducer hook: focusNode() no-ops
    // when the node is already the focused one, and callers still expect the
    // caret to land.
    giveBlockFocus(blockId);
}

/**
 * `createBlock`, then un-magnify the pane that was magnified when it was asked: a new pane made under a magnified
 * one is hidden behind it, so the click would answer with nothing on screen.
 */
async function createVisibleBlock(def: BlockDef): Promise<string> {
    const model = getLayoutModelForStaticTab();
    const magnified = model?.magnifiedNodeId;
    const blockId = await createBlock(def);
    // No cover over the tab: this is not a restore, and the new pane shows its own loading.
    if (magnified && model.magnifiedNodeId === magnified) model.magnifyNodeToggle(magnified, true, false);
    return blockId;
}

/**
 * Open or focus a pane by view type.
 * If a block with the given viewType already exists in the current tab's layout,
 * show and focus it (restoring a minimized pane and switching to its tab in a stack),
 * first merging `focusMeta` into its meta (a section to show, say).
 * One in another tab or window is left alone: the click never switches tabs or windows, so a new
 * block is created here from blockDef (defaults to `{ meta: { view: viewType } }`).
 */
export async function openOrFocusPaneByView(
    viewType: string,
    blockDef?: BlockDef,
    focusMeta?: MetaType
): Promise<void> {
    await openOrFocusPaneIdByView(viewType, blockDef, focusMeta);
}

/**
 * `openOrFocusPaneByView`, resolving to the id of the block it focused or created.
 * `switchTabs`: a pane of the view open in another tab of this window is gone to (the tab switches) instead of a
 * second one being opened here. For an ask that is "show me that pane" (Help's Show), not a widget click.
 */
export async function openOrFocusPaneIdByView(
    viewType: string,
    blockDef?: BlockDef,
    focusMeta?: MetaType,
    opts: { switchTabs?: boolean; originBlockId?: string } = {}
): Promise<string | undefined> {
    // A Ctrl+click (Cmd on macOS) on a way to open it: a floating window of its own, even where one is
    // already open (float-modifier.ts).
    if (takeFloatRequest()) {
        const def = blockDef ?? { meta: { view: viewType } };
        const floating = await (await import("./open-floating")).openBlockFloating(
            focusMeta != null ? { ...def, meta: { ...def.meta, ...focusMeta } } : def
        );
        if (floating) {
            recordBlockOpened(def);
            return floating;
        }
    }
    // Loaded here, not at the top: reveal-block reaches back into this module and the store.
    const { revealOrOpen, outcomeBlockId } = await import("@/app/util/reveal-or-open");
    const { showBlockInPane, findOpenBlockByView, revealBlock, isUnplacedInShownTab, tellRevealFailure } = await import("@/app/util/reveal-block");
    const { paneScope } = await import("./widget-singleton");
    const { emitPaneLocate } = await import("@/app/util/pane-locate");
    const { appRevealDeps } = await import("@/app/util/reveal-app-scope");
    const { paneIdentity } = await import("@/app/util/pane-identity");
    // Read only to tell an agent's, a document's or a profile's pane from another of the view.
    const MOS = paneIdentity(viewType, blockDef?.meta) ? (await import("./global")).MOS : undefined;
    const outcome = await revealOrOpen(
        { view: viewType, blockDef, focusMeta, source: "widget", scope: paneScope(viewType, blockDef?.meta), currentTabOnly: !opts.switchTabs },
        {
            recordOpened: recordBlockOpened,
            findMounted(view, identity) {
                const layoutModel = getLayoutModelForStaticTab();
                // A cross-link clicked inside a pane (the Trigger card's Open job) stays in that pane:
                // another pane of the view may be mounted before it in the same tab.
                if (opts.originBlockId) {
                    const originBlockId = opts.originBlockId;
                    const originModel = blockComponentModelMap.get(originBlockId)?.viewModel;
                    const node = layoutModel.getNodeByBlockId(originBlockId);
                    if (node?.id != null && originModel?.viewType === view) {
                        return {
                            here: {
                                blockId: originBlockId,
                                showAndFocus() {
                                    showBlockInPane(layoutModel, node, originBlockId);
                                    layoutModel.focusNode(node.id);
                                    giveBlockFocus(originBlockId);
                                    emitPaneLocate(originBlockId, { again: true });
                                },
                            },
                        };
                    }
                }
                // In another tab of this window: the most recently registered one.
                let elsewhere: string | undefined;
                for (const bcm of blockComponentModelMap.values()) {
                    if (bcm.viewModel?.viewType !== view) continue;
                    const blockId = (bcm.viewModel as any).blockId as string | undefined;
                    if (!blockId) continue;
                    if (identity != null && paneIdentity(view, MOS?.getObjectValue<Block>(MOS.makeORef("block", blockId))?.meta) !== identity) continue;
                    const node = layoutModel.getNodeByBlockId(blockId);
                    if (node?.id != null) {
                        // In the shown tab: show it, then focus it. focusNode alone leaves a minimized pane
                        // collapsed and a background tab of a pane's stack hidden. Then the locate flash, as
                        // for every path that brings an existing pane to the front: a pane already on screen
                        // would otherwise answer the click with nothing visible
                        // (SPEC_PANE_LOCATE_FLASH_ONE_FRAMEWORK_2026_11_08.md §3.1; the other paths flash
                        // from revealBlock).
                        return {
                            here: {
                                blockId,
                                showAndFocus() {
                                    showBlockInPane(layoutModel, node, blockId);
                                    layoutModel.focusNode(node.id);
                                    giveBlockFocus(blockId);
                                    emitPaneLocate(blockId, { again: true });
                                },
                            },
                        };
                    }
                    elsewhere = blockId;
                }
                return { elsewhere };
            },
            findInWindow: findOpenBlockByView,
            findInShownTab: (view, identity) => findOpenBlockByView(view, identity, { shownTabOnly: true }),
            isUnplaced: isUnplacedInShownTab,
            // The pane is focused right after: a link's claim in the meta claims it first.
            setMeta: setBlockMetaClaiming,
            // This window only: the pane is in one of its tabs.
            // Quiet: a block in no pane is replaced, and `tell` speaks only when the click ends in a failure.
            revealInWindow: (blockId) => revealBlock(blockId, { source: "widget", localOnly: true, quiet: true }),
            tell: (blockId, failure) => tellRevealFailure(blockId, failure, "widget"),
            create: createVisibleBlock,
            app: appRevealDeps,
        }
    );
    return outcomeBlockId(outcome);
}
