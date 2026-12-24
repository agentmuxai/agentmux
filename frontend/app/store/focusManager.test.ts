// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// SPEC_PANE_SELECT_AUTOFOCUS_2026_09_22.md: `requestNodeFocus()` used to be
// a hardcoded no-op even though every within-tab pane-selection path
// (click, arrow-key nav, Cmd+1..9, pane creation) already dispatched through
// it via the layout tree's FocusNode/InsertNode/MagnifyNodeToggle reducer
// cases. This suite pins the fixed behavior — real delegation to
// refocusNode() — plus the new claimFocusOnMount() entry point views use on
// their own mount, and the modal guard both share.

import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hasOpenModals = vi.fn(() => false);
vi.mock("@/app/store/modalmodel", () => ({
    modalsModel: { hasOpenModals: () => hasOpenModals() },
}));

let focusedNode: { id: string; data?: { blockId?: string } } | null = null;
const focusNode = vi.fn();
const activeLayoutModel = {
    focusedNode: () => focusedNode,
    focusNode: (id: string) => focusNode(id),
};
// Window tabs' own layout models, by tab id (a tab shown ahead of the commit).
let shownTabModels: Record<string, typeof activeLayoutModel> = {};
// The window's pinned pane, and whether the person is working in it.
let pinned: { blockId: string; tabId: string; nodeId: string | null; members: string[] } | null = null;
let workingInPinned = false;
vi.mock("@/app/store/pin-state", () => ({ pinnedPane: () => pinned }));
vi.mock("@/app/store/pin-focus", () => ({
    pinnedLayoutModelInFocus: () => (pinned && workingInPinned ? shownTabModels[pinned.tabId] : undefined),
}));
vi.mock("@/layout/index", () => ({
    getLayoutModelForStaticTab: () => activeLayoutModel,
    getLayoutModelForTabById: (tabId: string) => shownTabModels[tabId],
}));

const giveFocus = vi.fn(() => true);
let bcmForBlockId: Record<string, { viewModel: { viewType?: string; giveFocus?: () => boolean } }> = {};
const [activeTabId, setActiveTabId] = createSignal("tab-1");
const [tabSwitching, setTabSwitching] = createSignal(false);
const [gatingNodeIds, setGatingNodeIds] = createSignal<ReadonlySet<string>>(new Set());
vi.mock("@/app/store/tab-reveal", () => ({
    tabSwitching: () => tabSwitching(),
    gatingNodeIds: () => gatingNodeIds(),
}));
// The host: what it says about the window's input, and the request for the keyboard.
let hostSays: ((report: InputOwnerReport) => void) | null = null;
const reclaimWindowFocus = vi.fn((_windowLabel: string) => Promise.resolve());
vi.mock("@/app/store/global", () => ({
    atoms: { activeTabId: () => activeTabId() },
    getApi: () => ({
        listen: (_event: string, cb: (report: InputOwnerReport) => void) => {
            hostSays = cb;
            return Promise.resolve(() => {});
        },
        inputOwnerState: () => Promise.resolve(null),
        reclaimWindowFocus,
    }),
}));
vi.mock("@/app/store/block-component-models", () => ({
    blockComponentModelMap: { get: (blockId: string) => bcmForBlockId[blockId] },
}));

// Which block (if any) currently holds a real user caret — the
// SPEC_PANE_CLICK_THROUGH_INPUT_FOCUS_2026_09_23.md guard. focusutil.test.ts
// covers the DOM logic itself; here it's just a switch.
let caretInBlock: string | null = null;
let caretOutsidePanes = false;
vi.mock("@/util/focusutil", () => ({
    focusedBlockId: () => focusedNode?.data?.blockId ?? null,
    userCaretInBlock: (blockId: string) => caretInBlock === blockId,
    caretInEditableOutsidePanes: () => caretOutsidePanes,
}));

// Frames run only when a test says so.
let frames: FrameRequestCallback[] = [];
vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => frames.push(cb));
vi.stubGlobal("cancelAnimationFrame", () => {
    frames = [];
});
function runFrames(n = 1): void {
    for (let i = 0; i < n; i++) {
        const due = frames;
        frames = [];
        due.forEach((cb) => cb(0));
    }
}

let overlayOver: string | null = null;
let overlayReleased: (() => void) | null = null;
vi.mock("@/app/platform/pane-overlay", () => ({
    useHiddenTabMarker: () => () => undefined,
    overlayCoversPane: (blockId: string) => overlayOver === blockId,
    onKeyOverlayPlaced: () => () => {},
    onPaneOverlayReleased: (cb: () => void) => {
        overlayReleased = cb;
        return () => {};
    },
}));

import { push as pushModal, remove as removeModal } from "@/app/element/modal-stack";
import { FOCUS_RETRY_FRAMES, focusBlockAfterShown, focusManager, installFocusFollowsSelection, ORPHAN_RETURNS_MAX, resetFocusEchoGuard, WINDOW_FOCUS_ECHO_MS, WINDOW_FOCUS_SETTLE_MS } from "./focusManager";
import { registerInputOwnerTracking } from "./input-owner";
import { holdPaneFocus } from "@/util/link-focus";
import { keepFocusOutOfHiddenTab } from "@/app/workspace/tab-focus-guard";

describe("focusManager", () => {
    beforeEach(() => {
        hasOpenModals.mockReset().mockReturnValue(false);
        focusNode.mockClear();
        giveFocus.mockClear().mockReturnValue(true);
        focusedNode = { id: "node-1", data: { blockId: "block-1" } };
        caretInBlock = null;
        shownTabModels = {};
        pinned = null;
        workingInPinned = false;
        caretOutsidePanes = false;
        overlayOver = null;
        frames = [];
        document.body.innerHTML = "";
        vi.spyOn(document, "hasFocus").mockReturnValue(true);
        bcmForBlockId = { "block-1": { viewModel: { giveFocus } } };

        // jsdom doesn't ship a real dummy-focus target; keep the fallback
        // path callable without a DOM query throwing. Other ids resolve
        // normally (jsdom's querySelector("#id") goes through here too).
        const byId = Document.prototype.getElementById;
        vi.spyOn(document, "getElementById").mockImplementation((id) => (id.endsWith("-dummy-focus") ? null : byId.call(document, id)));
    });

    describe("requestNodeFocus", () => {
        it("delegates to refocusNode() instead of being a no-op", () => {
            focusManager.requestNodeFocus();
            expect(giveFocus).toHaveBeenCalledTimes(1);
        });
    });

    describe("refocusNode", () => {
        it("focuses the active tab's currently-focused block", () => {
            focusManager.refocusNode();
            expect(focusNode).toHaveBeenCalledWith("node-1");
            expect(giveFocus).toHaveBeenCalledTimes(1);
        });

        /** The pinned pane, a pane of tab `home` (not the showing one), selected in that tab's layout. */
        function pinnedPaneOfAnotherTab() {
            const home = { focusedNode: () => ({ id: "pin-node", data: { blockId: "pin-block" } }), focusNode: (id: string) => focusNode(id) } as unknown as typeof activeLayoutModel;
            shownTabModels = { home };
            pinned = { blockId: "pin-block", tabId: "home", nodeId: "pin-node", members: ["pin-block"] };
            const pinGive = vi.fn(() => true);
            bcmForBlockId["pin-block"] = { viewModel: { giveFocus: pinGive } };
            return { home, pinGive };
        }

        it("stays with the pinned pane while the person works in it, not the showing tab's selection", () => {
            const { pinGive } = pinnedPaneOfAnotherTab();
            workingInPinned = true;

            focusManager.refocusNode();

            expect(focusNode).toHaveBeenCalledWith("pin-node");
            expect(pinGive).toHaveBeenCalledTimes(1);
            expect(giveFocus).not.toHaveBeenCalled();
        });

        it("follows a click in the pinned pane, reported by its own tab's layout, before the caret is in it", () => {
            const { home, pinGive } = pinnedPaneOfAnotherTab();

            focusManager.requestNodeFocus(home);

            expect(focusNode).toHaveBeenCalledWith("pin-node");
            expect(pinGive).toHaveBeenCalledTimes(1);
            expect(giveFocus).not.toHaveBeenCalled();
        });

        it("ignores a selection the pinned pane's tab reports for another of its panes: that tab is not showing", () => {
            const { home, pinGive } = pinnedPaneOfAnotherTab();
            pinned = { ...pinned!, nodeId: "another-node" };

            focusManager.requestNodeFocus(home);

            expect(focusNode).toHaveBeenCalledWith("node-1");
            expect(pinGive).not.toHaveBeenCalled();
            expect(giveFocus).toHaveBeenCalledTimes(1);
        });

        it("follows the showing tab when the person clicks one of its panes after working in the pinned pane", () => {
            const { pinGive } = pinnedPaneOfAnotherTab();
            workingInPinned = true;

            focusManager.requestNodeFocus(activeLayoutModel);

            expect(focusNode).toHaveBeenCalledWith("node-1");
            expect(giveFocus).toHaveBeenCalledTimes(1);
            expect(pinGive).not.toHaveBeenCalled();
        });

        it("ignores a selection reported by any other layout, as before", () => {
            pinnedPaneOfAnotherTab();
            focusManager.requestNodeFocus({ some: "background tab" });
            expect(focusNode).toHaveBeenCalledWith("node-1");
            expect(giveFocus).toHaveBeenCalledTimes(1);
        });

        it("falls back to the dummy-focus element when giveFocus() fails", () => {
            giveFocus.mockReturnValue(false);
            const dummy = { focus: vi.fn() };
            vi.mocked(document.getElementById).mockReturnValue(dummy as unknown as HTMLElement);

            focusManager.refocusNode();

            expect(document.getElementById).toHaveBeenCalledWith("block-1-dummy-focus");
            expect(dummy.focus).toHaveBeenCalledTimes(1);
        });

        it("does nothing when no node is focused", () => {
            focusedNode = null;
            focusManager.refocusNode();
            expect(giveFocus).not.toHaveBeenCalled();
        });

        it("never steals the caret from an open modal", () => {
            hasOpenModals.mockReturnValue(true);
            focusManager.refocusNode();
            expect(focusNode).not.toHaveBeenCalled();
            expect(giveFocus).not.toHaveBeenCalled();
        });

        // SPEC_PANE_CLICK_THROUGH_INPUT_FOCUS_2026_09_23.md: the click that
        // SELECTS a pane must not take the caret from the input it landed in.
        it("selects the node but keeps the caret when the user already put it in an input in that block", () => {
            caretInBlock = "block-1";
            const dummy = { focus: vi.fn() };
            vi.mocked(document.getElementById).mockReturnValue(dummy as unknown as HTMLElement);

            focusManager.refocusNode();

            expect(focusNode).toHaveBeenCalledWith("node-1");
            expect(giveFocus).not.toHaveBeenCalled();
            expect(dummy.focus).not.toHaveBeenCalled();
        });

        it("still moves the caret when it's in a DIFFERENT block (keyboard nav, #3519)", () => {
            caretInBlock = "block-2";
            focusManager.refocusNode();
            expect(giveFocus).toHaveBeenCalledTimes(1);
        });

        it("focuses the dummy fallback without scrolling", () => {
            giveFocus.mockReturnValue(false);
            const dummy = { focus: vi.fn() };
            vi.mocked(document.getElementById).mockReturnValue(dummy as unknown as HTMLElement);

            focusManager.refocusNode();

            expect(dummy.focus).toHaveBeenCalledWith({ preventScroll: true });
        });
    });

    describe("claimFocusOnMount", () => {
        it("calls giveFocus when the mounting block is the active tab's focused node", () => {
            const localGiveFocus = vi.fn(() => true);
            focusManager.claimFocusOnMount("block-1", localGiveFocus);
            expect(localGiveFocus).toHaveBeenCalledTimes(1);
        });

        it("does not take the keyboard from a menu open over the pane", () => {
            overlayOver = "block-1";
            focusManager.claimFocusOnMount("block-1", giveFocus);
            expect(giveFocus).not.toHaveBeenCalled();
        });

        it("does NOT call giveFocus for a block in a background tab or an unfocused pane", () => {
            // The mounting pane's own blockId doesn't match the ACTIVE tab's
            // focused node — e.g. a background-tab pane created via muxsh,
            // per SPEC_PANE_SELECT_AUTOFOCUS_2026_09_22.md §5 constraint 1.
            const localGiveFocus = vi.fn(() => true);
            focusManager.claimFocusOnMount("some-other-block", localGiveFocus);
            expect(localGiveFocus).not.toHaveBeenCalled();
        });

        it("does NOT call giveFocus while a modal is open, even for the focused block", () => {
            hasOpenModals.mockReturnValue(true);
            const localGiveFocus = vi.fn(() => true);
            focusManager.claimFocusOnMount("block-1", localGiveFocus);
            expect(localGiveFocus).not.toHaveBeenCalled();
        });

        it("does NOT call giveFocus when the user's caret is already in an input in that block", () => {
            caretInBlock = "block-1";
            const localGiveFocus = vi.fn(() => true);
            focusManager.claimFocusOnMount("block-1", localGiveFocus);
            expect(localGiveFocus).not.toHaveBeenCalled();
        });

        // A browser pane has no page until the host has created it: its view says no until then, and the
        // one request is the claim made when the page exists (the pane open path audit, finding 6).
        it("ends the frames still trying the pane once its claim took the focus", () => {
            let pageLive = false;
            giveFocus.mockImplementation(() => pageLive);
            focusManager.refocusNode();
            runFrames(2);
            expect(giveFocus).toHaveBeenCalledTimes(3);
            pageLive = true;
            focusManager.claimFocusOnMount("block-1", giveFocus);
            expect(giveFocus).toHaveBeenCalledTimes(4);
            runFrames(5);
            expect(giveFocus).toHaveBeenCalledTimes(4);
        });

        it("leaves the frames trying when the claim found nothing to focus yet", () => {
            giveFocus.mockImplementation(() => false);
            focusManager.refocusNode();
            focusManager.claimFocusOnMount("block-1", giveFocus);
            const before = giveFocus.mock.calls.length;
            runFrames(1);
            expect(giveFocus.mock.calls.length).toBe(before + 1);
        });
    });

    // A browser pane's page has the keyboard, so this document has no focus: an element that takes the caret
    // then fires no focus event, and block.tsx's handleChildFocus, which asks for the app's keyboard, never runs.
    describe("the caret given to a pane while a web page has the keyboard", () => {
        let n = 0;
        const report = (active: boolean, keys: InputOwnerReport["keys"]) => hostSays?.({ active, keys, block_id: keys === "pane" ? "page" : null, n: ++n });
        const field = (blockId: string) => {
            document.body.insertAdjacentHTML("beforeend", `<div data-blockid="${blockId}"><textarea></textarea></div>`);
            const el = document.querySelector<HTMLElement>(`[data-blockid="${blockId}"] textarea`)!;
            return () => {
                el.focus();
                return true;
            };
        };

        beforeEach(() => {
            if (hostSays == null) registerInputOwnerTracking();
            reclaimWindowFocus.mockClear();
            vi.spyOn(document, "hasFocus").mockReturnValue(false);
            report(true, "pane");
        });
        afterEach(() => report(false, null));

        it("a pane that mounts asks for the app's keyboard", () => {
            focusManager.claimFocusOnMount("block-1", field("block-1"));
            expect(reclaimWindowFocus).toHaveBeenCalledExactlyOnceWith("main");
        });

        it("a pane that is selected asks for the app's keyboard", () => {
            bcmForBlockId = { "block-1": { viewModel: { viewType: "term", giveFocus: field("block-1") } } };
            focusManager.requestNodeFocus();
            expect(reclaimWindowFocus).toHaveBeenCalledExactlyOnceWith("main");
        });

        it("a pane whose view is not there yet asks for it, for its hidden input", () => {
            document.body.innerHTML = `<div data-blockid="block-1"><input id="block-1-dummy-focus" /></div>`;
            vi.mocked(document.getElementById).mockRestore();
            giveFocus.mockReturnValue(false);
            focusManager.requestNodeFocus();
            expect(document.activeElement?.id).toBe("block-1-dummy-focus");
            expect(reclaimWindowFocus).toHaveBeenCalledExactlyOnceWith("main");
        });

        it("a browser pane, whose page the host was asked to give the keyboard, does not", () => {
            const caret = field("block-1");
            caret(); // The address bar, used before the page.
            bcmForBlockId = { "block-1": { viewModel: { viewType: "browser", giveFocus } } };
            focusManager.requestNodeFocus();
            focusManager.claimFocusOnMount("block-1", giveFocus);
            expect(giveFocus).toHaveBeenCalledTimes(2);
            expect(reclaimWindowFocus).not.toHaveBeenCalled();
        });

        it("a pane that says it took the caret and has it nowhere does not", () => {
            focusManager.claimFocusOnMount("block-1", giveFocus);
            expect(reclaimWindowFocus).not.toHaveBeenCalled();
        });

        it("nothing is asked while the person is in another window", () => {
            report(false, null);
            focusManager.claimFocusOnMount("block-1", field("block-1"));
            expect(reclaimWindowFocus).not.toHaveBeenCalled();
        });

        it("nothing is asked when this document has focus: the focus event does it", () => {
            vi.mocked(document.hasFocus).mockReturnValue(true);
            focusManager.claimFocusOnMount("block-1", field("block-1"));
            expect(reclaimWindowFocus).not.toHaveBeenCalled();
        });
    });

    // SPEC_FOCUS_FOLLOWS_SELECTION_2026_10_08.md R1: one reconciler behind
    // every "the selection changed without the user placing the caret" path.
    // ANALYSIS_WINDOW_TAB_SWITCH_PAINT_2026_09_30.md §5.3: a warm tab is shown
    // from the switch intent, before the backend commits it as the active tab.
    describe("focusShownTab", () => {
        it("puts the caret in the shown tab's own selected pane, not the committed tab's", () => {
            shownTabModels["tab-2"] = { focusedNode: () => ({ id: "n2", data: { blockId: "block-2" } }), focusNode: vi.fn() };
            bcmForBlockId = { "block-2": { viewModel: { giveFocus } } };
            focusManager.focusShownTab("tab-2");
            expect(giveFocus).toHaveBeenCalledTimes(1);
        });

        // The shown tab is not the committed one yet: `getLayoutModelForStaticTab`
        // still answers for the tab just left, so a retry that asked it would stop
        // on its first frame and leave the caret parked.
        it("keeps retrying against the shown tab's selection when its pane isn't focusable yet", () => {
            shownTabModels["tab-2"] = { focusedNode: () => ({ id: "n2", data: { blockId: "block-2" } }), focusNode: vi.fn() };
            bcmForBlockId = { "block-2": { viewModel: { giveFocus } } };
            giveFocus.mockReturnValueOnce(false).mockReturnValue(true);
            focusManager.focusShownTab("tab-2");
            expect(giveFocus).toHaveBeenCalledTimes(1);
            runFrames(1);
            expect(giveFocus).toHaveBeenCalledTimes(2);
        });

        it("does nothing for a tab with no layout model yet", () => {
            focusManager.focusShownTab("tab-unknown");
            expect(giveFocus).not.toHaveBeenCalled();
        });

        it("keeps a caret the user put outside the panes, and never runs in a background window", () => {
            shownTabModels["tab-2"] = { focusedNode: () => ({ id: "n2", data: { blockId: "block-2" } }), focusNode: vi.fn() };
            bcmForBlockId = { "block-2": { viewModel: { giveFocus } } };
            caretOutsidePanes = true;
            focusManager.focusShownTab("tab-2");
            caretOutsidePanes = false;
            vi.mocked(document.hasFocus).mockReturnValue(false);
            focusManager.focusShownTab("tab-2");
            expect(giveFocus).not.toHaveBeenCalled();
        });
    });

    // The old tab's pane gives the caret up in the swap's own task; the new one takes it after the frame.
    describe("focusShownTabSoon", () => {
        const timers = () => new Promise((resolve) => setTimeout(resolve, 0));
        const key = () => document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "a", bubbles: true }));

        function shownTab(tabId: string, blockId: string) {
            const take = vi.fn(() => true);
            shownTabModels[tabId] = { focusedNode: () => ({ id: `n-${tabId}`, data: { blockId } }), focusNode: vi.fn() };
            bcmForBlockId[blockId] = { viewModel: { giveFocus: take } };
            return take;
        }

        it("takes the caret once the frame is drawn", async () => {
            const take = shownTab("tab-2", "block-2");
            focusManager.focusShownTabSoon("tab-2");
            expect(take).not.toHaveBeenCalled();
            runFrames(1);
            await timers();
            expect(take).toHaveBeenCalledTimes(1);
        });

        it("takes it at once for a key typed before then, and only once", async () => {
            const take = shownTab("tab-2", "block-2");
            focusManager.focusShownTabSoon("tab-2");
            key();
            expect(take).toHaveBeenCalledTimes(1);
            key();
            runFrames(1);
            await timers();
            expect(take).toHaveBeenCalledTimes(1);
        });

        it("a later switch drops the earlier one, so a key goes to the tab on screen", async () => {
            const first = shownTab("tab-2", "block-2");
            const second = shownTab("tab-3", "block-3");
            focusManager.focusShownTabSoon("tab-2");
            focusManager.focusShownTabSoon("tab-3");
            key();
            runFrames(1);
            await timers();
            expect(first).not.toHaveBeenCalled();
            expect(second).toHaveBeenCalledTimes(1);
        });
    });

    describe("focusBlockAfterShown", () => {
        async function paintThenTimer(): Promise<void> {
            runFrames(1);
            await new Promise((resolve) => setTimeout(resolve, 0));
        }

        it("focuses after the frame callback, not inside it", async () => {
            const cancel = focusBlockAfterShown("block-1", () => true);
            expect(giveFocus).not.toHaveBeenCalled();
            runFrames(1);
            expect(giveFocus).not.toHaveBeenCalled();
            await new Promise((resolve) => setTimeout(resolve, 0));
            expect(giveFocus).toHaveBeenCalledTimes(1);
            cancel();
        });

        it("drops the focus if cancelled, the pane leaves, the window blurs, a caret is outside, or another focus ran", async () => {
            const cancel = focusBlockAfterShown("block-1", () => true);
            cancel();
            await paintThenTimer();
            expect(giveFocus).not.toHaveBeenCalled();

            focusBlockAfterShown("block-1", () => false);
            await paintThenTimer();
            expect(giveFocus).not.toHaveBeenCalled();

            focusBlockAfterShown("block-1", () => true);
            vi.mocked(document.hasFocus).mockReturnValue(false);
            await paintThenTimer();
            vi.mocked(document.hasFocus).mockReturnValue(true);
            expect(giveFocus).not.toHaveBeenCalled();

            caretOutsidePanes = true;
            focusBlockAfterShown("block-1", () => true);
            await paintThenTimer();
            caretOutsidePanes = false;
            expect(giveFocus).not.toHaveBeenCalled();

            focusBlockAfterShown("block-1", () => true);
            focusManager.refocusNode();
            giveFocus.mockClear();
            await paintThenTimer();
            expect(giveFocus).not.toHaveBeenCalled();
        });
    });

    describe("ensureSelectionFocused", () => {
        it("puts the caret in the active tab's selected pane", () => {
            focusManager.ensureSelectionFocused("selection", activeLayoutModel);
            expect(giveFocus).toHaveBeenCalledTimes(1);
        });

        it("ignores a selection change in a background tab's layout", () => {
            focusManager.ensureSelectionFocused("selection", { other: true });
            expect(giveFocus).not.toHaveBeenCalled();
        });

        it("leaves the caret where the user put it outside the panes (tab rename, a search box)", () => {
            caretOutsidePanes = true;
            focusManager.ensureSelectionFocused("selection", activeLayoutModel);
            expect(giveFocus).not.toHaveBeenCalled();
        });

        it("never runs under an open modal", () => {
            hasOpenModals.mockReturnValue(true);
            focusManager.ensureSelectionFocused("selection");
            expect(giveFocus).not.toHaveBeenCalled();
        });

        it("leaves the keyboard with a menu or popover open over the selected pane", () => {
            overlayOver = "block-1";
            focusManager.ensureSelectionFocused("window-focus");
            expect(giveFocus).not.toHaveBeenCalled();
            overlayOver = null;
            focusManager.ensureSelectionFocused("window-focus");
            expect(giveFocus).toHaveBeenCalledTimes(1);
        });

        // The window is in the background (`exit`, then the user switched
        // apps): a browser pane's giveFocus() would take native focus.
        it("never runs while the window doesn't have focus", () => {
            vi.mocked(document.hasFocus).mockReturnValue(false);
            focusManager.ensureSelectionFocused("selection");
            expect(giveFocus).not.toHaveBeenCalled();
        });

        it("stops retrying when the window loses focus", () => {
            giveFocus.mockReturnValue(false);
            focusManager.ensureSelectionFocused("selection");
            vi.mocked(document.hasFocus).mockReturnValue(false);
            runFrames(3);
            expect(giveFocus).toHaveBeenCalledTimes(1);
        });

        // A declarative <Modal> (the pane-close confirmation) is only on the
        // modal stack, not in modalsModel.
        it("never runs under a modal-stack modal covering the pane", () => {
            document.body.innerHTML = `<div data-blockid="block-1"></div>`;
            pushModal({ id: "confirm", scope: "window", lockEl: document.body, close: () => {} });
            try {
                focusManager.ensureSelectionFocused("selection");
                expect(giveFocus).not.toHaveBeenCalled();
            } finally {
                removeModal("confirm");
            }
        });

        it("still runs when the only modal is a pane modal in another pane", () => {
            document.body.innerHTML = `<div data-blockid="block-1"></div><div data-blockid="block-2"><div id="lock"></div></div>`;
            pushModal({ id: "pane", scope: "pane", lockEl: document.getElementById("lock")!, close: () => {} });
            try {
                focusManager.ensureSelectionFocused("selection");
                expect(giveFocus).toHaveBeenCalledTimes(1);
            } finally {
                removeModal("pane");
            }
        });

        it("stops retrying once a modal opens over the pane", () => {
            giveFocus.mockReturnValue(false);
            document.body.innerHTML = `<div data-blockid="block-1"></div>`;
            focusManager.ensureSelectionFocused("selection");
            pushModal({ id: "confirm", scope: "window", lockEl: document.body, close: () => {} });
            try {
                runFrames(3);
                expect(giveFocus).toHaveBeenCalledTimes(1);
            } finally {
                removeModal("confirm");
            }
        });

        it("falls back to the pane's data-pane-focus input when its view has no giveFocus", () => {
            bcmForBlockId = { "block-1": { viewModel: {} } };
            document.body.innerHTML = `<div data-blockid="block-1"><input id="filter" data-pane-focus /></div>`;
            const input = document.body.querySelector<HTMLInputElement>("#filter")!;
            // jsdom has no layout, so nothing is "visible" without this.
            input.checkVisibility = () => true;

            focusManager.ensureSelectionFocused("selection");

            expect(document.activeElement).toBe(input);
        });

        it("gives the pane's focus to a place a link just opened in it, not to its data-pane-focus filter (#48887)", () => {
            bcmForBlockId = { "block-1": { viewModel: {} } };
            document.body.innerHTML = `<div data-blockid="block-1"><input id="filter" data-pane-focus /><div id="row">entry</div></div>`;
            const input = document.body.querySelector<HTMLInputElement>("#filter")!;
            input.checkVisibility = () => true;
            const row = document.getElementById("row")!;
            holdPaneFocus(row);

            focusManager.ensureSelectionFocused("selection");

            expect(document.activeElement).toBe(row);
            document.dispatchEvent(new KeyboardEvent("keydown"));
        });

        it("selects what the data-pane-focus input still holds, so typing replaces it", () => {
            bcmForBlockId = { "block-1": { viewModel: {} } };
            document.body.innerHTML = `<div data-blockid="block-1"><input id="filter" data-pane-focus value="old query" /></div>`;
            const input = document.body.querySelector<HTMLInputElement>("#filter")!;
            input.checkVisibility = () => true;

            focusManager.ensureSelectionFocused("selection");

            expect([input.selectionStart, input.selectionEnd]).toEqual([0, "old query".length]);
        });

        it("skips a disabled or hidden data-pane-focus input", () => {
            bcmForBlockId = { "block-1": { viewModel: {} } };
            document.body.innerHTML = `<div data-blockid="block-1"><input id="a" data-pane-focus disabled /><input id="b" data-pane-focus /><input id="c" data-pane-focus /></div>`;
            const [a, b, c] = ["a", "b", "c"].map((id) => document.getElementById(id) as HTMLInputElement);
            a.checkVisibility = () => true;
            b.checkVisibility = () => false;
            c.checkVisibility = () => true;

            focusManager.ensureSelectionFocused("selection");

            expect(document.activeElement).toBe(c);
        });

        it("retries a view that is still mounting until it takes the caret", () => {
            giveFocus.mockReturnValueOnce(false).mockReturnValueOnce(false).mockReturnValue(true);
            focusManager.ensureSelectionFocused("selection");
            expect(giveFocus).toHaveBeenCalledTimes(1);
            runFrames(2);
            expect(giveFocus).toHaveBeenCalledTimes(3);
            runFrames(5);
            expect(giveFocus).toHaveBeenCalledTimes(3);
        });

        it("gives up after FOCUS_RETRY_FRAMES", () => {
            giveFocus.mockReturnValue(false);
            focusManager.ensureSelectionFocused("selection");
            runFrames(FOCUS_RETRY_FRAMES + 10);
            expect(giveFocus).toHaveBeenCalledTimes(1 + FOCUS_RETRY_FRAMES);
        });

        it("stops retrying once the selection moves on", () => {
            giveFocus.mockReturnValue(false);
            focusManager.ensureSelectionFocused("selection");
            focusedNode = { id: "node-2", data: { blockId: "block-2" } };
            runFrames(3);
            expect(giveFocus).toHaveBeenCalledTimes(1);
        });

        // Cmd+, from a terminal: Settings is selected but not mounted yet, and
        // the caret is still in the terminal the selection left.
        it("keeps retrying while the caret is still in the pane the selection left", () => {
            giveFocus.mockReturnValueOnce(false).mockReturnValueOnce(false).mockReturnValue(true);
            document.body.innerHTML = `<div data-blockid="term"><textarea id="xterm"></textarea></div><div data-blockid="block-1"></div>`;
            (document.getElementById("xterm") as HTMLTextAreaElement).focus();
            focusManager.ensureSelectionFocused("selection");
            runFrames(2);
            expect(giveFocus).toHaveBeenCalledTimes(3);
        });

        // The AgentMux logo menu opened Settings: the caret is on its button.
        it("keeps retrying while the caret is on a window-chrome button", () => {
            giveFocus.mockReturnValueOnce(false).mockReturnValueOnce(false).mockReturnValue(true);
            document.body.innerHTML = `<button id="menu">≡</button><div data-blockid="block-1"></div>`;
            (document.getElementById("menu") as HTMLButtonElement).focus();
            focusManager.ensureSelectionFocused("selection");
            runFrames(2);
            expect(giveFocus).toHaveBeenCalledTimes(3);
        });

        it("stops retrying once the user puts the caret somewhere", () => {
            giveFocus.mockReturnValue(false);
            focusManager.ensureSelectionFocused("selection");
            caretOutsidePanes = true; // a text field outside the panes
            document.body.innerHTML = `<input id="elsewhere" />`;
            document.body.querySelector<HTMLInputElement>("#elsewhere")!.focus();
            runFrames(3);
            expect(giveFocus).toHaveBeenCalledTimes(1);
        });
    });

    // R2: the safety net, and a window tab becoming active.
    describe("installFocusFollowsSelection", () => {
        beforeEach(() => {
            resetFocusEchoGuard();
            installFocusFollowsSelection();
            vi.spyOn(console, "info").mockImplementation(() => {});
        });

        it("gives the selection the caret when a menu over a browser pane is released", () => {
            overlayOver = "block-1";
            focusManager.ensureSelectionFocused("window-focus");
            expect(giveFocus).not.toHaveBeenCalled();
            overlayOver = null;
            overlayReleased?.();
            expect(giveFocus).toHaveBeenCalledTimes(1);
        });

        it("leaves a caret a closing overlay put back on its opener", () => {
            document.body.innerHTML = `<button id="opener"></button>`;
            document.body.querySelector<HTMLButtonElement>("#opener")!.focus();
            overlayReleased?.();
            expect(giveFocus).not.toHaveBeenCalled();
        });

        it("a pending focus retry does not take the keyboard from a menu opened meanwhile", () => {
            frames = [];
            // Nothing to type into yet: the retry loop starts.
            bcmForBlockId = { "block-1": { viewModel: { giveFocus: vi.fn(() => false) } } };
            focusManager.ensureSelectionFocused("selection");
            overlayOver = "block-1";
            const takes = vi.fn(() => true);
            bcmForBlockId = { "block-1": { viewModel: { giveFocus: takes } } };
            runFrames(2);
            expect(takes).not.toHaveBeenCalled();
        });

        /** A pane whose view takes the keyboard with a textarea, inside `wrap` (its window tab). */
        function paneWithTextarea(wrap: (pane: string) => string) {
            document.body.innerHTML = wrap(`<div data-blockid="block-1"><textarea id="t"></textarea></div>`);
            const t = document.getElementById("t") as HTMLTextAreaElement;
            const take = vi.fn(() => {
                t.focus();
                return true;
            });
            bcmForBlockId = { "block-1": { viewModel: { giveFocus: take } } };
            return { t, take };
        }

        // #52121: the net asked for a pane of a hidden window tab, the tab's guard took the caret back, and that
        // blur asked the net again, more times every frame until the window stopped answering.
        it("asks for no caret in a pane of a window tab that is not shown", () => {
            const { t, take } = paneWithTextarea((pane) => `<div id="tab" data-window-tab-hidden="">${pane}</div>`);
            document.getElementById("tab")!.addEventListener("focusin", keepFocusOutOfHiddenTab);

            focusManager.ensureSelectionFocused("orphan");
            runFrames(10);

            expect(take).not.toHaveBeenCalled();
            expect(document.activeElement).not.toBe(t);
        });

        it("still gives the caret to a pane drawn outside the hidden tab that also holds it", () => {
            const { t } = paneWithTextarea((pane) => `${pane}<div data-window-tab-hidden=""><div data-blockid="block-1"></div></div>`);
            focusManager.ensureSelectionFocused("selection");
            expect(document.activeElement).toBe(t);
        });

        it("stops returning a caret that is taken away as fast as it is given, and starts again later", () => {
            const now = vi.spyOn(performance, "now");
            vi.spyOn(console, "warn").mockImplementation(() => {});
            try {
                let at = 5_000_000;
                now.mockImplementation(() => at);
                const { t, take } = paneWithTextarea((pane) => pane);
                t.addEventListener("focus", () => t.blur());

                t.focus();
                runFrames(100);
                expect(take.mock.calls.length).toBe(ORPHAN_RETURNS_MAX);

                at += 2_000;
                t.focus();
                runFrames(1);
                expect(take.mock.calls.length).toBe(ORPHAN_RETURNS_MAX + 1);
            } finally {
                now.mockRestore();
            }
        });

        it("returns a caret that fell from a pane to <body> to the selection", () => {
            document.body.innerHTML = `<div data-blockid="block-9"><textarea id="t"></textarea></div>`;
            const t = document.body.querySelector<HTMLTextAreaElement>("#t")!;
            t.focus();
            // A pane closing: Chromium fires focusout as the element goes,
            // and the caret lands on <body>.
            t.blur();
            runFrames(1);
            expect(giveFocus).toHaveBeenCalledTimes(1);
        });

        // A press on agent output blurs the composer to <body>; refocusing it
        // would collapse the selection the user is dragging.
        it("leaves it alone when the user pressed inside the pane", () => {
            document.body.innerHTML = `<div data-blockid="block-9"><p id="out">text</p><textarea id="t"></textarea></div>`;
            const t = document.body.querySelector<HTMLTextAreaElement>("#t")!;
            t.focus();
            document.getElementById("out")?.dispatchEvent(new Event("pointerdown", { bubbles: true }));
            t.blur();
            runFrames(1);
            expect(giveFocus).not.toHaveBeenCalled();
        });

        it("gives the selection the caret when the window comes back with it on <body>", () => {
            vi.useFakeTimers({ toFake: ["setTimeout"] });
            try {
                (document.activeElement as HTMLElement | null)?.blur();
                window.dispatchEvent(new Event("focus"));
                expect(giveFocus).not.toHaveBeenCalled();
                vi.advanceTimersByTime(WINDOW_FOCUS_SETTLE_MS);
                expect(giveFocus).toHaveBeenCalledTimes(1);
            } finally {
                vi.useRealTimers();
            }
        });

        // #50176, #50179: asking a browser pane for the keyboard bounced focus off the pane, the window's own
        // `focus` followed, and the net asked again, about ten times a second.
        it("does not ask again for the window focus that its own request caused", () => {
            vi.useFakeTimers({ toFake: ["setTimeout"] });
            const now = vi.spyOn(performance, "now");
            try {
                let t = 1_000_000;
                now.mockImplementation(() => t);
                (document.activeElement as HTMLElement | null)?.blur();
                window.dispatchEvent(new Event("focus"));
                vi.advanceTimersByTime(WINDOW_FOCUS_SETTLE_MS);
                expect(giveFocus).toHaveBeenCalledTimes(1);
                // The echo: the pane gave focus back, the window got `focus` again, a moment later.
                for (let i = 0; i < 5; i++) {
                    t += WINDOW_FOCUS_SETTLE_MS + 20;
                    window.dispatchEvent(new Event("focus"));
                    vi.advanceTimersByTime(WINDOW_FOCUS_SETTLE_MS);
                }
                expect(giveFocus).toHaveBeenCalledTimes(1);
                // The person leaving and coming back later is a real return.
                t += WINDOW_FOCUS_ECHO_MS + 1;
                window.dispatchEvent(new Event("focus"));
                vi.advanceTimersByTime(WINDOW_FOCUS_SETTLE_MS);
                expect(giveFocus).toHaveBeenCalledTimes(2);
            } finally {
                now.mockRestore();
                vi.useRealTimers();
            }
        });

        it("does not drop a real return because an earlier window focus asked for nothing", () => {
            vi.useFakeTimers({ toFake: ["setTimeout"] });
            try {
                // First return: a menu covers the pane, so the net asks for nothing.
                overlayOver = "block-1";
                (document.activeElement as HTMLElement | null)?.blur();
                window.dispatchEvent(new Event("focus"));
                vi.advanceTimersByTime(WINDOW_FOCUS_SETTLE_MS);
                expect(giveFocus).not.toHaveBeenCalled();
                // Right after, the menu is gone and the person comes back: this one must ask.
                overlayOver = null;
                window.dispatchEvent(new Event("focus"));
                vi.advanceTimersByTime(WINDOW_FOCUS_SETTLE_MS);
                expect(giveFocus).toHaveBeenCalledTimes(1);
            } finally {
                vi.useRealTimers();
            }
        });

        it("leaves a caret the user placed alone when the window comes back", () => {
            vi.useFakeTimers({ toFake: ["setTimeout"] });
            try {
                document.body.innerHTML = `<input id="x" />`;
                document.body.querySelector<HTMLInputElement>("#x")!.focus();
                window.dispatchEvent(new Event("focus"));
                vi.advanceTimersByTime(WINDOW_FOCUS_SETTLE_MS);
                expect(giveFocus).not.toHaveBeenCalled();
            } finally {
                vi.useRealTimers();
            }
        });

        // macOS: a click in the app while a browser pane holds the keyboard
        // hands it back to the window, whose focus event lands before the
        // click. The selection (still the browser pane) must not take it.
        it("leaves it to the click that brought the window back", () => {
            vi.useFakeTimers({ toFake: ["setTimeout"] });
            try {
                document.body.innerHTML = `<div data-blockid="block-2"><p id="row">x</p></div>`;
                (document.activeElement as HTMLElement | null)?.blur();
                window.dispatchEvent(new Event("focus"));
                vi.advanceTimersByTime(5);
                document.getElementById("row")?.dispatchEvent(new Event("pointerdown", { bubbles: true }));
                vi.advanceTimersByTime(WINDOW_FOCUS_SETTLE_MS);
                expect(giveFocus).not.toHaveBeenCalled();
            } finally {
                vi.useRealTimers();
            }
        });

        it("leaves it alone when the press that moved it was outside the panes", () => {
            document.body.innerHTML = `<div id="chrome"></div><div data-blockid="block-9"><textarea id="t"></textarea></div>`;
            const t = document.body.querySelector<HTMLTextAreaElement>("#t")!;
            t.focus();
            document.getElementById("chrome")?.dispatchEvent(new Event("pointerdown", { bubbles: true }));
            t.blur();
            runFrames(1);
            expect(giveFocus).not.toHaveBeenCalled();
        });

        it("leaves it alone when the whole window lost focus", () => {
            vi.mocked(document.hasFocus).mockReturnValue(false);
            document.body.innerHTML = `<div data-blockid="block-9"><textarea id="t"></textarea></div>`;
            const t = document.body.querySelector<HTMLTextAreaElement>("#t")!;
            t.focus();
            t.blur();
            runFrames(1);
            expect(giveFocus).not.toHaveBeenCalled();
        });

        it("ignores focus leaving something outside the panes", () => {
            document.body.innerHTML = `<input id="rename" />`;
            const r = document.body.querySelector<HTMLInputElement>("#rename")!;
            r.focus();
            r.blur();
            runFrames(1);
            expect(giveFocus).not.toHaveBeenCalled();
        });

        // A view under a hidden reveal gate says it took focus but can't
        // (#4479); when the gate lifts, try again.
        it("focuses the selection when a window tab's reveal gate lifts with the caret on <body>", () => {
            setTabSwitching(true);
            runFrames(1);
            expect(giveFocus).not.toHaveBeenCalled();
            setTabSwitching(false);
            runFrames(1);
            expect(giveFocus).toHaveBeenCalledTimes(1);
        });

        it("focuses the selection when a pane's reveal gate lifts", () => {
            setGatingNodeIds(new Set(["node-1"]));
            runFrames(1);
            expect(giveFocus).not.toHaveBeenCalled();
            setGatingNodeIds(new Set<string>());
            runFrames(1);
            expect(giveFocus).toHaveBeenCalledTimes(1);
        });

        it("leaves a caret the user placed alone when a gate lifts", () => {
            document.body.innerHTML = `<input id="x" />`;
            document.body.querySelector<HTMLInputElement>("#x")!.focus();
            setTabSwitching(true);
            setTabSwitching(false);
            runFrames(1);
            expect(giveFocus).not.toHaveBeenCalled();
        });

        it("focuses the newly active window tab's selected pane", () => {
            setActiveTabId("tab-2");
            expect(giveFocus).not.toHaveBeenCalled();
            runFrames(1);
            expect(giveFocus).toHaveBeenCalledTimes(1);
        });
    });

    // A press on a tab of an unselected pane selects the pane; focusing its
    // input mid-press would stop the browser from starting the tab's drag.
    describe("a press on a draggable tab", () => {
        const press = (target: Element, type = "pointerdown", init: PointerEventInit = {}) =>
            target.dispatchEvent(new PointerEvent(type, { bubbles: true, button: 0, ...init }));
        let tab: HTMLElement;
        beforeEach(() => {
            document.body.innerHTML = `<div draggable="true" class="pane-tab"><span>a.png</span></div><div id="plain">text</div>`;
            tab = document.querySelector<HTMLElement>(".pane-tab span")!;
        });

        it("focuses the pane when the press ends, not during it", () => {
            press(tab);
            focusManager.requestNodeFocus();
            expect(giveFocus).not.toHaveBeenCalled();
            press(tab, "pointerup");
            expect(giveFocus).toHaveBeenCalledTimes(1);
        });

        it("after a drag: at dragend, or at the next move when the dragged tab went away", () => {
            press(tab);
            focusManager.requestNodeFocus();
            document.dispatchEvent(new Event("dragstart"));
            press(tab, "pointercancel");
            expect(giveFocus).not.toHaveBeenCalled();
            document.dispatchEvent(new Event("dragend"));
            expect(giveFocus).toHaveBeenCalledTimes(1);

            press(tab);
            focusManager.requestNodeFocus();
            press(document.body, "pointermove", { buttons: 0 });
            expect(giveFocus).toHaveBeenCalledTimes(2);
        });

        it("not if another pane was selected by then; a press elsewhere focuses at once", () => {
            press(tab);
            focusManager.requestNodeFocus();
            focusedNode = { id: "node-2", data: { blockId: "block-2" } };
            press(tab, "pointerup");
            expect(giveFocus).not.toHaveBeenCalled();

            focusedNode = { id: "node-1", data: { blockId: "block-1" } };
            press(document.querySelector("#plain")!);
            focusManager.requestNodeFocus();
            expect(giveFocus).toHaveBeenCalledTimes(1);
        });
    });
});
