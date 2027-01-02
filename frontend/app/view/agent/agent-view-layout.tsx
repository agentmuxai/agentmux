// Copyright 2024, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What an agent pane draws: the cover and shutdown log, the zoomed column of transcript, panels,
 * strip and composer, and the shell drawer beside it. Split out of AgentPresentationView; each part
 * reads the hook groups the view built.
 */

import { t } from "@/app/i18n/i18n";
import { resolveContextMenuRegion } from "@/app/block/context-menu-region";
import { PaneLoadingCover } from "@/app/element/PaneLoadingCover";
import { isStopping, isWorking, type AgentPaneState } from "@/app/store/agent-pane-state/types";
import { showCopyContextMenu } from "@/app/store/contextmenu";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { isContainerAgentMode } from "@/util/runtime-kind";
import { createSignal, Show, type Accessor, type JSX } from "solid-js";
import type { AgentViewModel } from "./agent-model";
import { viewChipLabel } from "./agent-view-controls";
import type { PaneFoundation } from "./agent-view-foundation";
import type { useFailureHandling } from "./agent-view-failure";
import type { PaneLate } from "./agent-view-late";
import type { usePaneInput } from "./agent-view-input";
import type { useSending } from "./agent-view-sending";
import type { useTurnStreams } from "./agent-view-streams";
import type { HistoryAndFeed, useShownDocument } from "./agent-view-transcript";
import type { TurnAndLaunch } from "./agent-view-turn";
import { AgentPaneProviders } from "./agent-media";
import { AgentBottomPanels } from "./components/AgentBottomPanels";
import { getRuntimeConfig } from "./buildRuntimeArgs";
import { AgentLocalComposer } from "./components/local-context-notice";
import { AgentComposerRegion, AgentTranscriptRegion, AgentViewPopoverHost } from "./components/AgentPaneRegions";
import { historyStillLoading } from "./components/HistoryLoadingRow";
import { CHOICES } from "../start/first-start";
import { ForemanGreeting } from "../start/ForemanGreeting";
import { conversationUnknown } from "./conversation-at-open";
import { HandedWords } from "../start/HandedWords";
import { AgentModelUndoneCard } from "./components/AgentModelUndoneCard";
import { AgentPreparingRow } from "./components/AgentPreparingRow";
import { AgentProgressBar } from "./components/AgentProgressBar";
import { AgentFindBandItem } from "./components/AgentFindBandItem";
import { AgentShellDrawer } from "./components/AgentShellDrawer";
import { BtwOverlay } from "./components/BtwOverlay";
import { createMessagesPanelControls, MessagesPanelContext } from "./messages/messages-state";
import { MessagesPanel } from "./messages/MessagesPanel";
import { compactThenSwitch } from "./compact-then-switch";
import { dismissModelUndone, readModelUndone, type ModelUndone } from "./model-undone";
import { spendWarningText } from "./spend-stopped";
import { openOrFocusHistoryTab } from "./open-history-tab";
import { latestCompaction } from "./components/compaction-hover";
import { countImages } from "./components/runtime-dropup-routes";
import { AgentTopBand } from "./top-band/AgentTopBand";
import { BeingViewedStrip } from "./BeingViewedStrip";
import { RemotePaneBanner, type RemoteConnectionState } from "./RemotePaneBanner";
import { ShutdownOverlay } from "./shutdown/ShutdownOverlay";
import { isForcedRow } from "./virtualization/verbosity";
import { createSearchPaint, SearchPaintContext } from "./search/search-paint";
import { useToolRowLineHeight } from "./tool-row-line-height";
import { useAgentWatermark } from "./watermark/use-watermark";

/** The hook groups AgentPresentationView built, handed to the parts that draw them. */
interface AgentViewParts {
    model: AgentViewModel;
    agentId: string;
    /** Where the progress bar portals: a node AgentPaneChrome owns, bridged through the model (`progressBarMount` in agent-model.ts). */
    progressBarMount: () => HTMLDivElement | undefined;
    found: PaneFoundation;
    feed: HistoryAndFeed;
    shown: ReturnType<typeof useShownDocument>;
    turn: TurnAndLaunch;
    streams: ReturnType<typeof useTurnStreams>;
    sending: ReturnType<typeof useSending>;
    failure: ReturnType<typeof useFailureHandling>;
    input: ReturnType<typeof usePaneInput>;
    late: PaneLate;
}

export function AgentViewLayout({ v }: { v: AgentViewParts }): JSX.Element {
    const { model, found, feed, input, late } = v;
    // The agent's name, faint, as one background image of the pane root (watermark/use-watermark.ts).
    const watermark = useAgentWatermark({ block: found.block, agentName: found.agentName, renderDormant: found.renderDormant });
    // The line height of the tool-call rows, from Settings (tool-row-line-height.ts); the rows read it as a CSS variable.
    const toolRowLineHeight = useToolRowLineHeight();
    // The Messages panel's state and what the conversation's rows need from it (messages/messages-state.ts).
    const messages = createMessagesPanelControls(model.blockId, isForcedRow);
    // A context-menu region under the click (the Shell drawer) owns its own menu. This handler runs first, being
    // a descendant of blockframe's, so without yielding a transcript selection would show a Copy for the wrong
    // text inside the terminal.
    const handleContextMenu = (e: MouseEvent) => {
        if (resolveContextMenuRegion(e.target, e.currentTarget as Element)) return;
        const sel = window.getSelection()?.toString();
        if (!sel) return;
        e.preventDefault();
        showCopyContextMenu([{ label: t("markdownCodeblock.copy"), value: sel }], e);
    };

    return (
        // Dormancy is provided at the subtree root, not threaded as a prop: its expensive consumer (MarkdownBlock)
        // sits four layers down, behind tuned virtualization code (agent-dormancy.tsx). `renderDormant` also
        // covers a hidden window and gates only rendering; the timers read `hidden`. The providers carry the cwd
        // for inline media too.
        <AgentPaneProviders dormant={found.renderDormant} block={found.block} agent={found.currentAgent} loadToolResult={feed.liveFeed.loadToolResult}>
            {/* The pane-scope ModalLayer is in AgentBlockContent, this component's parent: it covers this view and the picker. */}
        <div
            ref={(el) => (late.root = el)}
            class="agent-view agent-view--presentation"
            data-testid="agent-pane"
            data-agent-name={found.agentName()}
            data-block-id={model.blockId}
            // `zoom` lives on `.agent-view-zoomed` below, not here: the Shell drawer must render unscaled. xterm
            // measures cells in visual px and reclaims width in layout px, and CSS `zoom` makes them disagree
            // (fractional cells, a misplaced link layer; xtermjs/xterm.js #2584). `--agent-pane-zoom` is published
            // here for other consumers (SPEC_AGENT_SHELL_DRAWER_ZOOM_COORDINATE_SPACE_2026_09_20.md).
            style={{ "--agent-pane-zoom": String(input.zoomFactor()), "--agent-watermark": watermark(), "--agent-tool-row-line-height": toolRowLineHeight() }}
            onContextMenu={handleContextMenu}
            tabIndex={-1}
        >
            {/* Covers the pane from mount until the initial history load resolves. A direct child of `.agent-view`,
                outside `.agent-view-zoomed`: it is `position: absolute; inset: 0`, so inside the zoomed wrapper it
                would not cover the Shell drawer (a sibling), and the pane zoom would scale it
                (REPORT_AGENT_PANE_LOADING_UI_2026_09_20.md §F). */}
            <PaneLoadingCover phase={feed.readiness.phase} />
            {/* Shutdown log while the pane closes in place (SPEC_AGENT_SELF_QUIT_2026_09_24.md §5.5). */}
            <ShutdownOverlay blockId={model.blockId} agentName={found.agentName()} />
            {/* The conversation and, beside it, the Messages panel (a sibling of the zoomed column, so the
                transcript's bottom panels stay direct children of it). */}
            <MessagesPanelContext.Provider value={messages}>
                {/* A pane over another computer's agent says so across its top, and nothing can hide it (RemotePaneBanner.tsx).
                    It opens watch-only: driving is a separate, deliberate step. */}
                <Show when={feed.remote}>
                    {(remote) => (
                        <RemotePaneBanner
                            host={remote().hostname}
                            agent={() => remote().target.agent}
                            state={() => remote().connection().state as RemoteConnectionState}
                            driving={remote().drive.driving}
                            message={() => remote().connection().message}
                        />
                    )}
                </Show>
                {/* Who on another computer or a phone is watching or driving this agent: a row of its own, above
                    the band, which nothing can hide (BeingViewedStrip.tsx). */}
                <BeingViewedStrip blockId={model.blockId} isContainer={found.meta.isContainer} />
                {/* The top band: what the pane puts across its top (the find bar). Above the row, so the Messages
                    panel, which lies over the conversation, never covers it. */}
                <AgentTopBand blockId={model.blockId} />
                <div class="agent-view-row">
                    <div class="agent-view-zoomed" style={{ zoom: input.zoomFactor() }}>
                        <AgentViewOverlays v={v} />
                        <AgentViewTranscript v={v} />
                        <AgentViewBottom v={v} />
                    </div>
                    <MessagesPanel
                        blockId={model.blockId}
                        controls={messages}
                        nodes={found.paneModel.document}
                        jumpTo={input.show}
                        zoom={input.zoomFactor()}
                    />
                </div>
            </MessagesPanelContext.Provider>
            {/* The shell drawer: outside `.agent-view-zoomed`, a flex child of `.agent-view`. */}
            <AgentShellDrawer
                open={found.paneModel.state.detailsOpen}
                blockId={model.blockId}
                shellSubBlockId={found.meta.shellSubBlockId()}
                cwd={found.meta.cwd() || undefined}
                persistedHeight={found.meta.shellHeight()}
                onTermReady={found.shell.onTermReady}
                onTermDispose={found.shell.onTermDispose}
                onShellExited={found.handleShellExited}
            />
        </div>
        </AgentPaneProviders>
    );
}

/** The progress bar, the /btw overlay and the find bar's place in the top band. */
function AgentViewOverlays({ v }: { v: AgentViewParts }): JSX.Element {
    const { model, input, sending } = v;
    return (
        <>
            {/* Portaled above the tab strip; see components/AgentProgressBar.tsx. */}
            <AgentProgressBar
                mount={v.progressBarMount}
                active={sending.paneBusy()}
                stopping={isStopping(v.found.paneModel.state.turnPhase)}
            />
            {/* /btw side-question overlay: ephemeral, floats over the whole pane (styles/_btw.scss), not gated on
                the turn state, so it stays usable while a turn streams. */}
            <Show when={sending.commands.btwOverlay()}>
                {(state) => (
                    <BtwOverlay
                        blockId={model.blockId}
                        askId={state().askId}
                        question={state().question}
                        requestId={state().requestId}
                        error={state().error}
                        onClose={sending.commands.closeBtw}
                    />
                )}
            </Show>
            <AgentFindBandItem
                blockId={model.blockId}
                visible={input.search.visible}
                onSearch={input.search.performSearch}
                onNext={input.search.next}
                onPrev={input.search.prev}
                onClose={input.search.close}
                matchIndex={input.search.currentIndex}
                matchCount={input.search.matchCount}
                searching={input.search.searching}
                unseen={input.search.unseen}
                text={input.search.text}
                dim={input.search.dim}
                onDimChange={input.search.setDim}
            />
        </>
    );
}

/** What is said to the agent from outside its composer, sent as the composer sends: the foreman's greeting over its
 *  empty conversation, and words typed on an empty tab. */
function FirstWords({ v }: { v: AgentViewParts }): JSX.Element {
    const { model, agentId, found, feed, shown, failure, sending, turn } = v;
    const { status } = turn;
    // Not conversationUnknown: after a failed history read the composer still sends, so these words must too.
    const loading = () => feed.readiness.phase() === "assembling" || historyStillLoading(feed.readiness);
    const signedOut = () => sending.commands.signedOut() || !!failure.unavailable.rejectedKey();
    const send = (text: string) => failure.offline.submit(text, []);
    return (
        <>
            <HandedWords
                blockId={model.blockId}
                // A sign-in must not start beside the pane's own launch.
                loading={() => loading() || status.flowRunning()}
                signedOut={signedOut}
                signIn={() => status.relogin({ retryAfterLogin: false })}
                send={send}
            />
            <ForemanGreeting
                agentId={agentId}
                documentNodes={shown.shownDocument}
                loading={() => conversationUnknown(feed)}
                providerName={() => CHOICES.find((c) => c.id === found.provider()?.id)?.name ?? found.provider()?.displayName ?? ""}
                signedIn={() => turn.loginStatus() === "authenticated" && !failure.unavailable.rejectedKey()}
                signedOut={signedOut}
                send={send}
            />
        </>
    );
}

/** The scroll region: `.agent-document` inside AgentDocumentView is absolutely positioned to fill it. The
 *  working row is a sibling below the dock, not an overlay on this box
 *  (SPEC_AGENT_WORKING_ROW_ABOVE_COMPOSER_2026_09_01.md). */
function AgentViewTranscript({ v }: { v: AgentViewParts }): JSX.Element {
    const { model, agentId, found, feed, shown, input, late, failure } = v;
    const { history, liveFeed } = feed;
    const { status } = v.turn;
    // The list's "content grew while the reader is scrolled up" state, for the New activity pill.
    const [newActivitySource, setNewActivitySource] = createSignal<Accessor<boolean>>(() => false);
    const searchPaint = createSearchPaint(input.search);
    return (
        <SearchPaintContext.Provider value={searchPaint}>
            <AgentTranscriptRegion
                readiness={feed.readiness}
                overlay={<FirstWords v={v} />}
                documentNodes={shown.shownDocument}
                documentStateAtom={found.agentAtoms().documentStateAtom}
                onOpenHistory={() => void openOrFocusHistoryTab({ currentBlockId: model.blockId, agentId })}
                // An API key has no login to run again: its row has no button.
                onAgentErrorLogin={failure.unavailable.usesKey() ? undefined : () => {
                    // The button says "Login Again", so it forces a fresh OAuth for every provider, like the failure
                    // row's. Seeding from the personal credential here would reuse a possibly equally stale token
                    // (retro-agent-auth-relogin-noop-2026-07-01).
                    found.shell.log("auth", "Login Again (inline error node) — forcing a fresh provider login");
                    void status.relogin();
                }}
                onLoadOlder={history.loadOlder}
                loadingOlder={history.loadingOlder}
                // The one paging gate: the list pages only while this is true.
                hasOlderHistory={() => liveFeed.canPageOlder() && history.historyOffset() > 0}
                followingRef={(f) => liveFeed.setFollowingBottom(f)}
                newActivityRef={(a) => setNewActivitySource(() => a)}
                scrollCommand={input.scroll.command}
                scrollToBottomRef={(fn) => {
                    // Typing, sending, the New activity pill: the person is at the latest again. A queued message that is
                    // picked up ("accepted") moves nobody who reads further up.
                    late.scrollToBottom = (reason) => {
                        fn(reason);
                        if (reason !== "accepted") input.messageJump.rest();
                    };
                }}
                pageOlderRef={(fn) => {
                    late.pageOlder = fn;
                }}
                highlightNodeId={input.highlightId}
                jumpTargetId={input.messageJump.markedId}
                registerHistoryReadyCallback={feed.registerHistoryReady}
                zoomFactor={input.zoomFactor}
                blockId={model.blockId}
                layoutView={found.layoutView}
                newActivityVisible={() => newActivitySource()()}
                onJumpToNewActivity={() => late.scrollToBottom?.("new-activity-pill")}
                jumpPhase={input.messageJump.phase}
            />
        </SearchPaintContext.Provider>
    );
}

/**
 * Compacts the conversation, then moves the agent: the card after a refused change and the model panel's rows share it,
 * one at a time, and a switch that worked clears the card whichever of them asked.
 */
function compactThenSwitchFor(
    blockId: string,
    commands: { sendWithState: (text: string) => Promise<void> },
    paneModel: { state: AgentPaneState }
): (route: string, modelId: string) => Promise<void> {
    let compacting = false;
    return async (route, modelId) => {
        if (compacting) throw new Error(t("agentViewLayout.compactionRunning"));
        compacting = true;
        try {
            await compactThenSwitch({
                compact: () => commands.sendWithState("/compact"),
                boundaryAt: () => paneModel.state.lastCompactionBoundaryAt,
                turnBusy: () => isWorking(paneModel.state),
                switchTo: async () => {
                    const { failed } = await RpcApi.AgentModelSwitchCommand(TabRpcClient, { blockid: blockId, route, model: modelId, restart: true, fresh: false, handoff: null });
                    // Saved, but a pane that could not restart still runs the old model: the card stays and says so.
                    if (failed.length > 0) throw new Error(t("agentViewLayout.notSwitched", { failed: failed.join("; ") }));
                },
            });
            await dismissModelUndone(blockId);
        } finally {
            compacting = false;
        }
    };
}

/**
 * What the composer strip's model menu does that reaches past the strip. "/compact" is deliberately not a registered
 * SlashCommand (see AgentComposerStrip): it goes through sendWithState for the state it captures before TurnStart. A pane
 * whose launch stopped at "sign in" has no agent to restart; moved onto a route it needs no sign-in, so it is launched.
 */
function stripModelActions(
    commands: { sendWithState: (text: string) => Promise<void> },
    compactThenSwitchTo: (route: string, model: string) => Promise<void>,
    block: () => { meta?: object } | null | undefined,
    status: { startLaunchFlow: () => Promise<void> }
) {
    return {
        onCompact: () => void commands.sendWithState("/compact"),
        onCompactThenSwitch: compactThenSwitchTo,
        onMovedToRoute: () => {
            if ((block()?.meta as Record<string, unknown> | undefined)?.["agent:launch_blocked"]) void status.startLaunchFlow();
        },
    };
}

/** The composer status strip: the activity ticker, the jump to the last message, and the View eye. */
function AgentViewStrip(props: { v: AgentViewParts; compactThenSwitchTo: (route: string, model: string) => Promise<void> }): JSX.Element {
    const { model, agentId, found, shown, turn, sending, failure } = props.v;
    const { paneModel, block, provider, meta, context } = found;
    const { commands, paneBusy } = sending;
    const { account } = failure;
    return (
        <AgentLocalComposer
            sessionTotals={paneModel.state.sessionTotals}
            loading={paneBusy()}
            logOpen={paneModel.state.detailsOpen}
            onToggleLog={found.shell.withShellFocus(() => paneModel.dispatchPane({ type: "DetailsToggle" }, "user"))}
            contextTokens={context.reading()?.tokens ?? null}
            conversationImages={() => countImages(paneModel.document())}
            contextWindow={context.reading()?.window ?? undefined}
            contextNote={context.note()}
            autoCompact={context.autoCompact()}
            agentId={agentId}
            baseUrl={found.currentAgent()?.model_vendor_base_url ?? ""}
            model={getRuntimeConfig(found.block()?.meta).model ?? ""}
            lastCompaction={latestCompaction(paneModel.document())}
            lastReplyModel={paneModel.state.context?.switchedTo != null ? null : paneModel.state.lastContextModel}
            authStatus={failure.unavailable.rejectedKey() ? "unauthenticated" : turn.loginStatus()}
            keyRejected={failure.unavailable.rejectedKey()}
            authEmail={account.authEmail()}
            address={account.address?.()} userName={account.userName?.()}
            runIdentity={account.runIdentity?.()}
            signInCheckedLater={isContainerAgentMode(block()?.meta?.["agentMode"])}
            canSwitchAccount={account.canSwitchAccount()}
            onSwitchAccount={account.onSwitchAccount}
            pendingAccountLabel={account.pendingAccountLabel()}
            prepCountdown={account.prepCountdown()}
            onSwitchNow={account.onSwitchNow}
            blockId={model.blockId}
            blockAtom={block}
            providerId={provider()?.id ?? ""}
            agentMode={meta.agentMode()}
            compacting={paneModel.state.compacting}
            {...stripModelActions(commands, props.compactThenSwitchTo, block, turn.status)}
            viewChip={viewChipLabel(shown.viewControls.resolved())}
            viewOpen={shown.viewControls.popoverOpen()}
            onOpenView={() => shown.viewControls.setPopoverOpen(!shown.viewControls.popoverOpen())}
            showJumpPrevious={props.v.input.messageJump.canJump}
            jumpAtOldest={props.v.input.messageJump.atOldest}
            jumpPhase={props.v.input.messageJump.phase}
            onJumpPrevious={props.v.input.messageJump.previous}
            showJumpNext={props.v.input.messageJump.away}
            jumpNextIsEnd={props.v.input.messageJump.nextIsEnd}
            onJumpNext={props.v.input.messageJump.next}
        />
    );
}

/** Below the transcript: the panels, the preparing row, the composer strip and the composer. */
function AgentViewBottom({ v }: { v: AgentViewParts }): JSX.Element {
    const { model, agentId, found, shown, turn, streams, sending, failure, late } = v;
    const { paneModel, block, provider, providerKey, meta } = found;
    const { commands, paneBusy } = sending;
    const compactThenSwitchTo = compactThenSwitchFor(model.blockId, commands, paneModel);
    return (
        <>
            {/* Login, decisions, questions, queue, recovery banners, activity dock, working row, notices (AgentBottomPanels.tsx). */}
            <AgentBottomPanels
                blockId={model.blockId}
                agentId={agentId}
                agentName={found.agentName()}
                authProviderId={provider()?.id ?? providerKey()}
                providerId={provider()?.id ?? ""}
                block={block}
                paneModel={paneModel}
                status={turn.status}
                log={found.shell.log}
                pendingDecisions={turn.pendingDecisions}
                onDecide={turn.handleDecide}
                pendingQuestions={turn.pendingQuestions}
                mayAutoAnswer={turn.mayAutoAnswer}
                onAnswer={turn.handleAnswer}
                onCancel={turn.handleCancel}
                pendingMessages={streams.pendingMessages}
                failureRow={failure.failureUI.row}
                unavailable={failure.unavailable}
                backgroundTasksAtom={streams.backgroundTasksAtom}
                workingRowVisible={sending.workingRowVisible}
                workingRowLoading={paneBusy}
                onStop={commands.stopAgent}
                offline={failure.offline}
            />

            {/* A container agent's container starting in the background (preparing.ts). */}
            <AgentPreparingRow nodes={shown.displayDocument} enabled={meta.isContainer} />
            {/* A model change the new route refused on its first turn, which srv undid (model-undone.ts). */}
            <AgentModelUndoneCard
                card={() => readModelUndone(block()?.meta)}
                onCompactThenSwitch={(card: ModelUndone) => compactThenSwitchTo(card.tried.route, card.tried.model)}
                onDismiss={() => void dismissModelUndone(model.blockId)}
            />
            {/* From 80% of a model route's daily cap: one quiet line. At the cap the unavailable panel says it. */}
            <Show when={failure.spend.warning()}>
                {(card) => (
                    <div class="agent-spend-card agent-spend-card--warning" role="status" data-testid="agent-spend-warning">
                        <span class="agent-spend-card-title">{spendWarningText(card())}</span>
                    </div>
                )}
            </Show>

            <AgentViewStrip v={v} compactThenSwitchTo={compactThenSwitchTo} />
            {/* Hangs from the chip, or from the strip while there is none (opened from the menu or the palette). Keyed by
                which: the panel reads its anchor once, and a change of view can remove the chip under it. */}
            <AgentViewPopoverHost controls={shown.viewControls} rootEl={() => late.root} />

            <AgentComposerRegion
                commands={commands} offline={failure.offline}
                rejectedKey={failure.unavailable.rejectedKey}
                model={model}
                agentName={found.agentName}
                onTyping={() => late.scrollToBottom?.("typing")}
                isComposerEmptyRef={(fn) => (late.composerIsEmpty = fn)}
                remote={v.feed.remote}
            />
        </>
    );
}
