// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the composer's functions (composer-actions.ts, composer-keys.ts) share: the textarea, the
 * callbacks the pane passes, the history and Esc-undo state, and the signals the footer renders from.
 * `AgentFooter` builds one per instance; the functions take it first.
 */

import type { Accessor } from "solid-js";
import type { AttachmentRef } from "@/types/rpc/AttachmentRef";
import type { AttachmentDraft } from "../attachments/attachment-draft";
import type { SlashCommand } from "../commands/types";
import type { Recalled } from "../hooks/recall-waiting";

/** The footer props the composer's functions call. Read at call time, so a prop swapped by the pane is seen. */
export interface ComposerCallbacks {
    /** `attachments`: ready images from the tray, in order (may be empty). */
    onSendMessage?: (message: string, attachments?: AttachmentRef[]) => void | Promise<void>;
    /** Why `message` must not be sent now. It stays in the box. */
    sendHeld?: (message: string, attachments: AttachmentRef[]) => string | undefined;
    /**
     * Called when the user types in the composer. Used to tell the document
     * view to scroll to the latest content so the composer input is visually
     * anchored to the most recent message. Fires RAF-debounced — one callback
     * per animation frame regardless of how many keystrokes queued up.
     */
    onTyping?: () => void;
    /**
     * Called on Esc when the textarea is empty (or whitespace only). With
     * text in the textarea, Esc clears instead. See SPEC_AGENT_PANE_FOLLOWUPS
     * item #9.
     *
     * The parent decides what Esc actually does, mirroring Claude Code CLI:
     * if a message is already queued (sitting behind a running turn), Esc
     * delivers it to the live agent right now instead of waiting for the
     * next natural breakpoint — "stop and consider this now." Only when
     * nothing is queued does it fall back to sending SIGINT (equivalent to
     * Ctrl+C in a terminal). See SPEC_AGENT_ESCAPE_STEER_QUEUED_MESSAGE_2026_07_06.md.
     */
    /** Returns false when there was nothing to stop. */
    onStopAgent?: () => boolean | void;
    /**
     * Recall the most-recently queued ("send now") message — invoked on
     * ArrowUp when the composer is empty (Claude-Code-CLI un-queue gesture).
     * Returns the recalled message text (and removes it from the queue), or
     * null when nothing is queued. The composer restores the text for editing.
     * A message srv holds behind the agent's process comes back as a promise
     * (srv removes it first; null when it was too late).
     */
    onRecallLatestQueued?: () => Recalled | Promise<Recalled | null> | null;
}

export interface ComposerCtx {
    props: ComposerCallbacks;
    textarea: () => HTMLTextAreaElement | undefined;
    /** Undefined for callers that pass no viewModel; draft persistence is then a no-op. */
    draftBlockId: string | undefined;
    /** The defined agent whose history srv keeps, if any. */
    historyAgent: string | null;
    /** Files attached to the unsent message. */
    attachmentDraft: AttachmentDraft | undefined;
    /** Sent messages, oldest first: the agent's own, or this block's. `hist.pos === sentHistory.length` means "showing the live draft". */
    sentHistory: string[];
    hist: { pos: number; draft: string };
    /** Draft cleared by Esc, held for Undo. One level deep: Esc-clear is the only destructive programmatic edit. */
    escClearedDraft: string | null;
    /** What the box holds while that snapshot can be restored: nothing after an Esc-clear, the pick after Ctrl+R. */
    undoWhile: string;
    /** Set while the agent's stored draft is being read: nothing is written over it until then. */
    storedUnread?: boolean;
    /** True between compositionstart and compositionend. */
    composing: boolean;
    typingScrollPending: boolean;
    focusLastTile: (() => void) | undefined;
    autocompletePrefix: Accessor<string | null>;
    setAutocompletePrefix: (prefix: string | null) => void;
    autocompleteIndex: Accessor<number>;
    setAutocompleteIndex: (update: number | ((i: number) => number)) => void;
    completions: Accessor<SlashCommand[]>;
    setIsBangCmd: (bang: boolean) => void;
    setHistorySearch: (open: boolean) => void;
    showSendHint: (text: string) => void;
    /** What the placeholder shows, not the raw meta: a suggestion masked at send time is not offered. */
    visibleSuggestion: Accessor<string | undefined>;
    maskCurrentSuggestion: () => void;
}
