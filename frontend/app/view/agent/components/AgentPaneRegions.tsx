// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Three regions of the agent pane's layout: the transcript, the view-mode popover and the composer with its slash panels. */

import { Show, type Accessor, type ComponentProps, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import type { AttachmentRef } from "@/types/rpc/AttachmentRef";
import type { AgentViewModel } from "../agent-model";
import type { createAgentViewControls } from "../agent-view-controls";
import type { JumpPhase } from "../hooks/walk-back";
import type { useAgentCommands } from "../hooks/useAgentCommands";
import type { useOfflineInput } from "../offline/useOfflineInput";
import { AgentDocumentView } from "./AgentDocumentView";
import { AgentFooter } from "./AgentFooter";
import { AgentViewPopover } from "./AgentViewPopover";
import { EarlierMessagesStatus } from "./EarlierMessagesStatus";
import { HistoryLoadingRow, historyStillLoading } from "./HistoryLoadingRow";
import { NewActivityPill } from "./NewActivityPill";
import { SlashCommandPicker } from "./SlashCommandPicker";
import { SlashHelpPanel } from "./SlashHelpPanel";
import { RemoteComposer } from "../RemoteComposer";
import type { RemotePaneSource } from "../remote-pane-source";

type DocProps = ComponentProps<typeof AgentDocumentView>;

/** The scroll region: `.agent-document` inside AgentDocumentView is absolutely positioned to fill it. The working row is a sibling below the dock, not an overlay on this box (SPEC_AGENT_WORKING_ROW_ABOVE_COMPOSER_2026_09_01.md). */
export function AgentTranscriptRegion(
    props: Pick<
        DocProps,
        | "documentNodes"
        | "documentStateAtom"
        | "onOpenHistory"
        | "onAgentErrorLogin"
        | "onLoadOlder"
        | "loadingOlder"
        | "hasOlderHistory"
        | "followingRef"
        | "newActivityRef"
        | "scrollCommand"
        | "scrollToBottomRef"
        | "pageOlderRef"
        | "highlightNodeId"
        | "jumpTargetId"
        | "registerHistoryReadyCallback"
        | "zoomFactor"
        | "blockId"
        | "layoutView"
    > & {
        readiness: ComponentProps<typeof HistoryLoadingRow>["readiness"];
        newActivityVisible: Accessor<boolean>;
        onJumpToNewActivity: () => void;
        /** What the last Up is waiting for or stopped at (hooks/walk-back.ts). */
        jumpPhase: Accessor<JumpPhase>;
        /** Drawn over the conversation (the foreman's greeting while it is empty). */
        overlay?: JSX.Element;
    },
): JSX.Element {
    return (
        <div class="agent-document-scroll-region">
            <HistoryLoadingRow readiness={props.readiness} />
            {props.overlay}
            <AgentDocumentView
                documentNodes={props.documentNodes}
                documentStateAtom={props.documentStateAtom}
                onOpenHistory={props.onOpenHistory}
                onAgentErrorLogin={props.onAgentErrorLogin}
                onLoadOlder={props.onLoadOlder}
                loadingOlder={props.loadingOlder}
                // The one paging gate: the list pages only while this is true.
                hasOlderHistory={props.hasOlderHistory}
                followingRef={props.followingRef}
                newActivityRef={props.newActivityRef}
                scrollCommand={props.scrollCommand}
                scrollToBottomRef={props.scrollToBottomRef}
                pageOlderRef={props.pageOlderRef}
                highlightNodeId={props.highlightNodeId}
                jumpTargetId={props.jumpTargetId}
                registerHistoryReadyCallback={props.registerHistoryReadyCallback}
                zoomFactor={props.zoomFactor}
                blockId={props.blockId}
                layoutView={props.layoutView}
            />
            <div class="agent-transcript-actions">
                {/* One at a time: what Up waits for goes first. The loading row above already says it for the first read. */}
                <Show
                    when={props.jumpPhase() !== "idle" && !historyStillLoading(props.readiness)}
                    fallback={<NewActivityPill visible={props.newActivityVisible} onJump={props.onJumpToNewActivity} />}
                >
                    <EarlierMessagesStatus phase={props.jumpPhase} />
                </Show>
            </div>
        </div>
    );
}

/** Hangs from the eye in the composer's control row, or from the strip when the eye is not drawn (opened from the palette on a pane whose strip is not ready). */
export function AgentViewPopoverHost(props: { controls: ReturnType<typeof createAgentViewControls>; rootEl: () => HTMLElement | undefined }): JSX.Element {
    return (
        <Show when={props.controls.popoverOpen()}>
            <AgentViewPopover
                controls={props.controls}
                pane={props.rootEl()}
                anchor={
                    props.rootEl()?.querySelector("[data-agent-view-chip]") ?? props.rootEl()?.querySelector(".agent-composer-strip") ?? undefined
                }
            />
        </Show>
    );
}

/** The composer, with the slash help panel and command picker above it. */
export function AgentComposerRegion(props: {
    commands: ReturnType<typeof useAgentCommands>;
    offline: ReturnType<typeof useOfflineInput>;
    model: AgentViewModel;
    agentName: Accessor<string>;
    onTyping: () => void;
    isComposerEmptyRef: (fn: () => boolean) => void;
    /** A pane over another computer's agent: it has its own composer (RemoteComposer.tsx). */
    remote?: RemotePaneSource;
    /** The API key that stops the agent: the composer then keeps what is typed and sends nothing but commands. */
    rejectedKey?: () => { name: string; service: string } | null;
}): JSX.Element {
    // What would go to an agent that can't take it stays in the box. What the pane runs itself (`/login`) goes through.
    const sendHeld = (message: string, attachments: AttachmentRef[]) => {
        if (props.commands.runsInPane(message, attachments)) return undefined;
        const key = props.rejectedKey?.();
        if (key) return t("composerActions.keyRejected", { provider: key.service });
        return props.commands.signedOut() ? t("composerActions.signedOut") : undefined;
    };
    return (
        <div class="agent-composer-region" data-toast-avoid>
            <Show when={props.commands.helpVisible()}>
                <SlashHelpPanel
                    commands={props.commands.availableCommands()}
                    onInvoke={(cmd) => {
                        props.commands.closeHelp();
                        // Through sendWithState, not sendMessage: a bare sendMessage assumes no turn is running, so
                        // /login from this panel mid-turn would restart, and kill, that turn.
                        void props.commands.sendWithState(`/${cmd.name}`);
                    }}
                    onClose={props.commands.closeHelp}
                />
            </Show>
            <Show when={props.commands.pickerSpec()}>
                {(spec) => (
                    <SlashCommandPicker
                        spec={spec()}
                        onSelect={props.commands.resolvePicker}
                        onDismiss={props.commands.dismissPicker}
                    />
                )}
            </Show>
            <Show
                when={props.remote}
                fallback={
                    <AgentFooter
                        agentName={props.agentName()}
                        onSendMessage={props.offline.submit}
                        sendHeld={sendHeld}
                        onTyping={props.onTyping}
                        onStopAgent={props.commands.escapeOnEmptyComposer}
                        onRecallLatestQueued={props.commands.recallLatestQueued}
                        getCompletions={props.commands.completions}
                        viewModel={props.model}
                        isComposerEmptyRef={props.isComposerEmptyRef}
                    />
                }
            >
                {(remote) => (
                    <RemoteComposer
                        drive={remote().drive}
                        host={remote().hostname}
                        agent={() => remote().target.agent}
                        live={() => remote().connection().state === "live"}
                        ended={() => remote().connection().state === "ended"}
                        // Only a view on hold reconnects with a message of its own.
                        held={() => (remote().connection().state === "reconnecting" ? remote().connection().message : undefined)}
                    />
                )}
            </Show>
        </div>
    );
}
