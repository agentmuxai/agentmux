// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * PendingMessagesPanel — messages queued on the frontend waiting for the
 * backend to accept them. Rendered between the conversation document and
 * the composer so the user sees their input held in a distinct zone (not
 * interleaved with the agent's replies).
 *
 * When the backend emits `agent-message-accepted` for an id, `useAgentStream`
 * removes the entry from here and appends the matching `user_message` node
 * into the conversation document — the color/border shift from amber to
 * accent blue is the user's visible "accepted" signal.
 *
 * Only messages with `enqueuedWhileBusy: true` are shown — those are the
 * ones the user sent while a turn was already running. Idle-send messages
 * (`enqueuedWhileBusy: false`) initiated the current turn and must never
 * appear here, regardless of phase. This closes the race where the panel
 * would flash between Streaming promotion and agent-message-accepted.
 * See ANALYSIS_IDLE_SEND_RACE_2026_06_11 (never committed to this repo).
 *
 * A message that waits for the person (`old`) is not queued: it is listed apart, with Send and Remove, under a
 * heading that says why: it couldn't be sent (`unsent`), or it was typed more than an hour ago.
 *
 * No "Send now" button — Esc on an empty composer delivers the queue to the
 * live agent immediately instead (mirrors Claude Code CLI's "stop and
 * consider this now" gesture). See
 * docs/specs/SPEC_AGENT_ESCAPE_STEER_QUEUED_MESSAGE_2026_07_06.md.
 */

import { For, Show, createMemo, type Accessor, type JSX } from "solid-js";
import { tip } from "@/app/element/tip";
import { Button } from "@/app/element/ui";
import { useTick } from "@/app/hook/useTick";
import { t } from "@/app/i18n/i18n";
import { formatElapsedCompact } from "@/util/format-time";
import type { PendingMessage } from "../../../agent-model/state";
import { AttachmentStrip } from "../attachments/AttachmentStrip";

interface PendingMessagesPanelProps {
    pendingMessages: Accessor<PendingMessage[]>;
    /** Stops the agent's turn. Offered while a message waits behind the agent's own running command, which only a stop ends. */
    onStop?: () => void;
    /** Send, or remove, a message kept from long ago. */
    onSendOld?: (id: string) => void;
    onRemoveOld?: (id: string) => void;
}

// One clock for the whole queue, however many messages stack: how long the oldest one has waited. It starts
// showing at one second, so a message that goes straight through never flashes "0s". It ticks only while the
// panel is on screen (the panel's own Show owns it).
const PendingTimer = (props: { since: Accessor<number> }): JSX.Element => {
    const tick = useTick(1000);
    const waited = createMemo(() => (tick(), Date.now() - props.since()));
    return (
        <Show when={waited() >= 1000}>
            <span class="agent-pending-timer">{formatElapsedCompact(waited())}</span>
        </Show>
    );
};

/** Messages that wait for the person: none of them goes unless they send it. */
const OldMessages = (props: {
    heading: "pendingPanel.unsent" | "pendingPanel.old";
    messages: Accessor<PendingMessage[]>;
    onSend?: (id: string) => void;
    onRemove?: (id: string) => void;
}): JSX.Element => (
    <Show when={props.messages().length > 0}>
        <div class="agent-pending-zone">
            <div class="agent-pending-header agent-pending-header-wraps">
                <span class="agent-pending-header-text">{t(props.heading, { count: props.messages().length })}</span>
            </div>
            <For each={props.messages()}>
                {(msg) => (
                    <div class="agent-pending-item" data-message-id={msg.id}>
                        <Show when={msg.attachments?.length}>
                            <AttachmentStrip attachments={msg.attachments!} />
                        </Show>
                        <Show when={msg.text}>
                            <pre>{msg.text}</pre>
                        </Show>
                        <Button variant="link" class="agent-pending-send-old" onClick={() => props.onSend?.(msg.id)}>
                            {t("pendingPanel.oldSend")}
                        </Button>
                        <Button variant="link" class="agent-pending-remove-old" onClick={() => props.onRemove?.(msg.id)}>
                            {t("pendingPanel.oldRemove")}
                        </Button>
                    </div>
                )}
            </For>
        </div>
    </Show>
);

export const PendingMessagesPanel = (props: PendingMessagesPanelProps): JSX.Element => {
    // Only surface messages that were genuinely queued behind a running turn.
    // Idle-send messages (enqueuedWhileBusy: false) are transparent — they
    // initiated the current turn and should never appear in this zone.
    const queuedMessages = createMemo(() =>
        props.pendingMessages().filter((m) => m.enqueuedWhileBusy && !m.old),
    );
    const unsentMessages = createMemo(() => props.pendingMessages().filter((m) => m.old && m.unsent));
    const oldMessages = createMemo(() => props.pendingMessages().filter((m) => m.old && !m.unsent));
    // SPEC_AGENT_WORKING_STATE_UNIFICATION_2026_09_04.md Phase 1: once
    // flushHeldMessages has actually started delivering an entry
    // (`PendingMessageFlushStarted`, dispatched right before its
    // `deliverToBackend` call), "sends at the agent's next step" is no
    // longer true — delivery is already in flight — and the recall/edit
    // affordance no longer applies to it. Only the still-open (non-flushing)
    // count keeps the original copy; a flushing-only queue gets its own,
    // honest wording instead of implying it's still waiting.
    const stillQueuedCount = createMemo(
        () => queuedMessages().filter((m) => !m.flushing).length,
    );
    // srv has the message but holds it behind the agent's live process (`agent-message-queued`): "reaching the
    // agent any moment" is not true then. The first such message is the one that goes next.
    const waiting = createMemo(() => queuedMessages().find((m) => m.flushing && m.waiting)?.waiting);
    const oldest = createMemo(() => Math.min(...queuedMessages().map((m) => m.createdAt)));
    // Offered only while every message waits behind the process: one still queued in the pane goes with Esc.
    const stop = createMemo(() => (waiting() && stillQueuedCount() === 0 ? props.onStop : undefined));
    return (
        <>
        <OldMessages heading="pendingPanel.unsent" messages={unsentMessages} onSend={props.onSendOld} onRemove={props.onRemoveOld} />
        <OldMessages heading="pendingPanel.old" messages={oldMessages} onSend={props.onSendOld} onRemove={props.onRemoveOld} />
        <Show when={queuedMessages().length > 0}>
            <div class="agent-pending-zone">
                {/* With the button, the sentence says what the button stops: it wraps instead of being cut. */}
                <div class="agent-pending-header" classList={{ "agent-pending-header-wraps": !!stop() }}>
                    <span class="agent-spinner-dot" />
                    <span class="agent-pending-header-text">
                        <Show
                            when={stillQueuedCount() > 0}
                            fallback={
                                <Show
                                    when={waiting()}
                                    fallback={
                                        <>
                                            {t("pendingPanel.sending", { count: queuedMessages().length })}
                                        </>
                                    }
                                >
                                    {(held) => (
                                        // A JSX expression, so the text follows the count and `ahead` while the panel stays in
                                        // this state (a bare ternary in the callback would be read once).
                                        <>
                                            {held().ahead > 0
                                                ? t("pendingPanel.waitingAhead", { count: queuedMessages().length, ahead: held().ahead })
                                                : t("pendingPanel.waiting", { count: queuedMessages().length })}
                                        </>
                                    )}
                                </Show>
                            }
                        >
                            {t("pendingPanel.queued", { count: stillQueuedCount() })}
                        </Show>
                    </span>
                    <Show when={stop()}>
                        {(onStop) => (
                            <Button variant="link" class="agent-pending-stop" onClick={onStop()} {...tip(t("pendingPanel.stopAndSendTip"))}>
                                {t("pendingPanel.stopAndSend")}
                            </Button>
                        )}
                    </Show>
                    <PendingTimer since={oldest} />
                </div>
                <For each={queuedMessages()}>
                    {(msg) => (
                        <div
                            class="agent-pending-item"
                            classList={{ "agent-pending-item-flushing": !!msg.flushing }}
                            data-message-id={msg.id}
                        >
                            <Show when={msg.attachments?.length}>
                                <AttachmentStrip attachments={msg.attachments!} />
                            </Show>
                            <Show when={msg.text}>
                                <pre>{msg.text}</pre>
                            </Show>
                        </div>
                    )}
                </For>
            </div>
        </Show>
        </>
    );
};

PendingMessagesPanel.displayName = "PendingMessagesPanel";
