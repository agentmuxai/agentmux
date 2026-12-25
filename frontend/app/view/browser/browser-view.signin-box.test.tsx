// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The site's sign-in box (HTTP Basic / Digest) covers the page and nothing else of the pane: a question in a
 * strip above the page stays answerable, by mouse and by keyboard, while the box is open. The real
 * BrowserViewComponent is mounted inside a pane layer as the block frame builds it, with the real sign-in hook
 * and the real approval card.
 */

import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { makeTestHostApi } from "@/app/host/test-host";

vi.mock("@/app/block/pane-tab-visibility", () => ({ usePaneTabVisibility: () => () => "active", useInFrontOfWindowTab: () => () => true }));
vi.mock("@/app/workspace/window-tab-visibility", () => ({ useWindowTabId: () => "t1" }));
vi.mock("@/store/global", () => ({ getSettingsKeyAtom: () => () => undefined }));
vi.mock("@/app/store/block-component-registry", () => ({ openOrFocusPaneByView: () => {} }));
vi.mock("@/app/platform/pane-overlay", () => ({ usePaneOverlay: () => {} }));
vi.mock("./use-pane-rect-sync", () => ({
    usePaneRectSync: () => ({ paneCreated: () => true, createPane: async () => {}, paneRect: () => null }),
}));
vi.mock("./use-freeze-frame", () => ({ useFreezeFrame: () => ({ freezeSnapshot: () => null, freezeStyle: () => ({}) }) }));
vi.mock("./use-drag-snapshot", () => ({ useDragSnapshot: () => ({ take: async () => null }) }));
vi.mock("./browser-nav-bar", () => ({ BrowserNavBar: () => <div class="stub-nav" /> }));
vi.mock("./browser-signin-offer", () => ({ BrowserSigninOffer: () => null, BrowserSigninPending: () => null }));
vi.mock("./download-strip", () => ({ DownloadStrip: () => null }));
vi.mock("./driven-by-strip", () => ({ ActionLogStrip: () => null, DrivenByStrip: () => null }));
vi.mock("@/app/drag/drag-session", () => ({ ELEMENT_DRAG_KINDS: [], isAnyUnderway: () => false }));
vi.mock("@/app/element/BrainSpinner", () => ({ BrainSpinner: () => null }));

import { ModalLayer } from "@/element/ModalLayer";
import { registerModalKind } from "@/app/element/modal-dispatch";
import { BrowserViewComponent } from "./browser-view";
import { BrowserAuthModalPanel } from "./components/BrowserAuthModal";

registerModalKind("browser-auth", {
    label: () => "Authentication required",
    panel: (req, api) => (
        <BrowserAuthModalPanel
            origin={req.origin}
            realm={req.realm}
            isProxy={req.isProxy}
            onCancel={() => {
                req.onCancel();
                api.close();
            }}
            onDiscard={() => req.onCancel()}
            onSubmit={(username, password, save) => {
                req.onSubmit(username, password, save);
                api.close();
            }}
        />
    ),
});

const handlers = new Map<string, (payload: unknown) => void>();
const authCancel = vi.fn(async (_id: string) => {});
const authSubmit = vi.fn(async () => {});
const decideCredential = vi.fn(async () => {});

const ASK = {
    approval_id: "ap1",
    block_id: "blk-1234567",
    origin: "https://site.example",
    realm: "staging",
    is_proxy: false,
    masked_username: "us***",
    first_use: false,
    extra_site: false,
    saved_site: "",
};

const challenge = (request_id: string) => ({
    block_id: "blk-1234567",
    request_id,
    origin: "https://sub.site.example",
    host: "sub.site.example",
    port: 443,
    realm: "staging",
    is_proxy: false,
});

function mount() {
    const atoms: Record<string, () => unknown> = {
        urlAtom: () => "https://site.example/",
        loadingAtom: () => false,
        sleepAtom: () => undefined,
        keepAwakeAtom: () => false,
        driverAgentAtom: () => undefined,
        bypassAtom: () => undefined,
        errorAtom: () => undefined,
        actionsAtom: () => ({ count: 0, entries: [] }),
        canGoBackAtom: () => true,
        attentionAtom: () => undefined,
        popupWindowsAtom: () => [],
        popupFromAtom: () => undefined,
        identityAtom: () => undefined,
        meta: () => ({}),
    };
    const model = new Proxy({ blockId: "blk-1234567", closed: false } as Record<string, unknown>, {
        get: (t, k: string) => (k in t ? t[k] : k in atoms ? atoms[k] : () => undefined),
    });
    return render(() => (
        <ModalLayer scope="pane" fill>
            <BrowserViewComponent model={model as never} />
        </ModalLayer>
    ));
}

const boxes = () => Array.from(document.querySelectorAll<HTMLElement>('[role="dialog"]'));
const approve = () => document.querySelector<HTMLElement>(".browser-credential-approval button.ui-button:last-of-type");

beforeEach(() => {
    handlers.clear();
    authCancel.mockClear();
    authSubmit.mockClear();
    window.api = makeTestHostApi(
        {
            listen: ((event: string, handler: (payload: unknown) => void) => {
                handlers.set(event, handler);
                return Promise.resolve(() => {});
            }) as AppApi["listen"],
            browserPanes: new Proxy(
                { authCancel, authSubmit },
                { get: (t: Record<string, unknown>, k: string) => t[k] ?? (() => Promise.resolve(undefined)) },
            ) as unknown as AppApi["browserPanes"],
            approvals: { pendingCredential: async () => [ASK], decideCredential } as unknown as AppApi["approvals"],
        },
        { nativeBrowserPane: true },
    );
});
afterEach(() => cleanup());

async function openBox() {
    const r = mount();
    await waitFor(() => expect(handlers.has("browser-pane-auth-required")).toBe(true));
    await waitFor(() => expect(approve()).not.toBeNull());
    handlers.get("browser-pane-auth-required")!(challenge("r1"));
    await waitFor(() => expect(boxes()).toHaveLength(1));
    return r;
}

describe("the site's sign-in box in a browser pane", () => {
    it("covers the page and not the pane's strips", async () => {
        const { container } = await openBox();
        const covered = boxes()[0].closest(".modal-layer-mount")!;
        expect(covered.contains(container.querySelector(".browser-placeholder"))).toBe(true);
        expect(covered.contains(approve())).toBe(false);
    });

    it("lets the keyboard leave it, to the question above the page", async () => {
        await openBox();
        expect(boxes()[0].querySelector(".modal-focus-sentinel")).toBeNull();
        expect(boxes()[0].getAttribute("aria-modal")).toBe("false");
    });

    it("comes down when the host says its prompt is over, without answering it again", async () => {
        await openBox();
        handlers.get("browser-pane-auth-settled")!({ request_ids: ["r1"] });
        await waitFor(() => expect(boxes()).toHaveLength(0));
        expect(authSubmit).not.toHaveBeenCalled();
        expect(authCancel).not.toHaveBeenCalled();
    });

    it("drops a queued prompt that is over before its turn", async () => {
        await openBox();
        handlers.get("browser-pane-auth-required")!(challenge("r2"));
        handlers.get("browser-pane-auth-settled")!({ request_ids: ["r2"] });
        fireEvent.click(Array.from(boxes()[0].querySelectorAll("button")).find((b) => b.hasAttribute("data-modal-dismiss"))!);
        await new Promise((resolve) => setTimeout(resolve, 0));
        expect(boxes()).toHaveLength(0);
        expect(authCancel.mock.calls).toEqual([["r1"]]);
    });

    it("shows a prompt the host sends again once", async () => {
        await openBox();
        handlers.get("browser-pane-auth-required")!(challenge("r1"));
        fireEvent.click(Array.from(boxes()[0].querySelectorAll("button")).find((b) => b.hasAttribute("data-modal-dismiss"))!);
        await new Promise((resolve) => setTimeout(resolve, 0));
        expect(boxes()).toHaveLength(0);
    });
});
