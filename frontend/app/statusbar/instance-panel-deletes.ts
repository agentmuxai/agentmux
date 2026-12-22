// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What the status bar panel's trash does, for each kind of line. */

import { getApi, type FloatingPaneEntry, type WindowEntry } from "@/store/global";
import { type ClosedWindow } from "@/store/services";
import { requestRemoveClosedWindow, requestRemoveWindow, type RemoveQuestion } from "@/app/window/window-close";
import { createSignal } from "solid-js";
import { linesMoved } from "./repeated-press";
import { isHeldWindow } from "./window-slot-keys";

interface PanelDeletes {
    onlyOpenWindow: () => boolean;
    resolveEntryWindowId: (entry: WindowEntry) => string | null;
    /** What a question calls a line. */
    nameOf: (entry: WindowEntry) => string;
    floatingNameOf: (entry: FloatingPaneEntry) => string;
    /** A window being removed gives up its slot, and leaves the list (or comes back when its close fails). */
    discard: (entry: WindowEntry) => void;
    hide: (label: string, hidden: boolean) => void;
    hideFloating: (label: string, hidden: boolean) => void;
    refreshClosed: () => void;
}

export function useInstancePanelDeletes(p: PanelDeletes) {
    // What a delete asks first, when agents are at stake (window-close.ts): a panel in this popover, over nothing.
    const [removeQuestion, setRemoveQuestion] = createSignal<RemoveQuestion | null>(null);
    const removeOpen = (entry: WindowEntry) => {
        if (p.onlyOpenWindow() || removeQuestion()) return;
        // A row whose window id has not arrived (no opacity slider yet) is closed by its label, not ignored.
        const label = entry.label;
        void requestRemoveWindow(
            { windowId: p.resolveEntryWindowId(entry), label },
            () => {
                linesMoved();
                p.discard(entry);
                p.hide(label, true); // the window is certain to go: its row goes now
            },
            () => p.hide(label, false), // the close failed (it said so): the window is still there
            setRemoveQuestion,
            { name: p.nameOf(entry) },
        ).then(p.refreshClosed);
    };
    const removeClosed = (w: ClosedWindow) => {
        if (isHeldWindow(w) || removeQuestion()) return;
        const gone = () => {
            linesMoved();
            p.refreshClosed();
        };
        void requestRemoveClosedWindow(w, gone, setRemoveQuestion);
    };
    // A floating pane is a window of its own, closed by the route its own code uses.
    const removeFloating = (entry: FloatingPaneEntry) => {
        if (removeQuestion()) return;
        const closeIt = (label: string) => getApi().closeWindowByLabel(label);
        const label = entry.label;
        void requestRemoveWindow(
            { windowId: entry.windowId, label },
            () => {
                linesMoved();
                p.hideFloating(label, true);
            },
            () => p.hideFloating(label, false),
            setRemoveQuestion,
            { name: p.floatingNameOf(entry), close: closeIt, pane: true },
        );
    };
    return { removeQuestion, clearRemoveQuestion: () => void setRemoveQuestion(null), removeOpen, removeClosed, removeFloating };
}
