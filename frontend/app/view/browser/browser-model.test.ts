// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Tests the lifecycle-gating half of BrowserViewModel — the `closed` flag
// that gets flipped in `dispose()` and gates navigate/goBack/goForward/
// reload/giveFocus. This is the frontend half of the orphan-prevention
// fix in SPEC_BROWSER_PANE_LIFECYCLE_TESTS.md §4.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// Mock every platform-layer module the model touches BEFORE import.
// The model's own block goes through the host context (Pane Tab contract
// Phase 2c): URL persistence is asserted on its setMeta.
const ctxSetMeta = vi.fn((_patch: Record<string, unknown>) => Promise.resolve());
function fakeCtx() {
    return {
        blockId: "test-block-id",
        meta: () => ({}),
        setMeta: ctxSetMeta,
        isFocused: () => false,
        visibility: () => "active" as const,
    };
}

// vi.mock is hoisted, so the mocks are in place when browser-model imports them.
vi.mock("@/app/platform/ipc", () => ({
    invokeCommand: vi.fn(() => Promise.resolve()),
    // Pane subscribes to `browser-pane-nav-state` and `browser-pane-clicked`
    // in the constructor; both are stubbed here so test VMs don't spawn real
    // listeners. The returned promise resolves with a no-op unsubscribe.
    listenEvent: vi.fn(() => Promise.resolve(() => {})),
}));

vi.mock("@/app/store/global", () => ({
    refocusNode: vi.fn(),
}));
const devMode = vi.hoisted(() => ({ on: true }));
vi.mock("@/app/store/dev-mode", () => ({ devModeOn: () => devMode.on }));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        SetMetaCommand: vi.fn(() => Promise.resolve()),
    },
}));

vi.mock("@/app/store/rpc-util", () => ({
    TabRpcClient: {},
}));

vi.mock("@/app/store/mos", () => ({
    makeORef: (type: string, id: string) => `${type}:${id}`,
    getMuxObjectAtom: () => () => ({ meta: {} }),
    // global.ts evaluates a `tabAtom` createMemo at module-init that calls
    // MOS.getObjectValue; without this stub the import chain crashes during
    // test setup before any BrowserViewModel test can run.
    getObjectValue: () => ({}),
}));

// The window tab on screen, for a pane whose page asks to be closed.
const layout = vi.hoisted(() => ({
    model: {
        getNodeByBlockId: vi.fn((_blockId: string): { id: string; data: { stack: string[] } } | undefined => undefined),
        closeNode: vi.fn((_nodeId: string) => Promise.resolve()),
    } as
        | {
              getNodeByBlockId: (blockId: string) => { id: string; data: { stack: string[] } } | undefined;
              closeNode: (nodeId: string) => Promise<void>;
          }
        | undefined,
    closeBlockInStack: vi.fn((_model: unknown, _nodeId: string, _blockId: string) => Promise.resolve()),
    // Window tabs other than the one on screen, by tab id.
    otherTabs: {} as Record<string, unknown>,
}));
vi.mock("@/layout/lib/layoutModelHooks", () => ({
    getLayoutModelForStaticTab: () => layout.model,
    getLayoutModelForTabById: (tabId: string) => layout.otherTabs[tabId],
}));
vi.mock("@/app/util/reveal-block", () => ({
    findTabHolding: (blockId: string) =>
        Promise.resolve(
            Object.entries(layout.otherTabs).find(([, m]) => (m as { getNodeByBlockId(b: string): unknown }).getNodeByBlockId(blockId))?.[0] ?? null,
        ),
}));
vi.mock("@/layout/lib/layoutStack", () => ({
    closeBlockInStack: layout.closeBlockInStack,
    effectiveStack: (data: { stack: string[] }) => data.stack,
}));

import { invokeCommand, listenEvent } from "@/app/platform/ipc";
import { RpcApi } from "@/app/store/rpc-api";
import { setFullConfigAtom } from "@/store/config-signals";
import { BrowserViewModel, closePaneOrTab } from "./browser-model";
import { installCefWireHost } from "../../../test/cef-wire-host";

installCefWireHost();

/** Retrieves the handler the model registered for a given event name via
 *  `listenEvent(name, handler)`, so tests can invoke it directly with a
 *  synthetic payload instead of needing a real IPC round-trip. */
function capturedHandler(eventName: string): (payload: any) => void {
    const call = vi
        .mocked(listenEvent)
        .mock.calls.find(([name]) => name === eventName);
    if (!call) throw new Error(`no listenEvent registration found for "${eventName}"`);
    return call[1] as (payload: any) => void;
}

function makeVM() {
    // BlockNodeModel is used only by blockAtom construction — a minimal
    // placeholder is enough for the gating tests.
    const vm = new BrowserViewModel(fakeCtx());
    // The constructor calls `navigate(DEFAULT_BROWSER_URL)` and registers
    // two `listenEvent` subscriptions. Tests below assert call counts on
    // operations performed AFTER construction, so clear the mock history
    // here to keep the assertions readable.
    vi.clearAllMocks();
    return vm;
}

/** Same as `makeVM()`, but captures the nav-state handler BEFORE clearing
 *  mock history (`makeVM`'s clear would wipe `listenEvent`'s recorded
 *  calls, taking the handler reference with it). */
function makeVMWithNavStateHandler() {
    const vm = new BrowserViewModel(fakeCtx());
    const navStateHandler = capturedHandler("browser-pane-nav-state");
    vi.clearAllMocks();
    return { vm, navStateHandler };
}

describe("BrowserViewModel downloads", () => {
    it("turns its running downloads to interrupted when its page closes", () => {
        const vm = new BrowserViewModel(fakeCtx());
        const handler = capturedHandler("pane-download-update");
        handler({
            block_id: "test-block-id",
            download_id: 7,
            name: "report.pdf",
            state: "running",
            received: 1,
            total: 10,
        });
        expect(vm.downloadsAtom().map((r) => r.state)).toEqual(["running"]);
        vm.setPageLive(false);
        expect(vm.downloadsAtom().map((r) => r.state)).toEqual(["interrupted"]);
    });
});

describe("BrowserViewModel lifecycle gating", () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });

    it("is not closed after construction", () => {
        const vm = makeVM();
        expect(vm.closed).toBe(false);
    });

    it("dispose() flips closed to true", () => {
        const vm = makeVM();
        vm.dispose();
        expect(vm.closed).toBe(true);
    });

    it("navigate() is a no-op after dispose", () => {
        const vm = makeVM();
        // Capture the pre-dispose URL (the ctor auto-navigates to
        // DEFAULT_BROWSER_URL); a post-dispose navigate must not change it.
        const urlBefore = vm.urlAtom();
        vm.dispose();
        vm.navigate("https://example.com");
        expect(ctxSetMeta).not.toHaveBeenCalled();
        expect(vm.urlAtom()).toBe(urlBefore);
    });

    it("navigate() works before dispose", () => {
        const vm = makeVM();
        vm.navigate("https://example.com");
        expect(ctxSetMeta).toHaveBeenCalledOnce();
        expect(vm.urlAtom()).toBe("https://example.com");
    });

    it("giveFocus() returns false after dispose, issues no IPC", () => {
        const vm = makeVM();
        vm.dispose();
        const result = vm.giveFocus();
        expect(result).toBe(false);
        expect(invokeCommand).not.toHaveBeenCalled();
    });

    // Selecting a browser pane by keyboard while the caret sits in ANOTHER
    // pane's text box used to leave keystrokes there: the view-local
    // `isMainInput` check treated any focused input anywhere as "the user is
    // in this pane's URL bar". The shared guard (userCaretInBlock, in
    // giveBlockFocus) now decides that, scoped to this block, before
    // giveFocus is ever called (SPEC_PANE_CLICK_THROUGH_INPUT_FOCUS §4.3).
    // One request per open, when the page exists: before that the host has no pane to give the keyboard
    // to, and the layout insert, the block and the stand-in each used to ask anyway (audit finding 6).
    it("giveFocus() asks the host for nothing until the page exists, and nothing again once it is closed", () => {
        const vm = makeVM();
        vi.mocked(invokeCommand).mockClear();
        expect(vm.giveFocus()).toBe(false);
        expect(invokeCommand).not.toHaveBeenCalledWith("input_select", expect.anything());
        vm.setPageLive(true);
        expect(vm.giveFocus()).toBe(true);
        expect(invokeCommand).toHaveBeenCalledTimes(1);
        vm.setPageLive(false);
        expect(vm.giveFocus()).toBe(false);
        expect(invokeCommand).toHaveBeenCalledTimes(1);
    });

    it("giveFocus() hands keyboard focus to the pane even with an input focused elsewhere", () => {
        const vm = makeVM();
        vm.setPageLive(true);
        const other = document.createElement("input");
        document.body.appendChild(other);
        other.focus();
        vi.mocked(invokeCommand).mockClear();

        expect(vm.giveFocus()).toBe(true);

        // One numbered selection of this pane, not of the app.
        expect(invokeCommand).toHaveBeenCalledWith("input_select", expect.objectContaining({ block_id: vm.blockId }));
        expect(invokeCommand).not.toHaveBeenCalledWith(
            "input_select",
            expect.not.objectContaining({ block_id: expect.anything() })
        );
        other.remove();
    });

    it("goBack() is a no-op after dispose", () => {
        const vm = makeVM();
        // Populate history so goBack would have something to do pre-dispose
        vm.navigate("https://a.com");
        vm.navigate("https://b.com");
        vi.clearAllMocks();

        vm.dispose();
        vm.goBack();
        expect(ctxSetMeta).not.toHaveBeenCalled();
    });

    it("goForward() is a no-op after dispose", () => {
        const vm = makeVM();
        vm.navigate("https://a.com");
        vm.navigate("https://b.com");
        vm.goBack();
        vi.clearAllMocks();

        vm.dispose();
        vm.goForward();
        expect(ctxSetMeta).not.toHaveBeenCalled();
    });

    it("reload() is a no-op after dispose", () => {
        const vm = makeVM();
        vm.navigate("https://a.com");

        vm.dispose();
        vm.reload();
        // reload() would normally clear urlAtom() to "" then restore via rAF.
        // Gated out — urlAtom stays at "https://a.com" synchronously.
        expect(vm.urlAtom()).toBe("https://a.com");
        // Confirm no rAF-scheduled work sneaks through either.
        return new Promise<void>((resolve) => {
            requestAnimationFrame(() => {
                expect(vm.urlAtom()).toBe("https://a.com");
                resolve();
            });
        });
    });

    it("history is not mutated by navigate-after-dispose", () => {
        const vm = makeVM();
        vm.navigate("https://a.com");
        vm.dispose();
        vm.navigate("https://b.com");

        // urlAtom must still reflect the last pre-dispose navigate.
        expect(vm.urlAtom()).toBe("https://a.com");
        expect(vm.canGoBackAtom()).toBe(false);
    });

    it("dispose is idempotent", () => {
        const vm = makeVM();
        vm.dispose();
        vm.dispose();
        expect(vm.closed).toBe(true);
    });
});

// SPEC_BROWSER_PANE_LOADING_BRAIN_INDICATOR_2026_07_11.md §4.2: the
// browser-pane-nav-state listener used to unconditionally dispatch
// LoadFinished on every event (including ones fired at navigation START,
// not just completion), so `loadingAtom` cleared within the same tick
// Navigate() set it. These tests pin the fixed behavior — is_loading now
// drives an accurate TabLoadingChanged dispatch.
describe("BrowserViewModel nav-state loading wiring", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        // Layer 3 (SPEC_BROWSER_PANE_LOADING_INDICATOR_FLICKER_2026_08_17.md)
        // holds a loading:false dispatch briefly so a rapid true→false→true
        // flip collapses into one visible transition — tests that assert on
        // a `false` outcome need to advance past that hold.
        vi.useFakeTimers();
    });

    afterEach(() => {
        vi.useRealTimers();
    });

    it("loadingAtom starts true after construction (the ctor's initial navigate())", () => {
        const { vm } = makeVMWithNavStateHandler();
        expect(vm.loadingAtom()).toBe(true);
    });

    it("an on_loading_state_change event with is_loading:true does NOT clear loadingAtom (the exact prior bug)", () => {
        const { vm, navStateHandler } = makeVMWithNavStateHandler();
        navStateHandler({
            block_id: "test-block-id",
            url: "https://example.com",
            is_loading: true,
            can_go_back: false,
            can_go_forward: false,
        });
        expect(vm.loadingAtom()).toBe(true);
    });

    it("an on_loading_state_change event with is_loading:false clears loadingAtom after the debounce hold", () => {
        const { vm, navStateHandler } = makeVMWithNavStateHandler();
        navStateHandler({
            block_id: "test-block-id",
            url: "https://example.com",
            is_loading: false,
            can_go_back: true,
            can_go_forward: false,
        });
        // canGoBackAtom flows through the separate, non-debounced
        // HistoryUpdated dispatch — updates immediately regardless of the
        // loading hold.
        expect(vm.canGoBackAtom()).toBe(true);
        // loadingAtom is held briefly (layer 3) before it clears.
        expect(vm.loadingAtom()).toBe(true);
        vi.advanceTimersByTime(250);
        expect(vm.loadingAtom()).toBe(false);
    });

    it("a true arriving within the debounce window cancels the pending false — no flicker", () => {
        const { vm, navStateHandler } = makeVMWithNavStateHandler();
        navStateHandler({
            block_id: "test-block-id",
            url: "https://example.com",
            is_loading: false,
            can_go_back: false,
            can_go_forward: false,
        });
        expect(vm.loadingAtom()).toBe(true); // still held
        vi.advanceTimersByTime(50); // well within the hold window
        navStateHandler({
            block_id: "test-block-id",
            url: "https://example.com",
            is_loading: true,
            can_go_back: false,
            can_go_forward: false,
        });
        // The held false never fires — advance well past when it would have.
        vi.advanceTimersByTime(500);
        expect(vm.loadingAtom()).toBe(true);
    });

    // reagent P1 on PR #2642: this used to send ONLY the url_only event and
    // assert it alone cleared loadingAtom via an immediate (non-debounced)
    // LoadFinished dispatch — that dispatch is now removed, since it
    // bypassed the layer-3 debounce hold for exactly the same-tick
    // redirect-hop case the hold exists to coalesce. Real
    // on_load_end_browser_pane calls ALWAYS emit a paired is_loading:false
    // event first (layer 1) — simulate that real pairing here, not the
    // url_only event in isolation.
    it("the paired is_loading:false + url_only (on_load_end) events clear loadingAtom after the debounce hold", () => {
        const { vm, navStateHandler } = makeVMWithNavStateHandler();
        navStateHandler({
            block_id: "test-block-id",
            url: "https://example.com",
            is_loading: false,
            can_go_back: false,
            can_go_forward: false,
        });
        navStateHandler({
            block_id: "test-block-id",
            url: "https://example.com",
            url_only: true,
        });
        expect(vm.loadingAtom()).toBe(true); // still held
        vi.advanceTimersByTime(250);
        expect(vm.loadingAtom()).toBe(false);
    });

    it("a same-tick redirect hop's url_only event no longer bypasses the debounce hold", () => {
        const { vm, navStateHandler } = makeVMWithNavStateHandler();
        // The finishing hop's is_loading:false, immediately followed by the
        // url_only address-bar-sync event Rust always pairs with it.
        navStateHandler({
            block_id: "test-block-id",
            url: "https://a.com",
            is_loading: false,
            can_go_back: false,
            can_go_forward: false,
        });
        navStateHandler({ block_id: "test-block-id", url: "https://a.com", url_only: true });
        // A fresh redirect hop lands within the debounce window.
        vi.advanceTimersByTime(50);
        navStateHandler({
            block_id: "test-block-id",
            url: "https://b.com",
            is_loading: true,
            can_go_back: false,
            can_go_forward: false,
        });
        // The held false never fires — advance well past when it would have.
        vi.advanceTimersByTime(500);
        expect(vm.loadingAtom()).toBe(true);
    });

    it("re-navigating after load-finished sets loadingAtom true again, and a subsequent is_loading:false clears it", () => {
        const { vm, navStateHandler } = makeVMWithNavStateHandler();
        navStateHandler({ block_id: "test-block-id", url: "https://a.com", is_loading: false, can_go_back: false, can_go_forward: false });
        vi.advanceTimersByTime(250);
        expect(vm.loadingAtom()).toBe(false);

        // navigate() cancels any pending held false so a stale hold can't
        // clobber this fresh true a moment later.
        vm.navigate("https://b.com");
        expect(vm.loadingAtom()).toBe(true);

        navStateHandler({ block_id: "test-block-id", url: "https://b.com", is_loading: false, can_go_back: true, can_go_forward: false });
        vi.advanceTimersByTime(250);
        expect(vm.loadingAtom()).toBe(false);
    });

    // The host reports "" for a page that has committed nothing yet, right after the pane is created
    // (task #47585). It cleared the address and title the pane had just been given, and "" was saved
    // as the pane's address.
    it("an empty address from the host does not clear the tab's address or get saved", () => {
        const { vm, navStateHandler } = makeVMWithNavStateHandler();
        const urlBefore = vm.urlAtom();
        expect(urlBefore).not.toBe("");
        ctxSetMeta.mockClear();
        navStateHandler({ block_id: "test-block-id", url: "", is_loading: false, can_go_back: false, can_go_forward: false });
        expect(vm.urlAtom()).toBe(urlBefore);
        expect(ctxSetMeta).not.toHaveBeenCalled();
        // The address the page then settles on is taken and saved as before.
        navStateHandler({ block_id: "test-block-id", url: "https://example.com/", is_loading: true });
        expect(vm.urlAtom()).toBe("https://example.com/");
        expect(ctxSetMeta).toHaveBeenCalledWith(expect.objectContaining({ url: "https://example.com/" }));
    });

    it("saves a fast-moving address once at first, then only its latest, and on close", () => {
        vi.useFakeTimers();
        const { vm, navStateHandler } = makeVMWithNavStateHandler();
        const saved = () => ctxSetMeta.mock.calls.map(([patch]) => patch.url);
        const moveTo = (step: number) => navStateHandler({ block_id: "test-block-id", url: `https://example.com/?at=${step}`, url_only: true });
        for (let step = 1; step <= 50; step++) moveTo(step);
        expect(vm.urlAtom()).toBe("https://example.com/?at=50");
        expect(saved()).toEqual(["https://example.com/?at=1"]);
        vi.advanceTimersByTime(1000);
        expect(saved()).toEqual(["https://example.com/?at=1", "https://example.com/?at=50"]);
        // The same address again is not saved again; a newer one still held is saved when the pane closes.
        vi.advanceTimersByTime(1000);
        moveTo(50);
        expect(saved()).toHaveLength(2);
        moveTo(51);
        moveTo(52);
        vm.dispose();
        expect(saved().slice(2)).toEqual(["https://example.com/?at=51", "https://example.com/?at=52"]);
        vi.useRealTimers();
    });

    it("a nav-state event for a different block_id is ignored", () => {
        const { vm, navStateHandler } = makeVMWithNavStateHandler();
        expect(vm.loadingAtom()).toBe(true);
        navStateHandler({
            block_id: "some-other-block-id",
            url: "https://example.com",
            is_loading: false,
            can_go_back: false,
            can_go_forward: false,
        });
        expect(vm.loadingAtom()).toBe(true);
    });
});

// Every test in this file constructs with a mocked `getMuxObjectAtom` that
// always returns `{ meta: {} }` (see the module mock above), so `meta.url`
// is never populated here — these tests exercise only the fallback's other
// two links: the configured start page, and the hardcoded constant.
// SPEC_BROWSER_PANE_START_PAGE_2026_09_16.md §3.3.
describe("BrowserViewModel initial-URL fallback: configured start page", () => {
    afterEach(() => {
        // fullConfigAtom is a real, module-level singleton (not mocked) —
        // reset it so a value set here can't leak into an unrelated test
        // elsewhere in this file, all of which assume no start page is set.
        setFullConfigAtom(null);
    });

    it("navigates to the configured start page when meta.url is empty", () => {
        setFullConfigAtom({ browserstartpage: "https://start.example" } as never);
        const vm = new BrowserViewModel(fakeCtx());
        expect(vm.urlAtom()).toBe("https://start.example");
        vm.dispose();
    });

    it("falls back to DEFAULT_BROWSER_URL when no start page is configured", () => {
        setFullConfigAtom(null);
        const vm = new BrowserViewModel(fakeCtx());
        expect(vm.urlAtom()).toBe("https://agentmux.ai");
        vm.dispose();
    });
});

// SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §5.5: a pane an agent opened
// with OpenBrowser shows "Driven by <agent>", and Take over clears the key.
describe("BrowserViewModel agent driver", () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });

    it("reports the agent driving the pane from browser:owner_agent", () => {
        const vm = new BrowserViewModel({ ...fakeCtx(), meta: () => ({ "browser:owner_agent": " lark " }) });
        expect(vm.driverAgentAtom()).toBe("lark");
    });

    it("reports the site a popup came from, and nothing for an ordinary pane", () => {
        const popup = new BrowserViewModel({
            ...fakeCtx(),
            meta: () => ({ "browser:popup_from": "https://console.example.com" }),
        });
        expect(popup.popupFromAtom()).toBe("https://console.example.com");
        expect(new BrowserViewModel(fakeCtx()).popupFromAtom()).toBeUndefined();
    });

    it("lists the popup windows srv recorded on the opener, ignoring malformed entries", () => {
        const vm = new BrowserViewModel({
            ...fakeCtx(),
            meta: () => ({
                "browser:popup_windows": [
                    { id: "popup-1", url: "https://signin.example.com/" },
                    { id: 7, url: "x" } as unknown as { id: string; url: string },
                ],
            }),
        });
        expect(vm.popupWindowsAtom()).toEqual([{ id: "popup-1", url: "https://signin.example.com/" }]);
        expect(new BrowserViewModel(fakeCtx()).popupWindowsAtom()).toEqual([]);
    });

    it("names the agent the person took the pane from, until they give it back", async () => {
        const vm = new BrowserViewModel({ ...fakeCtx(), meta: () => ({ "browser:last_driver": " lark " }) });
        expect(vm.lastDriverAtom()).toBe("lark");
        expect(new BrowserViewModel(fakeCtx()).lastDriverAtom()).toBeUndefined();
        const given = new BrowserViewModel({
            ...fakeCtx(),
            meta: () => ({ "browser:last_driver": "lark", "browser:given_back": "lark" }),
        });
        expect(given.lastDriverAtom()).toBeUndefined();
    });

    it("Give back goes through the host, not a meta write", async () => {
        const vm = makeVM();
        await vm.giveBack();
        expect(invokeCommand).toHaveBeenCalledWith("browser_attention_resolve", {
            block_id: "test-block-id",
            id: "",
            decision: "give_back",
        });
        expect(ctxSetMeta).not.toHaveBeenCalled();
    });

    it("reports no driver for an ordinary pane or an empty key", () => {
        expect(new BrowserViewModel(fakeCtx()).driverAgentAtom()).toBeUndefined();
        const blank = new BrowserViewModel({ ...fakeCtx(), meta: () => ({ "browser:owner_agent": "  " }) });
        expect(blank.driverAgentAtom()).toBeUndefined();
    });

    it("Take over clears browser:owner_agent", async () => {
        const vm = makeVM();
        await vm.takeOver();
        expect(ctxSetMeta).toHaveBeenCalledWith({ "browser:owner_agent": null });
    });
});

// SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §5.2, §5.4: the driving
// agent's hand-off or approval request shows as a banner, and the user's
// answer goes to the host (never srv directly).
describe("BrowserViewModel attention banner", () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });

    const request = { id: "req-1", kind: "approval" as const, agent: "lark", what: 'Click "Submit"', fields: [["Email", "a@b.c"]] as [string, string][] };

    it("reads the pending request from browser:attention", () => {
        const vm = new BrowserViewModel({ ...fakeCtx(), meta: () => ({ "browser:attention": request }) });
        expect(vm.attentionAtom()?.id).toBe("req-1");
        expect(new BrowserViewModel(fakeCtx()).attentionAtom()).toBeUndefined();
    });

    it("sends the answer to the host with the request id", async () => {
        const { invokeCommand } = await import("@/app/platform/ipc");
        const vm = new BrowserViewModel({ ...fakeCtx(), meta: () => ({ "browser:attention": request }) });
        vi.clearAllMocks();
        await vm.resolveAttention("approve");
        expect(invokeCommand).toHaveBeenCalledWith("browser_attention_resolve", {
            block_id: "test-block-id",
            id: "req-1",
            decision: "approve",
        });
    });

    it("relays a hand-off's Done facts with the answer, and nothing without them", async () => {
        const { invokeCommand } = await import("@/app/platform/ipc");
        const vm = new BrowserViewModel({ ...fakeCtx(), meta: () => ({ "browser:attention": request }) });
        vi.clearAllMocks();
        await vm.resolveAttention("done", { seconds: 4, changed: false });
        expect(invokeCommand).toHaveBeenCalledWith("browser_attention_resolve", {
            block_id: "test-block-id",
            id: "req-1",
            decision: "done",
            handoff_seconds: 4,
            handoff_changed: false,
        });
        vi.clearAllMocks();
        await vm.resolveAttention("done");
        expect(invokeCommand).toHaveBeenCalledWith("browser_attention_resolve", {
            block_id: "test-block-id",
            id: "req-1",
            decision: "done",
        });
    });

    it("never writes the banner key itself (srv owns it)", async () => {
        const { invokeCommand } = await import("@/app/platform/ipc");
        const vm = new BrowserViewModel({ ...fakeCtx(), meta: () => ({ "browser:attention": request }) });
        vi.clearAllMocks();
        vi.mocked(invokeCommand).mockRejectedValueOnce("srv refused the answer: no such request");
        await expect(vm.resolveAttention("approve")).rejects.toBe("srv refused the answer: no such request");
        expect(ctxSetMeta).not.toHaveBeenCalled();
    });

    it("sends nothing when the request the person answered is no longer the one shown", async () => {
        const { invokeCommand } = await import("@/app/platform/ipc");
        const { createSignal } = await import("solid-js");
        const notice = { id: "n-2", kind: "notice" as const, url: "https://x.example/", why: "Stopped." };
        const [shown, setShown] = createSignal<Record<string, unknown>>({ "browser:attention": request });
        const vm = new BrowserViewModel({ ...fakeCtx(), meta: () => shown() });
        expect(vm.attentionAtom()?.id).toBe("req-1");
        // A notice takes the banner's place between the click and the send.
        setShown({ "browser:attention": notice });
        vi.clearAllMocks();
        await vm.resolveAttention("approve", undefined, "req-1");
        await vm.resolveAttention("back", undefined, "req-1");
        expect(invokeCommand).not.toHaveBeenCalled();
        // The request that is shown is still answered when it is the one asked about.
        await vm.resolveAttention("cancel", undefined, "n-2");
        expect(invokeCommand).toHaveBeenCalledWith("browser_attention_resolve", { block_id: "test-block-id", id: "n-2", decision: "cancel" });
    });

    it("does nothing without a pending request", async () => {
        const { invokeCommand } = await import("@/app/platform/ipc");
        const vm = makeVM();
        await vm.resolveAttention("cancel");
        expect(invokeCommand).not.toHaveBeenCalledWith("browser_attention_resolve", expect.anything());
    });

    // REPORT_BROWSER_PANE_BLANK_AFTER_BLOCKED_SIGN_IN_REDIRECT_RCA_2026_10_16.md §6.2.
    it("Back on a notice goes back and dismisses it through the host", async () => {
        const { invokeCommand } = await import("@/app/platform/ipc");
        const notice = { id: "n-1", kind: "notice" as const, url: "https://accounts.google.com/x", why: "You blocked it." };
        const vm = new BrowserViewModel({ ...fakeCtx(), meta: () => ({ "browser:attention": notice }) });
        vi.clearAllMocks();
        await vm.resolveAttention("back");
        expect(invokeCommand).toHaveBeenCalledWith("browser_pane_go_back", { block_id: "test-block-id" });
        expect(invokeCommand).toHaveBeenCalledWith("browser_attention_resolve", {
            block_id: "test-block-id",
            id: "n-1",
            decision: "cancel",
        });
    });

    it("shows the host's own notice when srv couldn't, and takes it down itself", async () => {
        const { invokeCommand } = await import("@/app/platform/ipc");
        const vm = new BrowserViewModel(fakeCtx());
        const onNotice = capturedHandler("browser-pane-notice");
        vi.clearAllMocks();
        onNotice({ block_id: "other-pane", url: "https://b.example/", sites: [], why: "x" });
        expect(vm.attentionAtom()).toBeUndefined();
        onNotice({ block_id: "test-block-id", url: "https://accounts.google.com/x", sites: ["https://github.com"], why: "AgentMux couldn't ask you about it." });
        const shown = vm.attentionAtom();
        expect(shown).toMatchObject({ kind: "notice", local: true, origin: "https://accounts.google.com", sites: ["https://github.com"] });
        await vm.resolveAttention("cancel");
        expect(vm.attentionAtom()).toBeUndefined();
        expect(invokeCommand).not.toHaveBeenCalledWith("browser_attention_resolve", expect.anything());
    });
});

// docs/retro/RETRO_BROWSER_PANE_WINDOW_CLOSE_QUITS_APP_2026_10_16.md: a page's
// `window.close()` reaches the frontend as `browser-pane-close-requested`, and
// the pane closes as its × would.
describe("BrowserViewModel close requested by its page", () => {
    const pane = (stack: string[]) => ({ id: "node-1", data: { stack } });
    let model: NonNullable<typeof layout.model>;

    beforeEach(() => {
        vi.clearAllMocks();
        model = {
            getNodeByBlockId: vi.fn(() => pane(["test-block-id"])),
            closeNode: vi.fn(() => Promise.resolve()),
        };
        layout.model = model;
        layout.otherTabs = {};
    });

    function vmWithCloseHandler() {
        const vm = new BrowserViewModel(fakeCtx());
        return { vm, closeRequested: capturedHandler("browser-pane-close-requested") };
    }

    it("closes its pane when it is the pane's only tab", async () => {
        const { closeRequested } = vmWithCloseHandler();
        closeRequested({ block_id: "test-block-id" });
        await Promise.resolve();
        expect(model.closeNode).toHaveBeenCalledWith("node-1");
        expect(layout.closeBlockInStack).not.toHaveBeenCalled();
    });

    it("closes only its tab when the pane holds others", async () => {
        model.getNodeByBlockId = vi.fn(() => pane(["other-block", "test-block-id"]));
        const { closeRequested } = vmWithCloseHandler();
        closeRequested({ block_id: "test-block-id" });
        await Promise.resolve();
        expect(layout.closeBlockInStack).toHaveBeenCalledWith(model, "node-1", "test-block-id");
        expect(model.closeNode).not.toHaveBeenCalled();
    });

    it("ignores a request for another pane", async () => {
        const { closeRequested } = vmWithCloseHandler();
        closeRequested({ block_id: "other-block" });
        await Promise.resolve();
        expect(model.closeNode).not.toHaveBeenCalled();
        expect(layout.closeBlockInStack).not.toHaveBeenCalled();
    });

    it("ignores a request after the pane was disposed", async () => {
        const { vm, closeRequested } = vmWithCloseHandler();
        vm.dispose();
        closeRequested({ block_id: "test-block-id" });
        await Promise.resolve();
        expect(model.closeNode).not.toHaveBeenCalled();
    });

    it("closes a pane in a window tab that isn't on screen", async () => {
        model.getNodeByBlockId = vi.fn(() => undefined);
        const background = { getNodeByBlockId: vi.fn(() => pane(["test-block-id"])), closeNode: vi.fn(() => Promise.resolve()) };
        layout.otherTabs = { "tab-2": background };
        await closePaneOrTab("test-block-id");
        expect(background.closeNode).toHaveBeenCalledWith("node-1");
        expect(model.closeNode).not.toHaveBeenCalled();
    });

    it("does nothing for a pane in no window tab of this window", async () => {
        layout.model = undefined;
        await expect(closePaneOrTab("test-block-id")).resolves.toBeUndefined();
        model.getNodeByBlockId = vi.fn(() => undefined);
        layout.model = model;
        await closePaneOrTab("test-block-id");
        expect(model.closeNode).not.toHaveBeenCalled();
    });
});

describe("BrowserViewModel body context menu icons (SPEC_CONTEXT_MENU_ICONS_2026_10_25.md §4)", () => {
    const iconsOf = (items: ContextMenuItem[]) => Object.fromEntries(items.filter((i) => i.type !== "separator").map((i) => [i.label, i.icon]));

    it("gives the navigation and page rows their icons", () => {
        const vm = makeVM();
        expect(iconsOf(vm.getBodyContextMenuItems({ x: 1, y: 2 }))).toEqual({
            Back: "arrow-left",
            Forward: "arrow-right",
            Reload: "arrows-rotate",
            Print: "print",
            "View Page Source": "code",
            "Inspect Element": "bug",
        });
    });

    it("leaves View Page Source and Inspect Element out while dev mode is off", () => {
        devMode.on = false;
        try {
            const labels = makeVM()
                .getBodyContextMenuItems({ x: 1, y: 2 })
                .map((i) => (i.type === "separator" ? "-" : i.label));
            expect(labels).toEqual(["Back", "Forward", "Reload", "-", "Print"]);
        } finally {
            devMode.on = true;
        }
    });

    it("gives the edit and link rows theirs", () => {
        const vm = makeVM();
        const icons = iconsOf(
            vm.getBodyContextMenuItems({ x: 1, y: 2, selectionText: "x", isEditable: true, linkUrl: "https://example.com" })
        );
        expect(icons).toMatchObject({ Cut: "scissors", Copy: "copy", Paste: "paste", "Copy Link Address": "link" });
    });
});

describe("BrowserViewModel Save link as / Save image as (SPEC_BROWSER_PANE_DOWNLOADS_2026_10_14.md §6)", () => {
    const labelsOf = (items: ContextMenuItem[]) => items.map((i) => (i.type === "separator" ? "-" : i.label));
    const itemNamed = (items: ContextMenuItem[], label: string) => items.find((i) => i.label === label)!;

    it("offers Save link as… under a link and Save image as… under an image, and neither elsewhere", () => {
        const vm = makeVM();
        expect(labelsOf(vm.getBodyContextMenuItems({ x: 1, y: 2 }))).not.toEqual(expect.arrayContaining(["Save link as…"]));
        expect(labelsOf(vm.getBodyContextMenuItems({ x: 1, y: 2 }))).not.toEqual(expect.arrayContaining(["Save image as…"]));
        const link = labelsOf(vm.getBodyContextMenuItems({ x: 1, y: 2, linkUrl: "https://example.com/a.pdf" }));
        expect(link).toEqual(expect.arrayContaining(["Copy Link Address", "Save link as…"]));
        expect(link).not.toEqual(expect.arrayContaining(["Save image as…"]));
        const image = labelsOf(vm.getBodyContextMenuItems({ x: 1, y: 2, imageUrl: "https://example.com/p.png" }));
        expect(image).toEqual(expect.arrayContaining(["Save image as…"]));
        expect(image).not.toEqual(expect.arrayContaining(["Save link as…"]));
    });

    it("puts an image inside a link in one group, with no double separator", () => {
        const labels = labelsOf(
            makeVM().getBodyContextMenuItems({ x: 1, y: 2, linkUrl: "https://example.com/", imageUrl: "https://example.com/p.png" })
        );
        expect(labels).toEqual(expect.arrayContaining(["Copy Link Address", "Save link as…", "Save image as…"]));
        expect(labels.join("|")).not.toContain("-|-");
        expect(labels.indexOf("Save image as…")).toBe(labels.indexOf("Save link as…") + 1);
    });

    it("starts the download of the address that was clicked, in this pane", () => {
        const vm = makeVM();
        const items = vm.getBodyContextMenuItems({ x: 1, y: 2, linkUrl: "https://example.com/a.pdf", imageUrl: "https://example.com/p.png" });
        itemNamed(items, "Save link as…").click?.();
        expect(invokeCommand).toHaveBeenCalledWith("browser_download_start", { block_id: vm.blockId, url: "https://example.com/a.pdf" });
        itemNamed(items, "Save image as…").click?.();
        expect(invokeCommand).toHaveBeenCalledWith("browser_download_start", { block_id: vm.blockId, url: "https://example.com/p.png" });
    });

    it("says so when a copied link can't reach any clipboard, rather than staying silent", async () => {
        const vm = makeVM();
        vi.mocked(invokeCommand).mockImplementationOnce(() => Promise.reject(new Error("clipboard write failed (install wl-copy, xclip, or xsel)")));
        itemNamed(vm.getBodyContextMenuItems({ x: 1, y: 2, linkUrl: "https://example.com/a" }), "Copy Link Address").click?.();
        await vi.waitFor(() => expect(vm.attentionAtom()?.message).toMatch(/Couldn't copy the link/));
        expect(vm.attentionAtom()).toMatchObject({ kind: "notice", local: true });
        expect(invokeCommand).toHaveBeenCalledWith("write_clipboard", { text: "https://example.com/a" });
    });

    it("gives both rows the download icon", () => {
        const items = makeVM().getBodyContextMenuItems({ x: 1, y: 2, linkUrl: "https://example.com/", imageUrl: "https://example.com/p.png" });
        expect(itemNamed(items, "Save link as…").icon).toBe("download");
        expect(itemNamed(items, "Save image as…").icon).toBe("download");
    });
});

// A load's time is kept per site so the next wake can say how long it will take; an Incognito tab leaves no trace of
// the sites it visited, so its loads are not kept.
describe("BrowserViewModel load times", () => {
    const KEY = "agentmux:browser-load-history";
    beforeEach(() => {
        vi.clearAllMocks();
        localStorage.removeItem(KEY);
    });

    it("keeps a Personal tab's load time for its site", async () => {
        const vm = new BrowserViewModel({ ...fakeCtx(), meta: () => ({ url: "https://kept.example/a" }) });
        await vm.recordLoadMs(800);
        expect(localStorage.getItem(KEY)).toContain("https://kept.example");
    });

    it("keeps nothing of the sites an Incognito tab loads, after a load or a wake", async () => {
        const vm = new BrowserViewModel({
            ...fakeCtx(),
            meta: () => ({ url: "https://secret.example/a", "browser:identity": "incognito:0123456789abcdef" }),
        });
        await vm.recordLoadMs(800);
        await vm.endSleep(900);
        expect(localStorage.getItem(KEY) ?? "").not.toContain("secret.example");
    });
});
