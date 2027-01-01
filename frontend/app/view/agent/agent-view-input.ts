// Copyright 2024, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What an agent pane takes in from the person: scroll jumps, in-session search and its keys, zoom,
 * file drops and the pane's width. Split out of AgentPresentationView; the hooks are called in the
 * order they were there.
 */

import { feedSize } from "@/app/agent-model/live-feed";
import { registerPaneStats, searchState } from "@/app/diag/pane-stats";
import { historyRestoring } from "@/app/store/agent-document-store";
import { snapshot as layoutSnapshot } from "@/app/store/agent-pane-layout-store";
import { paneZoom } from "@/app/store/pane-zoom-local";
import { createMemo, onCleanup, type Accessor } from "solid-js";
import type { AgentViewModel } from "./agent-model";
import type { PaneFoundation } from "./agent-view-foundation";
import type { PaneLate } from "./agent-view-late";
import type { HistoryAndFeed, useShownDocument } from "./agent-view-transcript";
import { useAgentDropAttach } from "./hooks/useAgentDropAttach";
import { useAgentKeyboard } from "./hooks/useAgentKeyboard";
import { useInSessionSearch } from "./hooks/useInSessionSearch";
import { useJektsAwaitingYou } from "./hooks/useJektsAwaitingYou";
import { usePersonMessageJump } from "./hooks/usePersonMessageJump";
import { usePtyWidth } from "./hooks/usePtyWidth";
import { whenDone } from "./hooks/walk-back";
import { liveEarlierMessages } from "./live-earlier";
import { useScrollToNode } from "./hooks/useScrollToNode";
import { useShowMessage } from "./hooks/useShowMessage";
import { showInPanelIfHeld } from "./messages/messages-state";
import { createSearchReveal } from "./search-reveal";
import { focusSearchField, registerSearchControls, restoreFocusToComposer } from "./search/search-bridge";
import { topVisibleNodeId } from "./search/top-row";
import { rawIdAtOrAfter, topRowId } from "./search/transcript-index";

/**
 * The person-message jump (agent-model/jump-to-message.ts): Up/Down walk the shown document's person messages, and past
 * the oldest loaded one an older page or Agent History (live-earlier.ts).
 */
function usePaneMessageJump(
    p: { model: AgentViewModel; agentId: string; feed: HistoryAndFeed; shown: ReturnType<typeof useShownDocument>; late: PaneLate },
    jumpTo: ReturnType<typeof useScrollToNode>["jumpTo"]
) {
    const { history } = p.feed;
    // Through the list, which keeps the reader's place as the page comes in above it; without it when it is busy.
    const loadOlder = async (): Promise<void> => {
        if (p.late.pageOlder?.()) await whenDone(history.loadingOlder);
        else await history.loadOlder();
    };
    return usePersonMessageJump(
        p.model.blockId,
        p.shown.shownDocument,
        p.feed.liveFeed.followingBottom,
        (id, latest) => jumpTo(id, undefined, latest ? "latest" : "top"),
        (reason) => p.late.scrollToBottom?.(reason),
        liveEarlierMessages({
            blockId: p.model.blockId,
            // Another computer's agent has no History tab here.
            agentId: p.feed.remote ? undefined : p.agentId,
            history: { ...history, loadOlder },
            rolledOff: p.feed.liveFeed.earlierHistoryAvailable,
            canPageOlder: p.feed.liveFeed.canPageOlder,
            nodes: p.shown.shownDocument,
        }),
        () => p.late.root
    );
}

export function usePaneInput(p: { found: PaneFoundation; model: AgentViewModel; agentId: string; feed: HistoryAndFeed; shown: ReturnType<typeof useShownDocument>; late: PaneLate }) {
    const { found, model, late } = p;
    const { paneModel, block } = found;
    const { viewControls } = p.shown;

    // Jump command as a signal: AgentDocumentView reacts and scrolls inside its own container (hooks/useScrollToNode.ts).
    const scroll = useScrollToNode();

    // A match inside a run the pane's view hides opens that run until the search ends (search-reveal.ts).
    const reveal = createSearchReveal({
        shown: p.shown.shownDocument,
        setPins: (update) => found.agentAtoms().documentStateAtom[1]((prev) => ({ ...prev, pinnedNodes: update(prev.pinnedNodes) })),
        jumpTo: scroll.jumpTo,
    });

    // "Show message" from the card, the panel's strip and rows (hooks/useShowMessage.ts).
    const { show, marked } = useShowMessage({ blockId: model.blockId, document: paneModel.document, shown: p.shown.shownDocument, jumpTo: reveal.jumpTo });

    // A sensitive jekt that waits on the person: a card above the composer and a wait for the pane (jekts-awaiting-you.ts).
    useJektsAwaitingYou({ blockId: model.blockId, getDocument: p.shown.getDocument, jumpTo: show });

    // In-session search over the loaded document slice: matches, navigation, highlight. A new query starts at the
    // first match from the row at the top of the screen; a query with no match closes what a jump opened.
    const search = useInSessionSearch({
        blockId: model.blockId,
        document: paneModel.document,
        restoring: () => historyRestoring(model.blockId),
        // A match inside a message only the Messages panel holds opens it there: the conversation has no row for it.
        jumpTo: (id, occurrence) => void (showInPanelIfHeld(model.blockId, paneModel.document(), id) || reveal.jumpTo(id, occurrence)),
        onClose: () => {
            reveal.release();
            restoreFocusToComposer(model.blockId);
        },
        onNoMatch: reveal.release,
        topNodeId: () => {
            // The drawn rows answer for the streaming tail too, which the layout slice has no rows for.
            const at = layoutSnapshot(model.blockId);
            const top = topVisibleNodeId(late.root) ?? (at ? topRowId(found.layoutView()?.rows ?? [], at.scrollTop) : null);
            // The rows on screen include hidden-run lines and dividers that the document holds under no id of their own.
            return rawIdAtOrAfter(p.shown.shownDocument(), top, new Set(paneModel.document().map((n) => n.id)));
        },
    });

    // What this pane holds, for the renderer's five-minute state line (diag/renderer-state-diagnostic.ts).
    onCleanup(
        registerPaneStats(model.blockId, () => ({
            rows: paneModel.document().length,
            search: searchState(search.visible(), search.text()),
            bytes: feedSize(paneModel.document()).bytes,
        }))
    );

    // One way in: Ctrl+F, the header magnifier and the palette open the bar; with it open, they put the caret in its
    // field with the text selected. Esc, the close button and the magnifier close it (search/search-bridge.ts).
    const openSearch = () => (search.visible() ? focusSearchField(model.blockId) : search.setVisible(true));
    onCleanup(
        registerSearchControls(model.blockId, {
            visible: search.visible,
            open: openSearch,
            toggle: () => (search.visible() ? search.close() : search.setVisible(true)),
        })
    );

    const messageJump = usePaneMessageJump(p, scroll.jumpTo);

    // Pane-scoped Ctrl+F and F3 (hooks/useAgentKeyboard.ts).
    useAgentKeyboard({
        blockId: model.blockId,
        onToggleSearch: openSearch,
        searchOpen: search.visible,
        onStepSearch: (backward) => (backward ? search.prev() : search.next()),
        onCycleView: viewControls.cycle,
        onFollowDefaultView: viewControls.followDefault,
    });

    // Per-pane zoom: `term:zoom` in block meta, the key terminal panes use; the level just asked for while its
    // write is on its way, else the stored one. The universal zoom framework owns the input (keymodel.ts,
    // app.tsx) and the persistence, so this file has no zoom handlers of its own.
    const zoomFactor = createMemo(() => paneZoom(model.blockId, block()?.meta));

    // File drops: this pane's hook for the window-level controller (tray, or copy + `@filename`).
    useAgentDropAttach({
        blockId: model.blockId,
        rootRef: () => late.root,
    });

    // Pane width -> PTY cols, so tools in the agent CLI wrap to the pane instead of the opening `cols: 80`
    // (hooks/usePtyWidth.ts). Lines already captured keep their wrap.
    usePtyWidth({
        blockId: model.blockId,
        elementRef: () => late.root,
        log: found.shell.log,
    });

    // The row the transcript marks: the search's current match, else the message "Show message" just took the person to.
    const highlightId = createMemo(() => search.highlightId() ?? marked());

    return { scroll, search, zoomFactor, show, highlightId, messageJump };
}
