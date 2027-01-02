// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the composer does to its textarea and to the pane: programmatic writes, input handling,
 * send, undo of an Esc-clear, and restoring a draft on mount. The textarea is UNCONTROLLED (the DOM
 * owns the value, for typing performance), so every write here sets `.value` directly and persists
 * the draft itself.
 */

import { t } from "@/app/i18n/i18n";
import { markEnd, markStart } from "@/perf";
import { snapshot as paneSnapshot } from "@/app/store/agent-pane-state-store";
import { MENU_ICON } from "@/app/util/menu-icons";
import { isBangCommand } from "../bang-command";
import { attachmentNoun, fileKind } from "../attachments/file-kind";
import { holdsWords, joinDraft, noteComposerDraftRead, noteComposerOpenedWith } from "../composer-restore";
import { getComposerDraft, saveSentHistory, SENT_HISTORY_MAX, setComposerDraft, setStashedDraft } from "../reload-persistence";
import { agentDraft, draftFits, flushAgentDraft, keepDraftFiles, rememberSent, saveAgentDraft, takeDraftFiles } from "../agent-input-history";
import type { SlashCommand } from "../commands/types";
import { settlePastedCopies } from "../hooks/pasted-copies";
import type { ComposerCtx } from "./composer-context";

/** Show the dropdown only for a value that starts with `/` and has no space or newline: past the command name the user is filling in args. */
export function updateAutocomplete(c: ComposerCtx): void {
    const ta = c.textarea();
    if (!ta) return;
    if (c.composing) return;
    const val = ta.value;
    if (val.startsWith("/") && !val.includes(" ") && !val.includes("\n")) {
        const prefix = val.slice(1);
        if (c.autocompletePrefix() !== prefix) {
            c.setAutocompletePrefix(prefix);
            c.setAutocompleteIndex(0);
        }
    } else if (c.autocompletePrefix() !== null) {
        c.setAutocompletePrefix(null);
    }
}

/**
 * Keep what the box holds as the agent's draft in srv; not while the stored one is unread, which that would replace.
 * What is set aside goes in front, as when the pane moves: this window's copy of it ends with the window (closed, quit,
 * upgraded). Too long together, the box alone is kept.
 */
function keepDraft(c: ComposerCtx, text: string): void {
    if (!c.historyAgent || c.storedUnread) return;
    const aside = c.hist.draft;
    const both = !aside || text === aside ? text : text.trim() ? joinDraft(aside, text) : aside;
    saveAgentDraft(c.historyAgent, draftFits(both) ? both : text);
}

/**
 * Every programmatic composer write goes through here (Esc-clear, undo-restore, history recall,
 * ghost-text accept, autocomplete accept, voice). Persisting here, not just on input, means an
 * Esc-clear to empty also clears the persisted draft instead of resurrecting the pre-clear text on
 * the next tab switch back.
 */
export function writeComposerValue(c: ComposerCtx, text: string): void {
    const ta = c.textarea();
    if (!ta) return;
    ta.value = text;
    storeStashBefore(c, text);
    if (c.draftBlockId) setComposerDraft(c.draftBlockId, text);
    keepDraft(c, text);
}

export function acceptCompletion(c: ComposerCtx, cmd: SlashCommand): void {
    const ta = c.textarea();
    if (!ta) return;
    writeComposerValue(c, `/${cmd.name} `);
    c.setAutocompletePrefix(null);
    c.setIsBangCmd(false);
    ta.focus();
    c.props.onTyping?.();
}

/**
 * Replace the composer's content programmatically (history recall, queued un-send) and park the
 * caret. Deliberately does NOT dispatch an `input` event, so it never trips the history-cursor reset
 * in `handleInput`. It consumes the Undo snapshot: every caller is a fresh edit that supersedes it,
 * as typing does (the undo-restore reads the snapshot as its `text` argument first). With
 * `keepForUndo`, what the box held becomes the new snapshot: for a write that replaces typed text. `shown`: a sent
 * message being looked at, which the stored draft does not take.
 */
export function setComposerValue(c: ComposerCtx, text: string, caret: "start" | "end" = "end", keepForUndo = false, shown = false): void {
    const ta = c.textarea();
    if (!ta) return;
    const typed = ta.value;
    c.escClearedDraft = keepForUndo && typed.trim() && typed !== text ? typed : null;
    c.undoWhile = text;
    if (shown) ta.value = text;
    else writeComposerValue(c, text);
    const pos = caret === "start" ? 0 : text.length;
    ta.setSelectionRange(pos, pos);
    c.setIsBangCmd(isBangCommand(text));
    updateAutocomplete(c);
    c.props.onTyping?.();
}

/**
 * The typing handler is tightly scoped: one boolean check and, at most once per frame, a
 * requestAnimationFrame enqueue, with no layout reads (SPEC_INPUT_RESPONSIVENESS §7.1; the mark span
 * ends before the RAF enqueue so it measures only the synchronous cost). The ghost-text suggestion is
 * deliberately NOT cleared here: only a new turn and session end clear it, so deleting back to empty
 * shows it again (SPEC_NEXT_PROMPT_SUGGESTION_RESTORE_ON_CLEAR_2026_08_10.md §2).
 */
export function handleInput(c: ComposerCtx): void {
    const ta = c.textarea();
    // A manual edit exits history navigation: the next ArrowUp starts again from the newest sent message.
    c.hist.pos = c.sentHistory.length;
    // Any real keystroke supersedes the Esc-cleared snapshot, so Ctrl/Cmd+Z falls through to native undo.
    c.escClearedDraft = null;
    // Persist the draft synchronously (a Map.set needs no debounce, and must not depend on the optional onTyping).
    if (ta) storeStashBefore(c, ta.value);
    if (c.draftBlockId && ta) setComposerDraft(c.draftBlockId, ta.value);
    if (ta) keepDraft(c, ta.value);
    markStart("agent-keystroke");
    updateAutocomplete(c);
    c.setIsBangCmd(isBangCommand(ta?.value ?? ""));
    const cb = c.props.onTyping;
    if (!cb) {
        markEnd("agent-keystroke", "done");
        return;
    }
    if (c.typingScrollPending) {
        markEnd("agent-keystroke", "coalesced");
        return;
    }
    c.typingScrollPending = true;
    markStart("agent-input-raf");
    requestAnimationFrame(() => {
        c.typingScrollPending = false;
        markEnd("agent-input-raf", "fired");
        markStart("agent-input-raf-cb");
        cb();
        markEnd("agent-input-raf-cb", "done");
    });
    markEnd("agent-keystroke", "scheduled");
}

/** Restore the snapshot while the box still holds what replaced it, else fall through to the browser's own undo (a no-op if its stack is empty). */
export function undoComposer(c: ComposerCtx): void {
    const ta = c.textarea();
    if (!ta) return;
    ta.focus();
    if (c.escClearedDraft != null && ta.value === c.undoWhile) {
        setComposerValue(c, c.escClearedDraft);
        return;
    }
    document.execCommand("undo");
}

/** The "Undo" entry for the composer's right-click menu: enabled with an Esc-cleared draft to restore or any text native undo could act on. */
export function composerUndoItems(c: ComposerCtx): ContextMenuItem[] {
    return [
        {
            label: t("attachmentTray.undo"),
            icon: MENU_ICON.undo,
            enabled: c.escClearedDraft != null || (c.textarea()?.value.length ?? 0) > 0,
            click: () => undoComposer(c),
        },
    ];
}

/** Keep, or with "" forget, what was typed before a sent message was looked at. The stored draft still holds it. */
export function stashDraft(c: ComposerCtx, text: string): void {
    c.hist.draft = text;
    if (c.draftBlockId) setStashedDraft(c.draftBlockId, "");
}

/** The stored draft is about to take `text`: what was left behind is stored apart, or a remount would lose it. */
function storeStashBefore(c: ComposerCtx, text: string): void {
    if (c.draftBlockId && c.hist.draft && text !== c.hist.draft) setStashedDraft(c.draftBlockId, c.hist.draft);
}

/** Record a sent message in the shell-style history, skipping a consecutive duplicate. */
function recordSent(c: ComposerCtx, message: string): void {
    if (c.historyAgent) {
        rememberSent(c.historyAgent, message);
    } else if (message.trim() && message !== c.sentHistory[c.sentHistory.length - 1]) {
        c.sentHistory.push(message);
        if (c.sentHistory.length > SENT_HISTORY_MAX) c.sentHistory.shift();
        if (c.draftBlockId) saveSentHistory(c.draftBlockId);
    }
}

/** Why a send must wait for attachments, or null: some are still being processed. */
function sendBlockedHint(c: ComposerCtx): string | null {
    const processing = c.attachmentDraft?.processingCount() ?? 0;
    if (processing > 0) {
        const kinds = c.attachmentDraft!
            .items()
            .filter((i) => i.status === "processing")
            .map((i) => fileKind(i.info?.kind, i.name));
        const noun = attachmentNoun(processing, kinds);
        return t("composerActions.waitingAttachments", { n: String(processing), noun });
    }
    return null;
}

/** Sends what is in the box. True when a message went; false when there was nothing to send or the send was held back. */
export function handleSend(c: ComposerCtx): boolean {
    const ta = c.textarea();
    if (!ta) return false;
    const message = ta.value;
    const processingHint = sendBlockedHint(c);
    if (processingHint) {
        c.showSendHint(processingHint);
        return false;
    }
    const attachments = c.attachmentDraft?.refs() ?? [];
    if (!message.trim() && attachments.length === 0) return false;
    // The pane can show before its conversation has loaded. A send then is refused by the init guard
    // after this handler has cleared the draft, so the message would be lost: keep it and say why (#4374).
    if (c.draftBlockId && paneSnapshot(c.draftBlockId)?.initPhase.kind === "InitPending") {
        c.showSendHint(t("composerActions.waitingConversation"));
        return false;
    }
    // Held before anything is cleared: the words stay in the box, so nothing has to be kept and given back.
    const held = c.props.sendHeld?.(message, attachments);
    if (held) {
        c.showSendHint(held);
        return false;
    }
    if (!c.props.onSendMessage) return false;
    // agent-submit span (SPEC_INPUT_RESPONSIVENESS §7.1) includes the synchronous onSendMessage cost.
    markStart("agent-submit");
    // Plain messages keep the one-argument call.
    if (attachments.length > 0) {
        c.props.onSendMessage(message, attachments);
        c.attachmentDraft?.clearAfterSend();
    } else {
        c.props.onSendMessage(message);
    }
    // A file pasted into the working folder whose @mention was taken out of this message is not kept.
    if (c.draftBlockId) void settlePastedCopies(c.draftBlockId, message);
    recordSent(c, message);
    c.hist.pos = c.sentHistory.length;
    // Hide the suggestion that is current in meta right now (useComposerPlaceholder).
    c.maskCurrentSuggestion();
    // What was being typed when an older message was taken to be sent again is back in the box, unless it just went.
    const back = c.hist.draft === message ? "" : c.hist.draft;
    // No longer set aside before the box is written: the stored draft would keep it beside what the box holds.
    stashDraft(c, "");
    writeComposerValue(c, back);
    // A sent message supersedes any pending Esc-cleared snapshot: the empty box must not resurrect old text via Ctrl/Cmd+Z.
    c.escClearedDraft = null;
    c.setAutocompletePrefix(null);
    c.setIsBangCmd(isBangCommand(back));
    // Scroll the new user message into view (the document signal is flushed synchronously before this point).
    c.props.onTyping?.();
    markEnd("agent-submit", "sent");
    return true;
}

/**
 * Restore a draft left behind by a prior mount of this block (a tab switch away and back). A direct
 * `.value` write, like every other programmatic write here, that does not dispatch `input` and so
 * does not trip the history-cursor reset before the user has touched anything. After a restart or in
 * a new pane, the agent's own draft is used. It is read also when this window has text of its own
 * for the block: srv adds to the stored draft what a Shut down found waiting, and the block can stay.
 * What the person types before it arrives stays, with the stored words behind it.
 */
export function restoreDraftOnMount(c: ComposerCtx): void {
    if (!c.textarea()) return;
    const files = restoreDraftFiles(c);
    const restore = (draft: string): void => {
        const ta = c.textarea();
        if (!ta || ta.value) return;
        ta.value = draft;
        c.setIsBangCmd(isBangCommand(draft));
        updateAutocomplete(c);
    };
    const fromAgent = async (agent: string, own: string) => {
        c.storedUnread = true;
        // A write of this window's still waiting goes first: read before it, the stored draft would be behind the box.
        await flushAgentDraft(agent);
        const stored = await agentDraft(agent);
        c.storedUnread = false;
        const ta = c.textarea();
        // A box that is gone leaves it to the one that is there now, and would write over what that one holds.
        if (!ta?.isConnected) return;
        // What was typed or sent while the answer was out is written now.
        if (ta.value !== own) keepDraft(c, ta.value);
        if (!stored) return;
        // Beside text of this window's own, only what stands behind that text in the stored draft is new. What this
        // window has set aside may stand in front of it, put there when the composer last went: that is not new either.
        const kept = own.trimEnd();
        const aside = c.hist.draft.trimEnd();
        const rest = aside && stored.text.startsWith(`${aside}\n\n`) ? stored.text.slice(aside.length + 2) : stored.text;
        const behind = (text: string) => (text === kept ? "" : text.startsWith(`${kept}\n\n`) ? text.slice(kept.length + 2) : null);
        const added = !kept ? rest : (behind(stored.text) ?? behind(rest) ?? "");
        // What this window has set aside is not new: it comes back by Esc or a send.
        if (!added || added === c.hist.draft || holdsWords(ta.value, added)) return;
        if (!ta.value && !kept) restore(added);
        else {
            const { value, selectionStart, selectionEnd } = ta;
            writeComposerValue(c, joinDraft(value, added));
            if (value.trim()) ta.setSelectionRange(selectionStart, selectionEnd);
        }
        if (c.draftBlockId) noteComposerOpenedWith(c.draftBlockId, stored);
    };
    const draft = c.draftBlockId ? getComposerDraft(c.draftBlockId) : undefined;
    if (draft) restore(draft);
    const text = c.historyAgent ? fromAgent(c.historyAgent, draft ?? "") : undefined;
    if (c.draftBlockId) noteComposerDraftRead(c.draftBlockId, Promise.allSettled([files, text]));
}

/** The files of messages that never went, kept with the agent's draft, back into the tray. */
async function restoreDraftFiles(c: ComposerCtx): Promise<void> {
    const agent = c.historyAgent;
    const tray = c.attachmentDraft;
    if (!agent || !tray) return;
    const files = await takeDraftFiles(agent);
    if (files.length === 0) return;
    // Gone while srv answered: a tray nobody shows would lose them, so they stay with the draft.
    if (!c.textarea()?.isConnected) return void (await keepDraftFiles(agent, files));
    // Not waited for: words that come back to this box wait for this, and looking the files up can take until the
    // connection is back.
    const has = tray.refs();
    void tray.restoreRefs(files.filter((file) => !has.some((h) => h.id === file.id)));
}
