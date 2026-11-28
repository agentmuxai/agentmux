// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * When a browser pane draws the faded AgentMux mark: while the page is blank, held through the first load out of a
 * blank page so no blank frame flashes, gone when a real page has loaded, back when the pane returns to blank. The
 * view test mounts the real BrowserViewComponent over a stand-in model and checks what the mark is in the markup.
 */
import { cleanup, render } from "@solidjs/testing-library";
import { batch, createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { makeTestHostApi } from "@/app/host/test-host";

vi.mock("@/element/modal-layer", () => ({ useModalLayer: () => ({}) }));
vi.mock("@/app/block/pane-tab-visibility", () => ({ usePaneTabVisibility: () => () => "active" }));
vi.mock("@/app/workspace/window-tab-visibility", () => ({ useWindowTabId: () => "t1" }));
vi.mock("@/store/global", () => ({ getSettingsKeyAtom: () => () => undefined }));
vi.mock("@/app/store/block-component-registry", () => ({ openOrFocusPaneByView: () => {} }));
const overlay = vi.hoisted(() => ({ registered: [] as (() => HTMLElement | null | undefined)[] }));
vi.mock("@/app/platform/pane-overlay", () => ({
    usePaneOverlay: (getEl: () => HTMLElement | null | undefined) => {
        overlay.registered.push(getEl);
    },
}));
vi.mock("./use-pane-rect-sync", () => ({
    usePaneRectSync: () => ({ paneCreated: () => true, createPane: async () => {}, paneRect: () => null }),
}));
vi.mock("./use-freeze-frame", () => ({ useFreezeFrame: () => ({ freezeSnapshot: () => null, freezeStyle: () => ({}) }) }));
vi.mock("./use-drag-snapshot", () => ({ useDragSnapshot: () => ({ take: async () => null }) }));
vi.mock("./use-browser-auth", () => ({ useBrowserAuth: () => {} }));
vi.mock("./browser-nav-bar", () => ({ BrowserNavBar: () => <div class="stub-nav" /> }));
vi.mock("./browser-signin-offer", () => ({ BrowserSigninOffer: () => null, BrowserSigninPending: () => null }));
vi.mock("./download-strip", () => ({ DownloadStrip: () => null }));
vi.mock("./driven-by-strip", () => ({ ActionLogStrip: () => null, DrivenByStrip: () => null }));
vi.mock("@/app/drag/drag-session", () => ({ ELEMENT_DRAG_KINDS: [], isAnyUnderway: () => false }));
vi.mock("@/app/element/BrainSpinner", () => ({ BrainSpinner: () => null }));

import { BrowserViewComponent } from "./browser-view";
import { BLANK_LOGO_HOLD_MS, isBlankPage, showBlankLogo, useBlankLogo } from "./use-blank-logo";

beforeEach(() => {
    overlay.registered.length = 0;
    window.api = makeTestHostApi({}, { nativeBrowserPane: true });
});
afterEach(() => {
    cleanup();
    vi.useRealTimers();
});

describe("isBlankPage", () => {
    it("is true for about:blank, with or without a query or fragment, in any case", () => {
        for (const u of ["about:blank", " about:blank ", "ABOUT:BLANK", "about:blank#x", "about:blank?y=1"]) {
            expect(isBlankPage(u), u).toBe(true);
        }
    });

    it("is false for a real page, an empty address and other about: pages", () => {
        for (const u of ["https://example.com/", "", "about:blankety", "about:srcdoc", "data:text/html,hi", "https://x.test/about:blank"]) {
            expect(isBlankPage(u), u).toBe(false);
        }
        expect(isBlankPage(undefined)).toBe(false);
    });
});

describe("showBlankLogo", () => {
    it("shows on a blank page, loading or not", () => {
        expect(showBlankLogo({ url: "about:blank", loading: false, settledBlank: true, holding: false })).toBe(true);
        expect(showBlankLogo({ url: "about:blank", loading: true, settledBlank: false, holding: false })).toBe(true);
    });

    it("holds through the first load out of a blank page, so no blank frame shows", () => {
        expect(showBlankLogo({ url: "https://example.com/", loading: true, settledBlank: true, holding: false })).toBe(true);
    });

    it("is gone once the real page has loaded", () => {
        expect(showBlankLogo({ url: "https://example.com/", loading: false, settledBlank: true, holding: false })).toBe(false);
    });

    it("holds a moment past the load's end, for the page's first paint", () => {
        expect(showBlankLogo({ url: "https://example.com/", loading: false, settledBlank: true, holding: true })).toBe(true);
    });

    it("never shows for a load out of a real page: the old page stays until the new one paints", () => {
        expect(showBlankLogo({ url: "https://b.example/", loading: true, settledBlank: false, holding: false })).toBe(false);
    });
});

describe("useBlankLogo", () => {
    beforeEach(() => {
        vi.useFakeTimers();
    });
    afterEach(() => {
        vi.useRealTimers();
    });

    function pane(url: string, loading: boolean) {
        const [urlAtom, setUrl] = createSignal(url);
        const [loadingAtom, setLoading] = createSignal(loading);
        let shown!: () => boolean;
        const dispose = createRoot((d) => {
            shown = useBlankLogo({ urlAtom, loadingAtom });
            return d;
        });
        // A navigation writes the address and flips loading in one step, as the model's Navigate does.
        const navigate = (to: string) =>
            batch(() => {
                setUrl(to);
                setLoading(true);
            });
        return { shown, navigate, setUrl, setLoading, dispose };
    }

    it("shows on a new blank pane while its blank page loads, and when it has loaded", () => {
        const p = pane("about:blank", true);
        expect(p.shown()).toBe(true);
        p.setLoading(false);
        expect(p.shown()).toBe(true);
        p.dispose();
    });

    it("holds across a navigation out of blank and drops when that load ends", () => {
        const p = pane("about:blank", false);
        p.navigate("https://example.com/");
        expect(p.shown()).toBe(true);
        p.setLoading(false);
        // The load-end event comes before the page's first paint: the mark stays for the hold, then goes.
        expect(p.shown()).toBe(true);
        vi.advanceTimersByTime(BLANK_LOGO_HOLD_MS - 1);
        expect(p.shown()).toBe(true);
        vi.advanceTimersByTime(1);
        expect(p.shown()).toBe(false);
        p.dispose();
    });

    it("comes back when the pane returns to about:blank, and holds out of it again", () => {
        const p = pane("https://example.com/", false);
        expect(p.shown()).toBe(false);
        p.navigate("about:blank");
        expect(p.shown()).toBe(true);
        p.setLoading(false);
        expect(p.shown()).toBe(true);
        p.navigate("https://other.example/");
        expect(p.shown()).toBe(true);
        p.setLoading(false);
        vi.advanceTimersByTime(BLANK_LOGO_HOLD_MS);
        expect(p.shown()).toBe(false);
        p.dispose();
    });

    it("never shows on a pane that starts on a real page, nor across its later loads", () => {
        const p = pane("https://example.com/", true);
        expect(p.shown()).toBe(false);
        p.setLoading(false);
        p.navigate("https://other.example/");
        expect(p.shown()).toBe(false);
        p.dispose();
    });

    it("a failed load out of blank ends the hold too: it follows loading, not the address", () => {
        const p = pane("about:blank", false);
        p.navigate("https://down.example/");
        p.setUrl("data:text/html,error");
        p.setLoading(false);
        vi.advanceTimersByTime(BLANK_LOGO_HOLD_MS);
        expect(p.shown()).toBe(false);
        p.dispose();
    });

    it("returning to about:blank during the hold keeps the mark, and the stale hold timer does not hide it later", () => {
        const p = pane("about:blank", false);
        p.navigate("https://example.com/");
        p.setLoading(false);
        p.navigate("about:blank");
        p.setLoading(false);
        vi.advanceTimersByTime(BLANK_LOGO_HOLD_MS * 2);
        expect(p.shown()).toBe(true);
        p.dispose();
    });

    it("holds through a load whichever of the address and loading the model reports first", () => {
        const p = pane("about:blank", false);
        // The address commits first, with no load running yet.
        p.setUrl("https://example.com/");
        expect(p.shown()).toBe(true);
        // The load starts inside the hold and outlasts it: the mark stays for the whole load.
        vi.advanceTimersByTime(BLANK_LOGO_HOLD_MS - 50);
        p.setLoading(true);
        vi.advanceTimersByTime(BLANK_LOGO_HOLD_MS * 4);
        expect(p.shown()).toBe(true);
        // Its end starts the hold again, for the first paint, and then the mark goes.
        p.setLoading(false);
        vi.advanceTimersByTime(BLANK_LOGO_HOLD_MS - 1);
        expect(p.shown()).toBe(true);
        vi.advanceTimersByTime(1);
        expect(p.shown()).toBe(false);
        p.dispose();
    });

    it("an address that commits and never loads gives the mark up after one hold", () => {
        const p = pane("about:blank", false);
        p.setUrl("https://example.com/");
        vi.advanceTimersByTime(BLANK_LOGO_HOLD_MS);
        expect(p.shown()).toBe(false);
        p.dispose();
    });

    it("disposing the pane clears a running hold", () => {
        const p = pane("about:blank", false);
        p.navigate("https://example.com/");
        p.setLoading(false);
        p.dispose();
        expect(vi.getTimerCount()).toBe(0);
    });
});

describe("the mark in the browser view", () => {
    function mount(url: string, loading = false) {
        const [urlAtom, setUrl] = createSignal(url);
        const [loadingAtom, setLoading] = createSignal(loading);
        const atoms: Record<string, () => unknown> = {
            urlAtom,
            loadingAtom,
            sleepAtom: () => undefined,
            keepAwakeAtom: () => false,
            driverAgentAtom: () => undefined,
            bypassAtom: () => undefined,
            errorAtom: () => undefined,
            actionsAtom: () => ({ count: 0, entries: [] }),
            canGoBackAtom: () => false,
            attentionAtom: () => undefined,
            popupWindowsAtom: () => [],
            popupFromAtom: () => undefined,
            meta: () => ({}),
        };
        const model = new Proxy({ blockId: "blk-1234567", closed: false } as Record<string, unknown>, {
            get: (t, k: string) => (k in t ? t[k] : k in atoms ? atoms[k] : () => undefined),
        });
        const r = render(() => <BrowserViewComponent model={model as never} />);
        return { ...r, setUrl, setLoading, mark: () => r.container.querySelector(".browser-blank-logo") };
    }

    it("is one decoration-only element: aria-hidden, no text, the shared EmptyPaneLogo, tagged to cut a hole in the page surface", () => {
        const { mark } = mount("about:blank");
        const el = mark()!;
        expect(el).not.toBeNull();
        expect(el.getAttribute("aria-hidden")).toBe("true");
        expect(el.hasAttribute("data-pane-overlay")).toBe(true);
        expect(el.textContent?.trim()).toBe("");
        expect(el.querySelector(".empty-pane-logo")).not.toBeNull();
        expect(el.querySelectorAll("a, button, input, [tabindex], [role]").length).toBe(0);
    });

    it("registers its box with the pane overlay on every platform, since the tag alone works on Windows only", () => {
        const { mark } = mount("about:blank");
        expect(overlay.registered.length).toBe(1);
        expect(overlay.registered[0]()).toBe(mark());
    });

    it("marks the view while it shows, so the page area is left to the pane's own body colour", () => {
        vi.useFakeTimers();
        const { container, setUrl } = mount("about:blank");
        expect(container.querySelector(".browser-view.is-blank-page")).not.toBeNull();
        setUrl("https://example.com/");
        vi.advanceTimersByTime(BLANK_LOGO_HOLD_MS);
        expect(container.querySelector(".browser-view.is-blank-page")).toBeNull();
    });

    it("registers nothing on a loaded page", () => {
        mount("https://example.com/");
        expect(overlay.registered.length).toBe(0);
    });

    it("is inside the page placeholder and absent on a loaded page", () => {
        const { mark, container } = mount("https://example.com/");
        expect(mark()).toBeNull();
        expect(container.querySelector(".browser-placeholder .browser-blank-logo")).toBeNull();
    });

    it("shows on blank, holds through the load out of it and a moment past, then goes", () => {
        vi.useFakeTimers();
        const { mark, setUrl, setLoading, container } = mount("about:blank");
        expect(container.querySelector(".browser-placeholder .browser-blank-logo")).not.toBeNull();
        batch(() => {
            setUrl("https://example.com/");
            setLoading(true);
        });
        expect(mark()).not.toBeNull();
        setLoading(false);
        expect(mark()).not.toBeNull();
        vi.advanceTimersByTime(BLANK_LOGO_HOLD_MS);
        expect(mark()).toBeNull();
        setUrl("about:blank");
        expect(mark()).not.toBeNull();
    });
});
