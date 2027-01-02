// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { confirmClosingUnsaved, unsavedBlocks } from "@/app/view/editor/editor-unsaved";
import { revealForQuestion } from "@/app/view/editor/editor-unsaved-reveal";
import { t } from "@/app/i18n/i18n";
import { Block, resolveEffectiveViewType } from "@/app/block/block";
import { PaneLeafChrome } from "@/app/tab/pane-leaf-chrome";
import { PinnedPaneDisplayed } from "@/app/workspace/pinned-pane-displayed";
import { ContextMenuModel } from "@/app/store/contextmenu";
import { ModalLayer } from "@/element/ModalLayer";
import { CenteredDiv } from "@/element/quickelems";
import logoUrl from "@/app/asset/logo-mark.svg?url";
import { ContentRenderer, NodeModel, PreviewRenderer } from "@/layout/index";
import { TileLayout } from "@/layout/lib/TileLayout.platform";
import type { BeforeDeleteHooks } from "@/layout/lib/types";
import { effectiveStack } from "@/layout/lib/layoutStack";
import { TileLayoutContents } from "@/layout/lib/types";
import { atoms, getApi, getHostName, getUserName, isDev, pushNotification } from "@/store/global";
import { createNewPaneBlock } from "@/store/block-layout-actions";
import * as services from "@/store/services";
import * as MOS from "@/store/mos";
import { buildPaneWidgetMenuItems } from "@/app/window/action-widgets-config";
import { askInPane, CloseBusyConfirm } from "@/app/tab/pane-close-confirms";
import {
    busyMembers,
    closesWithShutdownLog,
    describeBusyMember,
    membersToProbe,
    type PaneCloseProbe,
} from "@/app/tab/pane-close-guard";
import { closeWithShutdownLog, isClosingWithLog } from "@/app/view/agent/shutdown/close-with-log";
import { agentsKeepRunning, noteKeepsRunning, parkedAgentOf } from "@/app/view/agent/shutdown/keeps-running";
import { takeHolderMoved } from "@/app/view/agent/failure/moved-holder";
import { notePersonClose } from "@/app/view/browser/leave-prompt";
import { pushFlashError } from "@/app/store/flash-notifications";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { createMemo, createSignal, Show } from "solid-js";
import type { JSX } from "solid-js";
import { TmuxLinkBanner } from "./tmux-tab-parts";
import { useTmuxWindowSize } from "./tmux-window-size";
import { paneOnItsWay } from "@/app/store/filling-tab";
import { emptyTabStartOn } from "@/app/view/start/empty-tab-setting";
import { EmptyTabStart } from "@/app/view/start/EmptyTabStart";

/**
 * Build a widget menu for right-clicking an empty tab (no panes). Grouped
 * widgets (e.g. Messengers' Discord/Slack/etc.) nest under their parent's
 * own label instead of each showing up individually — see
 * buildPaneWidgetMenuItems.
 */
function buildEmptyTabMenu(): ContextMenuItem[] {
    const fullConfig = atoms.fullConfigAtom();
    const wmap = fullConfig?.widgets ?? {};
    const settings = fullConfig?.settings ?? {};
    return buildPaneWidgetMenuItems(wmap, settings, (blockdef) => void createNewPaneBlock(blockdef));
}

/** Live probes for the pane-close confirmation (`pane-close-guard.ts`). */
const paneCloseProbe: PaneCloseProbe = {
    turnActive: async (blockId) => (await services.BlockService.GetControllerStatus(blockId))?.turn_active ?? null,
    processCount: async (blockId) =>
        (await RpcApi.AgentProcessListCommand(TabRpcClient, { block_id: blockId })).processes.length,
    name: (blockId) => {
        const meta = MOS.getObjectValue<MuxObj>(MOS.makeORef("block", blockId))?.meta;
        return (meta?.["agentName"] as string) || (meta?.["agentId"] as string) || t("browser.attention.anAgent");
    },
};

/** The quiet notice for a pane that stays open because the person answered No. */
function notKept(why: string): void {
    pushNotification({
        icon: "fa-triangle-exclamation",
        title: t("tabContent.notClosed"),
        message: why,
        timestamp: new Date().toISOString(),
        type: "info",
        expiration: Date.now() + 5000,
    });
}

/** Through the view aliases (legacy "forge" is an agent pane too), as
 *  block.tsx requires — not a raw `meta.view === "agent"` check. */
function isAgentBlock(blockId: string): boolean {
    const view = MOS.getObjectValue<MuxObj>(MOS.makeORef("block", blockId))?.meta?.["view"];
    return resolveEffectiveViewType(typeof view === "string" ? view : "") === "agent";
}

function isBrowserBlock(blockId: string): boolean {
    const view = MOS.getObjectValue<MuxObj>(MOS.makeORef("block", blockId))?.meta?.["view"];
    return resolveEffectiveViewType(typeof view === "string" ? view : "") === "browser";
}

// Every block in the closed leaf, not just the visible one — closing a
// pane that holds several tabs used to leave every background tab's
// agent running with no pane. `closeBlockInStack` passes `{ blockId }`
// alone, which the backend treats as one tab of a surviving pane.
// SPEC_AGENT_PANE_CLOSE_GRACEFUL_SHUTDOWN_2026_09_18.md §4.1.
async function onNodeDelete(data: TabLayoutData) {
    const blockIds = effectiveStack(data).filter(Boolean);
    getApi().sendLog(`[BUG-TRACE] onNodeDelete ENTER for blockIds: ${blockIds.join(",")}`);
    try {
        const result = await services.ObjectService.ClosePane(blockIds);
        getApi().sendLog(`[BUG-TRACE] onNodeDelete ClosePane returned: ${JSON.stringify(result)}`);
        return result;
    } catch (err) {
        getApi().sendLog(`[BUG-TRACE] onNodeDelete ERROR: ${err}`);
        // The pane is already gone from the UI; the close runs through
        // `fireAndForget`, which would only log this. Tell the user —
        // an agent may still be running (spec §4.5). The orphan reaper
        // finishes the job if it can't be retried from here.
        pushFlashError({
            id: "",
            icon: "triangle-exclamation",
            title: t("tabContent.closeFailed"),
            message: String(err),
            expiration: Date.now() + 10_000,
        });
        throw err;
    }
}

// One confirmation for the whole pane when an agent in it is
// mid-turn or has tracked processes running (spec §4.6). Then an agent
// pane is closed IN PLACE (§5.5): returning false stops the layout
// from removing it now; srv removes it once its agents are down.
// While agents keep running (the default) a close only takes the pane away: srv parks the
// agent, so there is no busy prompt and no shutdown log, just a note that it runs on.
//
// Only what can be answered is asked: an agent for a turn in progress. A browser pane is never
// asked "Leave site?": its close goes ahead. Every other pane has nothing to ask, so its close makes no srv call and the pane
// leaves in the same frame (SPEC_PANE_CLOSING_INDICATOR_AND_FASTER_CLOSE_2026_10_28.md §3).
// `hooks.asking` marks a person's answer being awaited, when the prompt is the indicator.
async function beforeNodeDelete(
    props: { tabId: string },
    data: TabLayoutData,
    hooks?: BeforeDeleteHooks
): Promise<boolean> {
    const blockIds = effectiveStack(data).filter(Boolean);
    // Already closing (an agent winding down under its shutdown log): a second click
    // neither probes srv again nor asks the prompts again.
    if (isClosingWithLog(blockIds)) return false;
    // An Editor's unsaved text goes with its pane: it is asked first, in its own pane (editor-unsaved.ts).
    if (unsavedBlocks(blockIds).length > 0) {
        const answer = confirmClosingUnsaved(blockIds, revealForQuestion);
        if (!(await (hooks ? hooks.asking(answer) : answer))) return false;
    }
    const parked = new Map(
        agentsKeepRunning() ? blockIds.flatMap((id) => { const a = parkedAgentOf(id); return a ? [[id, a] as const] : []; }) : []
    );
    const busy = await busyMembers(membersToProbe(blockIds, isAgentBlock, (id) => parked.has(id)), paneCloseProbe);
    if (busy.length > 0) {
        const answer = askInPane(props.tabId, blockIds[0], "close-busy", busy.map((m) => m.blockId), CloseBusyConfirm, { busy });
        if (!(await (hooks ? hooks.asking(answer) : answer))) {
            notKept(busy.map(describeBusyMember).join("; "));
            return false;
        }
    }
    // The agents srv parks close at once; any other agent block still winds down under its log.
    const winds = (id: string) => isAgentBlock(id) && !parked.has(id);
    if (closesWithShutdownLog(blockIds, winds)) {
        void closeWithShutdownLog(props.tabId, blockIds, winds);
        return false;
    }
    // A pane closed because its agent moved to another (Open here) has nothing to announce: the agent has a pane.
    noteKeepsRunning([...parked].filter(([id]) => !takeHolderMoved(id)).map(([, agent]) => agent));
    // The host's log says the person closed these panes.
    notePersonClose(blockIds.filter(isBrowserBlock));
    return true;
}

function buildTileLayoutContents(
    props: { tabId: string },
    tileGapSize: () => number | undefined
): TileLayoutContents {
    const renderContent: ContentRenderer = (nodeModel: NodeModel) => {
        return (
            <PinnedPaneDisplayed blockId={nodeModel.blockId}>
                <PaneLeafChrome nodeModel={nodeModel} />
            </PinnedPaneDisplayed>
        );
    };

    // Deliberately plain <Block>, not <PaneLeafChrome> — a drag-preview
    // thumbnail has no interactive tab strip to hoist (it's a static
    // snapshot, never switched), so routing it through the chrome
    // decision would be pure overhead for no behavior change.
    const renderPreview: PreviewRenderer = (nodeModel: NodeModel) => {
        return <Block nodeModel={nodeModel} preview={true} />;
    };

    return {
        renderContent,
        renderPreview,
        tabId: props.tabId,
        onNodeDelete,
        beforeNodeDelete: (data: TabLayoutData, hooks?: BeforeDeleteHooks) => beforeNodeDelete(props, data, hooks),
        gapSizePx: tileGapSize(),
    };
}

function createTabState(props: { tabId: string }) {
    const oref = createMemo(() => MOS.makeORef("tab", props.tabId));
    const tabAtom = createMemo(() => MOS.getMuxObjectAtom<Tab>(oref()));
    const tabData = createMemo(() => tabAtom()());

    const tileGapSize = createMemo(() => {
        const settings = atoms.settingsAtom();
        return settings["window:tilegapsize"];
    });

    const tileLayoutContents = createMemo<TileLayoutContents>(() => buildTileLayoutContents(props, tileGapSize));
    const isEmpty = createMemo(() => (tabData()?.blockids?.length ?? 0) === 0);
    return { tabAtom, tabData, tileLayoutContents, isEmpty };
}

type TabState = ReturnType<typeof createTabState>;

function onEmptyTabContextMenu(s: TabState, e: MouseEvent): void {
    const tab = s.tabData();
    if (!tab || (tab.blockids?.length ?? 0) > 0) return;
    // The box on an empty tab keeps the text menu.
    if ((e.target as Element).closest("input, textarea")) return;
    e.preventDefault();
    e.stopPropagation();
    // Live, like the pane "+" picker: follows widgets hidden or shown while it's open.
    ContextMenuModel.showLiveContextMenu(buildEmptyTabMenu, e);
}

const rootStyle = (): JSX.CSSProperties => ({
    background: "var(--workspace-surface)",
});

function TabContent(props: { tabId: string }): JSX.Element {
    const s = createTabState(props);
    const [root, setRoot] = createSignal<HTMLElement>();
    // A tab mirrored from tmux gives its window the size of its area; any other tab does nothing here.
    useTmuxWindowSize(
        () => props.tabId,
        root,
        () => s.tabData()?.blockids ?? [],
        () => s.tabData()?.meta?.["tmux:link"]
    );

    return (
        <div
            ref={setRoot}
            class="flex flex-row flex-grow min-h-0 w-full items-center justify-center overflow-hidden relative"
            style={rootStyle()}
            onContextMenu={(e) => onEmptyTabContextMenu(s, e)}
        >
            <TmuxLinkBanner meta={s.tabData()?.meta} />
            <Show
                when={s.tabData() != null}
                fallback={<CenteredDiv>{t("tabContent.notFound")}</CenteredDiv>}
            >
                <Show
                    when={s.isEmpty()}
                    fallback={<TabPanes s={s} />}
                >
                    <Show
                        when={emptyTabStartOn() && !paneOnItsWay(props.tabId) && !s.tabData()?.meta?.["tmux:link"]}
                        fallback={<EmptyTabIdentity />}
                    >
                        <EmptyTabStart tabId={props.tabId} identity={<div class="start-identity"><IdentityLines /></div>} />
                    </Show>
                </Show>
            </Show>
        </div>
    );
}

function TabPanes({ s }: { s: TabState }): JSX.Element {
    return (
        <ModalLayer scope="tab">
            <TileLayout
                contents={s.tileLayoutContents()}
                tabAtom={s.tabAtom()}
                getCursorPoint={getApi().getCursorPoint}
            />
        </ModalLayer>
    );
}

/**
 * Identity panel shown on an empty tab — logo + the standard "who/what/where"
 * line every desktop app shows during a quiet startup screen: `user@host`,
 * version, git hash. `user@host` is srv's (`getUserName` / `getHostName`, from
 * its `srvinfo`); the rest is the host's about-details payload. No IPC on render.
 */
function EmptyTabIdentity(): JSX.Element {
    return (
        <div
            class="flex flex-col items-center gap-3 select-none pointer-events-none"
            style={{ opacity: "0.4" }}
        >
            <img
                src={logoUrl}
                alt="AgentMux"
                class="empty-tab-logo"
                style={{ "max-width": "160px", "max-height": "160px" }}
            />
            <div class="flex flex-col items-center gap-1 text-secondary text-[11px] leading-4 text-center">
                <IdentityLines />
            </div>
        </div>
    );
}

function IdentityLines(): JSX.Element {
    const details = getApi().getAboutModalDetails();
    const version = details?.version ?? "";
    const gitHash = details?.gitHash ?? "";
    const buildLabel = gitHash ? `${isDev() ? "dev-" : ""}${gitHash}` : "";

    return (
        <>
            <div>{getUserName()}@{getHostName()}</div>
            <Show when={version}>
                <div>
                    {t("tabContent.version", { version })}
                    <Show when={buildLabel}>{" "}({buildLabel})</Show>
                </div>
            </Show>
        </>
    );
}

export { TabContent };
