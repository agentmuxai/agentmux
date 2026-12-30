// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The executor's hands in a window (`open.ts` `ExecutorDeps`). A person's open goes through the window's own
 * `openOrFocusPaneIdByView`; an agent's is found in or added to its own tab without moving focus. Loaded on the first
 * open, so the parser and the registry stay free of the store.
 */

import { openOrFocusPaneIdByView } from "@/app/store/block-component-registry";
import { setBlockMeta } from "@/app/store/block-meta";
import { atoms, lanInstancesAtom, MOS, workspace } from "@/app/store/global";
import { getHostName, openLink } from "@/app/store/misc-utils";
import { runGesture } from "@/app/store/pane-history";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { t } from "@/app/i18n/i18n";
import { nextAnnouncement } from "@/app/notification/toast-announcer";
import { emitPaneLocate } from "@/app/util/pane-locate";
import { peersOf } from "./open-host";
import { hostSurface } from "@/util/host-caps";
import { paneIdentity } from "@/app/util/pane-identity";
import { findTabHolding, showBlockWithoutFocus } from "@/app/util/reveal-block";
import { readClaimStamps } from "@/util/link-focus";
import { DEST_META, type PanePlan } from "./destination-meta";
import type { ExecutorDeps, PaneFacts, PersonInput } from "./open";

/** Panes the person has pressed or typed in, and when the person last typed: read from the document, once. */
const used = new Set<string>();
const input: PersonInput = { lastKeyAt: Number.NEGATIVE_INFINITY, recording: false, composing: false };
let watching = false;

function watchPerson(): void {
    if (watching || typeof document === "undefined") return;
    watching = true;
    const mark = (ev: Event) => {
        const el = ev.target instanceof Element ? ev.target.closest("[data-blockid]") : null;
        const id = el?.getAttribute("data-blockid");
        if (id) used.add(id);
    };
    document.addEventListener("pointerdown", mark, true);
    document.addEventListener(
        "keydown",
        (ev) => {
            input.lastKeyAt = performance.now();
            mark(ev);
        },
        true
    );
    document.addEventListener("compositionstart", () => (input.composing = true), true);
    document.addEventListener("compositionend", () => (input.composing = false), true);
}

function blockOf(blockId: string): Block | undefined {
    return MOS.getObjectValue<Block>(MOS.makeORef("block", blockId));
}

function tabOfSync(blockId: string): string | undefined {
    const ws = workspace();
    for (const tabId of [...(ws?.pinnedtabids ?? []), ...(ws?.tabids ?? [])]) {
        if (MOS.getObjectValue<Tab>(MOS.makeORef("tab", tabId))?.blockids?.includes(blockId)) return tabId;
    }
    return undefined;
}

async function blocksOfTab(tabId: string): Promise<string[]> {
    const ref = MOS.makeORef("tab", tabId);
    const tab = MOS.getObjectValue<Tab>(ref) ?? (await MOS.reloadMuxObject<Tab>(ref));
    return tab?.blockids ?? [];
}

function identityOf(plan: PanePlan): string | undefined {
    return paneIdentity(plan.view, plan.meta);
}

/** A pane's claim stamp (destination-meta.ts `placeClaim`), for the focus claim (util/link-focus.ts). */
function claimStampOf(blockId: string): number | undefined {
    const at = blockOf(blockId)?.meta?.[DEST_META.placeClaim];
    return typeof at === "number" ? at : undefined;
}

/** The window reads the claim a link writes into a pane's meta (util/link-focus.ts F1). Before the first open of a place
 *  in this window: the resolver's, and an opener of its own (the Audit's rows). */
function readPaneClaims(): void {
    readClaimStamps(claimStampOf);
}

/**
 * `meta`, the place a person's own click opens with an opener of its own (the Audit's rows, a Kanban task by its id),
 * claiming the pane's default focus from the pane's first moment and asking the place to take focus once shown
 * (SPEC_DEEP_LINK_FOCUS_2026_11_30.md F1, G13), as the resolver does for a place it opens.
 */
function claimedForPerson(meta: Record<string, unknown>): MetaType {
    return { ...claimedPlace(meta), [DEST_META.placeFocus]: true } as MetaType;
}

/** `meta` with only the claim, for a view that focuses the place itself and so reads no person's ask (Settings'
 *  Keyboard rows: only a person's click asks for one). */
export function claimedPlace(meta: Record<string, unknown>): MetaType {
    readPaneClaims();
    return { ...meta, [DEST_META.placeClaim]: Date.now() } as MetaType;
}


/** Where this app runs (deep links build 4): the computers on its network and its own name, for a link's `host`; its
 *  surface, for a view the surface lacks. */
function whereItRuns(): Pick<ExecutorDeps, "peers" | "thisComputer" | "surface"> {
    return { peers: () => peersOf(lanInstancesAtom()), thisComputer: () => getHostName(), surface: () => hostSurface() };
}
/** Whether `tabId` is one of this window's workspace's tabs, pinned or not. */
function tabInWorkspace(tabId: string): boolean {
    const ws = workspace();
    return [...(ws?.pinnedtabids ?? []), ...(ws?.tabids ?? [])].includes(tabId);
}

/** A person's open: a new or floating pane through the host, else this window's own pane opener. */
async function openPersonPane(
    plan: PanePlan,
    how: { newPane: boolean; floating: boolean; originBlockId?: string }
): Promise<string | undefined> {
    const def: BlockDef = { meta: plan.meta as MetaType };
    if (how.floating || how.newPane) {
        const res = await RpcApi.PaneOpenCommand(
            TabRpcClient,
            { view: plan.view, meta: plan.meta as MetaType, tab_id: atoms.activeTabId(), ...(how.floating ? { floating: true } : { new: true }) },
            {}
        );
        return res?.block_id;
    }
    return openOrFocusPaneIdByView(
        plan.view,
        def,
        plan.focusMeta as MetaType,
        how.originBlockId ? { originBlockId: how.originBlockId } : undefined
    );
}

export function windowDeps(): ExecutorDeps {
    watchPerson();
    readPaneClaims();
    return {
        now: () => performance.now(),
        sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
        translate: (key) => t(key),
        gesture: runGesture,
        openForPerson: openPersonPane,
        async findPane(plan, tabId) {
            const tab = tabId ?? atoms.activeTabId();
            const identity = identityOf(plan);
            for (const blockId of await blocksOfTab(tab)) {
                const meta = blockOf(blockId)?.meta;
                if (meta?.view === plan.view && (identity == null || paneIdentity(plan.view, meta) === identity)) return blockId;
            }
            return null;
        },
        setMeta: (blockId, meta) => setBlockMeta(blockId, meta as MetaType),
        async showWithoutFocus(blockId) {
            await showBlockWithoutFocus(blockId, { tabId: (await findTabHolding(blockId)) ?? undefined });
        },
        async openWithoutFocus(plan, at) {
            const res = await RpcApi.PaneOpenCommand(
                TabRpcClient,
                {
                    view: plan.view,
                    meta: plan.meta as MetaType,
                    focus: false,
                    new: true,
                    ...(at.tabId ? { tab_id: at.tabId } : {}),
                    ...(at.besideBlockId ? { split_reference_block_id: at.besideBlockId, split_direction: "right" } : {}),
                },
                {}
            );
            return res?.block_id;
        },
        async stackOnto(plan, blockId) {
            const res = await RpcApi.PaneOpenCommand(
                TabRpcClient,
                { view: plan.view, meta: plan.meta as MetaType, focus: false, new: true, stack_onto_block_id: blockId },
                {}
            );
            return res?.block_id;
        },
        paneFacts(blockId): PaneFacts | undefined {
            const meta = blockOf(blockId)?.meta;
            if (!meta) return undefined;
            const view = String(meta.view ?? "");
            // Read as the strictest case: an agent pane, a terminal and an editor are each taken to hold work.
            return {
                view,
                agentRunning: view === "agent",
                termProcess: view === "term",
                editorDirty: view === "editor",
                usedByPerson: used.has(blockId),
            };
        },
        tabOf: tabOfSync,
        shownTab: () => atoms.activeTabId() ?? undefined,
        ...whereItRuns(),
        tabExists: tabInWorkspace,
        async settingExists(id) {
            const { SETTINGS_INDEX } = await import("@/app/view/settings/settings-index");
            return SETTINGS_INDEX.some((e) => e.id === id);
        },
        async vaultEntryExists(linkId) {
            const { refreshVault, vaultEntries } = await import("@/app/view/vault/vault-store");
            // Read again only when the list shown lacks it: each read re-creates the pane's rows (and the place's mark).
            if ((vaultEntries() ?? []).some((e) => e.link_id === linkId)) return true;
            await refreshVault();
            return (vaultEntries() ?? []).some((e) => e.link_id === linkId);
        },
        async connectorExists(key) {
            // The cards are the connectors themselves, not the person's accounts: every key is there with none.
            const { connectorEntries } = await import("@/app/view/connectors/connector-entries");
            // A Google service's name is a row of the Google tile.
            const { linkTarget } = await import("@/app/view/connectors/google-tile");
            return connectorEntries([], null).some((e) => e.key === linkTarget(key).key);
        },
        locate: (blockId) => emitPaneLocate(blockId, { focus: false }),
        announce: announcePolite,
        personInput: () => ({ ...input }),
        openExternal: (url) => openLink(url),
        async openBrowserPane(url, floating) {
            const res = await RpcApi.PaneOpenCommand(TabRpcClient, { view: "browser", url, tab_id: atoms.activeTabId(), ...(floating ? { floating: true } : {}) }, {});
            return res?.block_id;
        },
    };
}

let region: HTMLElement | undefined;

/** The executor's polite live region: one, made on first use, read by screen readers, never focused (G13). */
function announcePolite(text: string): void {
    if (typeof document === "undefined") return;
    if (!region || !region.isConnected) {
        region = document.createElement("div");
        region.className = "toast-announcer";
        region.setAttribute("role", "status");
        region.setAttribute("aria-live", "polite");
        region.setAttribute("aria-atomic", "true");
        region.setAttribute("data-testid", "deeplink-announcer");
        document.body.appendChild(region);
    }
    // The same words twice are read twice.
    region.textContent = nextAnnouncement(region.textContent ?? "", text);
}
