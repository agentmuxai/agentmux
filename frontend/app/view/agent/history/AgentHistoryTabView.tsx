// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Thin wrapper mounting the existing `AgentHistoryView` as an entire pane
 * tab's content — used when a block's meta carries `agent:historyTabFor`
 * (`AgentViewWrapper`'s early branch, before the live `AgentPresentationView`
 * gate). This block is a read-only history reader for its whole lifetime;
 * it never toggles to a live view — closing this reading posture is "close
 * this tab" (`PaneTabStrip`'s ×), not an in-place swap back to live.
 *
 * Reads `agentOutputFormat`/`agentName` off ITS OWN block meta, same shape
 * the live pane already uses for its own block — `openOrFocusHistoryTab`
 * copies those two fields from the live block at tab-open time, since this
 * block is never actually launched and would otherwise have neither.
 *
 * Spec: SPEC_AGENT_HISTORY_AS_TAB_AND_DRAFT_PRESERVATION_2026_08_11.md §3.1.
 */

import { createMemo, type JSX } from "solid-js";
import type { AgentViewModel } from "../agent-model";
import { AgentHistoryView } from "./AgentHistoryView";
import { conversationHasPane, conversationIsBeside, HISTORY_SOURCE_BLOCK_ID_META_KEY, returnToConversation } from "../open-history-tab";
import { MOS } from "@/app/store/global";
import { setBlockMeta } from "@/app/store/block-meta";
import { HISTORY_AT_META_KEY } from "./history-start-at";
import { readZoom } from "@/app/store/zoom-factor";

export function AgentHistoryTabView({ model }: { model: AgentViewModel }): JSX.Element {
    const block = model.blockAtom;
    const outputFormat = (): string => (block()?.meta?.["agentOutputFormat"] as string) ?? "claude-stream-json";
    const agentName = (): string =>
        (block()?.meta?.["agentName"] as string) ?? (block()?.meta?.["agentId"] as string) ?? "agent";
    // The original live block's id — openOrFocusHistoryTab stamps this at
    // tab-open time. Falls back to this (never-launched) block's own id
    // only if somehow absent, matching AgentHistoryView's own default.
    const sourceBlockId = (): string | undefined => block()?.meta?.[HISTORY_SOURCE_BLOCK_ID_META_KEY] as string | undefined;
    const agentId = (): string | undefined =>
        (block()?.meta?.["agent:historyTabFor"] as string | undefined) ?? (block()?.meta?.["agentId"] as string | undefined);
    // Held, not only read: the conversation's pane may be in another tab or window, where nothing here keeps its block.
    const conversation = createMemo(() => {
        const id = sourceBlockId();
        return id ? MOS.useMuxObjectValue<Block>(MOS.makeORef("block", id))[0] : undefined;
    });
    const back = createMemo((): (() => void) | undefined => {
        const id = sourceBlockId();
        if (!id || !(conversationIsBeside(model.blockId, id) || conversationHasPane(conversation()?.(), agentId()))) return undefined;
        return () => returnToConversation(model.blockId, id);
    });

    // Same clamp/default as AgentPresentationView's own zoomFactor — the
    // universal zoom framework (Ctrl+/-/0, Ctrl+Wheel) writes `term:zoom`
    // onto whichever block is focused regardless of view type, so a
    // history tab needs to read it back the identical way to respond to
    // zoom at all.
    const zoomFactor = createMemo(() => readZoom(block()?.meta));

    return (
        // `.agent-view` is not just a marker class — it's the scoping root
        // essentially every agent-pane stylesheet (font/line-height, the
        // flex layout .agent-history-view's own `flex: 1 1 auto` depends
        // on, the whole `.agent-document-scroll-region`/virtualization
        // tree, zoom) nests under. Without it here, the history tab
        // rendered with no scrolling, no styling, no formatting, and no
        // zoom — live-reported by the user right after this shipped, since
        // this thin wrapper never rendered it at all. AgentPresentationView
        // is the reference for this exact shape (agent-view.tsx).
        <div class="agent-view agent-view--presentation" style={{ zoom: zoomFactor(), "--agent-pane-zoom": String(zoomFactor()) }}>
            <AgentHistoryView
                blockId={model.blockId}
                sourceBlockId={sourceBlockId()}
                startAt={() => block()?.meta?.[HISTORY_AT_META_KEY]}
                onStartAtApplied={() => void setBlockMeta(model.blockId, { [HISTORY_AT_META_KEY]: null })}
                onBackToConversation={back()}
                conversationBeside={() => conversationIsBeside(model.blockId, sourceBlockId())}
                outputFormat={outputFormat}
                agentName={agentName}
                zoomFactor={zoomFactor}
                agentId={agentId()}
            />
        </div>
    );
}

AgentHistoryTabView.displayName = "AgentHistoryTabView";
