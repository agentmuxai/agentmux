// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The paths of a pane's frame that blockframe.default.test.tsx leaves out: when the header is drawn,
 * the colours and the settings the frame reads, what a drag preview leaves out, the connection bar,
 * the switch-connection modal and the splitter badge. The real frame is mounted over stand-in node
 * and view models; the pieces it hands props to are probes that record them.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    modalProps: [] as {
        blockId: string;
        nodeModel: unknown;
        viewModel: unknown;
        blockRef: unknown;
        connBtnRef: unknown;
        changeConnModalOpen: () => boolean;
        setChangeConnModalOpen: (v: boolean) => void;
    }[],
    badgeProps: [] as { target: () => Element | undefined; blockId: string }[],
    conn: {} as Record<string, unknown>,
    currentTheme: "dark" as string,
    settledTheme: "dark" as string,
    pinned: [] as string[],
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: new Proxy({} as Record<string, unknown>, { get: () => async () => ({}) }),
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/util/app-api", () => ({
    getApi: () =>
        new Proxy({ listen: async () => () => {} } as Record<string, unknown>, {
            get: (t, k: string) => (k in t ? t[k] : () => false),
        }),
}));
vi.mock("@/app/store/conn-status", async (orig) => ({
    ...(await orig<Record<string, unknown>>()),
    getConnStatusAtom: (conn: string) => () => h.conn[conn] ?? null,
}));
vi.mock("@/app/store/window-appearance", async (orig) => ({
    ...(await orig<Record<string, unknown>>()),
    currentWindowTheme: () => h.currentTheme,
    settledWindowTheme: () => h.settledTheme,
}));
// The tack is Windows-only (floating-ontop.tsx); the header's choice to draw it is what is read here.
vi.mock("./floating-ontop", async (orig) => ({
    ...(await orig<Record<string, unknown>>()),
    canTackFloatingPane: (label: string | null) => label != null,
    floatingOnTopMenuItems: () => (window.location.search.includes("floating-") ? [{ label: "Always on Top", type: "checkbox" }] : []),
}));
vi.mock("@/app/store/pin-state", async (orig) => ({
    ...(await orig<Record<string, unknown>>()),
    paneIsPinned: (blockId: string) => h.pinned.includes(blockId),
}));
vi.mock("@/app/modals/conntypeahead", () => ({
    ChangeConnectionBlockModal: (p: (typeof h.modalProps)[number]) => {
        h.modalProps.push(p);
        return <div data-testid="conn-modal" />;
    },
}));
vi.mock("@/element/blockstats", async (orig) => ({
    ...(await orig<Record<string, unknown>>()),
    BlockStatsBadge: (p: { noHeader: boolean; connection?: string }) => (
        <div data-testid="stats" data-noheader={String(p.noHeader)} data-connection={p.connection ?? ""} />
    ),
}));
// The menu a right-click on the header opens: here, the rows it was handed.
const menus = vi.hoisted(() => ({ opened: [] as { label?: string; type?: string; checked?: boolean }[][] }));
vi.mock("@/app/element/ui", async (orig) => ({
    ...(await orig<Record<string, unknown>>()),
    openMenuAt: (items: { label?: string }[]) => void menus.opened.push(items),
}));
vi.mock("./titlebar", () => ({
    TitleBar: (p: { title: string }) => <div data-testid="titlebar" data-title={p.title} />,
}));
vi.mock("./pane-size-badge", () => ({
    PaneSizeBadge: (p: (typeof h.badgeProps)[number]) => {
        h.badgeProps.push(p);
        return <div data-testid="size-badge" />;
    },
}));

import { registerBlockComponentModel, unregisterBlockComponentModel } from "@/app/store/block-component-registry";
import { setFullConfigAtom } from "@/app/store/config-signals";
import { MOS, useBlockAtom } from "@/app/store/global";
import { registerPaneTab } from "@/app/store/pane-tab-registry";
import { setOpenMenuAt } from "@/app/util/menu-at-open";
import type { MuxObjUpdate } from "@/types/rpc/MuxObjUpdate";
import * as util from "@/util/util";
import { BlockFrame, computeBlockActiveBorderColor, computeBlockIdentityColor } from "./blockframe";
import { deriveInk } from "@/app/backdrop/ink";
import { contrastRatio } from "./pane-color-scheme";

registerPaneTab({
    apiVersion: 1,
    view: "term",
    label: "Terminal",
    icon: "t",
    create: () => ({ component: () => null }) as never,
    capabilities: { hueBorder: true, statsBadgeSetting: "term:showstatsbadge" },
});

let version = 0;
let nextId = 0;
function seedBlock(blockId: string, meta: Record<string, unknown>): void {
    MOS.updateMuxObject({
        updatetype: "update",
        otype: "block",
        oid: blockId,
        obj: { otype: "block", oid: blockId, version: ++version, meta } as unknown as Block,
    } as MuxObjUpdate);
}

type Over = {
    meta?: Record<string, unknown>;
    preview?: boolean;
    focused?: boolean;
    hoisted?: boolean;
    noHeader?: boolean | "absent";
    manageConnection?: boolean;
    dragging?: boolean;
    noViewModel?: boolean;
    viewIcon?: string;
    blockBg?: Record<string, unknown>;
    blockId?: string;
    /** The view's own end buttons (an agent pane's search and Messages). */
    endButtons?: number;
    /** Replaces parts of the node model (the pane count and the maximized state). */
    node?: Record<string, unknown>;
};

function setup(over: Over = {}) {
    const blockId = over.blockId ?? `bp${++nextId}`;
    seedBlock(blockId, over.meta ?? { view: "term" });
    const [focused] = createSignal(over.focused ?? true);
    const nodeModel = {
        blockId,
        isFocused: focused,
        numLeafs: () => 2,
        isMagnified: () => false,
        isEphemeral: () => false,
        blockNum: () => 3,
        toggleMagnify: () => {},
        onClose: () => {},
        isSplitterDragging: () => over.dragging ?? false,
        paneChromeHoisted: over.hoisted === undefined ? undefined : () => over.hoisted,
        isMinimized: () => false,
        canMinimize: () => true,
        isClosing: () => false,
        closingTabs: () => new Set<string>(),
        toggleMinimize: () => {},
        addEphemeralNodeToLayout: () => {},
        dragHandleRef: { current: null },
        ...over.node,
    } as never;
    const viewModel = over.noViewModel
        ? null
        : ({
              ...(over.noHeader === "absent" ? {} : { noHeader: () => over.noHeader ?? true }),
              manageConnection: over.manageConnection ? util.createSignalAtom(true) : undefined,
              viewIcon: over.viewIcon ? util.createSignalAtom(over.viewIcon) : undefined,
              blockBg: over.blockBg ? util.createSignalAtom(over.blockBg) : undefined,
              endIconButtons: over.endButtons
                  ? util.createSignalAtom(
                        Array.from({ length: over.endButtons }, (_, i) => ({ elemtype: "iconbutton", icon: "search", title: `Aux ${i}`, click: () => {} }))
                    )
                  : undefined,
              getBodyContextMenuItems: () => [],
          } as never);
    const blockRef = { current: null as HTMLDivElement | null };
    const view = render(() => (
        <BlockFrame
            nodeModel={nodeModel}
            viewModel={viewModel}
            preview={over.preview ?? false}
            blockModel={{ onClick: () => {}, onFocusCapture: () => {}, blockRef } as never}
        >
            <div class="body-child">body</div>
        </BlockFrame>
    ));
    return { blockId, view, nodeModel, viewModel, blockRef };
}

const frame = (c: HTMLElement) => c.querySelector(".block-frame-default") as HTMLElement;
const q = (c: HTMLElement, sel: string) => c.querySelector(sel);
const flush = () => new Promise((r) => setTimeout(r, 0));
const style = (c: HTMLElement) => frame(c).style;

beforeEach(() => {
    (globalThis as { ResizeObserver?: unknown }).ResizeObserver ??= class {
        observe() {}
        unobserve() {}
        disconnect() {}
    };
    h.modalProps.length = 0;
    h.badgeProps.length = 0;
    h.conn = {};
    h.currentTheme = "dark";
    h.settledTheme = "dark";
    h.pinned = [];
});
afterEach(() => {
    cleanup();
    setFullConfigAtom(null as never);
});

describe("the header", () => {
    it("is drawn when neither the host nor the view hides it, with the block's own title", () => {
        const t = setup({ noHeader: false, meta: { view: "term", "frame:title": "Build box" } });
        const header = q(t.view.container, ".block-frame-default-header");
        expect(header).not.toBeNull();
        expect(header!.textContent).toContain("Build box");
    });

    it("puts the pane's content in one scroll range and the window controls outside it", () => {
        const t = setup({ noHeader: false, meta: { view: "term", "frame:title": "Build box" } });
        const header = q(t.view.container, ".block-frame-default-header") as HTMLElement;
        const range = q(header, ".block-frame-header-scroll") as HTMLElement;
        expect(range).not.toBeNull();
        expect(q(range, ".block-frame-header-content")).not.toBeNull();
        // The window controls stay after the range, and the grip with them: the grip, then minimize (there is no pin
        // thumbtack in the header: it is a row of the pane's menu).
        expect(q(range, ".pane-grip")).toBeNull();
        const pinned = q(header, ".block-frame-end-icons") as HTMLElement;
        expect(pinned).not.toBeNull();
        expect(range.contains(pinned)).toBe(false);
        expect(q(pinned, ".block-frame-minimize")).not.toBeNull();
        expect(pinned.firstElementChild?.classList.contains("pane-grip")).toBe(true);
        expect(q(header, ".block-frame-pin")).toBeNull();
        expect(pinned.children[1]?.classList.contains("block-frame-minimize")).toBe(true);
    });

    it("keeps the Always on top tack on a floating window's header, with its window controls, and none on a docked pane", () => {
        window.history.replaceState({}, "", "/?windowLabel=floating-4");
        try {
            const floater = setup({ noHeader: false, meta: { view: "term" } });
            const header = q(floater.view.container, ".block-frame-default-header") as HTMLElement;
            const tack = q(header, ".block-frame-ontop") as HTMLElement;
            expect(tack, "a floater's control bar carries its pin").not.toBeNull();
            expect(tack.getAttribute("aria-pressed")).toBe("false");
            expect(q(header, ".block-frame-pin")).toBeNull();
            const close = q(header, ".block-frame-default-close") as HTMLElement;
            expect(tack.compareDocumentPosition(close) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
        } finally {
            window.history.replaceState({}, "", "/");
        }
        const docked = setup({ noHeader: false, meta: { view: "term" } });
        expect(q(q(docked.view.container, ".block-frame-default-header") as HTMLElement, ".block-frame-ontop")).toBeNull();
    });

    it("starts a floating window's menus with Always on Top, header and body, ahead of the view's own rows", () => {
        window.history.replaceState({}, "", "/?windowLabel=floating-4");
        try {
            const t = setup({ noHeader: false, meta: { view: "term" } });
            const header = q(t.view.container, ".block-frame-default-header") as HTMLElement;
            menus.opened.length = 0;
            fireEvent.contextMenu(header);
            expect(menus.opened[0][0].label).toBe("Always on Top");
            menus.opened.length = 0;
            fireEvent.contextMenu(q(t.view.container, ".body-child") as HTMLElement);
            expect(menus.opened[0][0].label).toBe("Always on Top");
        } finally {
            window.history.replaceState({}, "", "/");
        }
        const docked = setup({ noHeader: false, meta: { view: "term" } });
        menus.opened.length = 0;
        fireEvent.contextMenu(q(docked.view.container, ".block-frame-default-header") as HTMLElement);
        expect(menus.opened[0].some((i) => i.label === "Always on Top")).toBe(false);
    });

    it("draws no pin tack on any pane: pinning is a row of the pane's menu", () => {
        const t = setup({ noHeader: false, meta: { view: "term" } });
        const header = q(t.view.container, ".block-frame-default-header") as HTMLElement;
        expect(q(header, ".block-frame-pin")).toBeNull();
        expect(q(header, ".block-frame-minimize")).not.toBeNull();
        menus.opened.length = 0;
        fireEvent.contextMenu(header);
        expect(menus.opened[0].map((i) => i.label ?? i.type)).toContain("Pin to window tab");
    });

    it("marks a pinned pane with a passive pin, in the content range and not in the controls, and no other pane", () => {
        const plain = setup({ noHeader: false, meta: { view: "term" } });
        expect(q(plain.view.container, ".block-frame-pinned-mark")).toBeNull();
        cleanup();
        h.pinned = ["pinned-two"];
        const p = setup({ noHeader: false, meta: { view: "term" }, blockId: "pinned-two" });
        const pinnedHeader = q(p.view.container, ".block-frame-default-header") as HTMLElement;
        const mark = q(pinnedHeader, ".block-frame-pinned-mark") as HTMLElement;
        expect(mark).not.toBeNull();
        expect(q(pinnedHeader, ".block-frame-header-content")!.contains(mark)).toBe(true);
        // First in the content, so it is in view at the start of a narrow header (it scrolls with the range).
        expect(q(pinnedHeader, ".block-frame-header-content")!.firstElementChild).toBe(mark);
        expect(q(pinnedHeader, ".block-frame-end-icons")!.contains(mark)).toBe(false);
        expect(mark.tagName).toBe("SPAN");
        expect(mark.querySelector("button")).toBeNull();
        expect(q(pinnedHeader, ".block-frame-pin")).toBeNull();
    });

    it("draws none of the view's own buttons in the header: after the grip comes minimize", () => {
        const t = setup({ noHeader: false, meta: { view: "term" }, endButtons: 2 });
        const header = q(t.view.container, ".block-frame-default-header") as HTMLElement;
        // They are rows of the pane's menu (pane-action-menu.ts): the header holds the pane's own controls only.
        expect(header.querySelector('[aria-label="Aux 0"], [title="Aux 0"]')).toBeNull();
        expect(q(header, ".block-frame-btn-separator")).toBeNull();
        expect(q(header, ".block-frame-end-kept")).toBeNull();
        const grip = q(header, ".pane-grip") as HTMLElement;
        const minimize = q(header, ".block-frame-minimize") as HTMLElement;
        expect(grip.nextElementSibling).toBe(minimize);
        expect(q(header, ".block-frame-pin")).toBeNull();
    });

    it("puts the view's own buttons first in the header's right-click menu, above the shared pane items, each with its words", () => {
        menus.opened.length = 0;
        const t = setup({ noHeader: false, meta: { view: "term" }, endButtons: 2 });
        fireEvent.contextMenu(q(t.view.container, ".block-frame-default-header") as HTMLElement);
        const [menu] = menus.opened;
        expect(menu.slice(0, 3).map((i) => i.label ?? i.type)).toEqual(["Aux 0", "Aux 1", "separator"]);
        // The shared items follow them.
        expect(menu.length).toBeGreaterThan(3);
    });

    it("has no view buttons to put in the menu for a view that declares none", () => {
        menus.opened.length = 0;
        const t = setup({ noHeader: false, meta: { view: "term" } });
        fireEvent.contextMenu(q(t.view.container, ".block-frame-default-header") as HTMLElement);
        expect(menus.opened[0].some((i) => i.label === "Aux 0")).toBe(false);
    });

    it("draws no grip in a drag preview", () => {
        const t = setup({ noHeader: false, preview: true });
        expect(q(t.view.container, ".pane-grip")).toBeNull();
    });

    it("is drawn when the view says nothing about it", () => {
        const t = setup({ noHeader: "absent" });
        expect(q(t.view.container, ".block-frame-default-header")).not.toBeNull();
    });

    it("is left to the host's pane chrome when that is hoisted, whatever the view says", () => {
        const t = setup({ noHeader: false, hoisted: true });
        expect(q(t.view.container, ".block-frame-default-header")).toBeNull();
    });

    it("stays when the host's chrome is not hoisted", () => {
        const t = setup({ noHeader: false, hoisted: false });
        expect(q(t.view.container, ".block-frame-default-header")).not.toBeNull();
    });

    it("is hidden when the view hides it and the host does not", () => {
        const t = setup({ noHeader: true, hoisted: false });
        expect(q(t.view.container, ".block-frame-default-header")).toBeNull();
    });

    it("tells the stats badge whether the header is there", () => {
        const withHeader = setup({ noHeader: false });
        expect(q(withHeader.view.container, '[data-testid="stats"]')!.getAttribute("data-noheader")).toBe("false");
    });

    it("shows the tmux chip first in the pane's own header, whatever the pane labels say, so a narrow pane clips its tabs instead", () => {
        setFullConfigAtom({ settings: { "pane-labels": { enabled: false } } } as never);
        const t = setup({
            noHeader: false,
            manageConnection: true,
            meta: { view: "term", connection: "me@host", "remote:backend": "tmux" },
        });
        const header = q(t.view.container, ".block-frame-default-header") as HTMLElement;
        const chip = q(header, ".block-frame-backend-tag") as HTMLElement;
        expect(chip).not.toBeNull();
        expect(chip.textContent).toBe("tmux");
        expect(chip.querySelector(".ui-tag")?.getAttribute("title")).toContain("tmux");
        expect(chip.nextElementSibling?.classList.contains("block-frame-default-header-iconview")).toBe(true);
    });

    it("shows no tmux chip for a pane whose durable session the helper holds", () => {
        const t = setup({ noHeader: false, meta: { view: "term", "remote:backend": "helper" } });
        expect(q(t.view.container, ".block-frame-backend-tag")).toBeNull();
    });
});

describe("the header's text tooltip and a pane's menu", () => {
    afterEach(() => setOpenMenuAt(null));
    const shown = () => document.querySelector(".anchored-popover--tooltip")?.textContent ?? "";
    const header = () => {
        const t = setup({ noHeader: false, meta: { view: "term", "frame:text": "user@host:~" } });
        return q(t.view.container, ".block-frame-default-header") as HTMLElement;
    };

    it("goes when a menu opens, and stays away while the pointer rests there", () => {
        const el = header();
        fireEvent.mouseEnter(el);
        expect(shown()).toContain("user@host:~");
        setOpenMenuAt(() => {});
        expect(shown()).toBe("");
        setOpenMenuAt(null);
        expect(shown()).toBe("");
        fireEvent.mouseLeave(el);
        fireEvent.mouseEnter(el);
        expect(shown()).toContain("user@host:~");
    });

    it("does not show while a menu is open, however the pointer comes back", () => {
        const el = header();
        setOpenMenuAt(() => {});
        fireEvent.mouseEnter(el);
        fireEvent.mouseLeave(el);
        fireEvent.mouseEnter(el);
        expect(shown()).toBe("");
    });
});

describe("the stats badge", () => {
    it("follows the terminal setting for a terminal, and is dropped when it is off", () => {
        setFullConfigAtom({ settings: { "term:showstatsbadge": false } } as never);
        const off = setup();
        expect(q(off.view.container, '[data-testid="stats"]')).toBeNull();
        cleanup();
        setFullConfigAtom({ settings: { "term:showstatsbadge": true } } as never);
        expect(q(setup().view.container, '[data-testid="stats"]')).not.toBeNull();
    });

    it("stays for a view with no such setting, whatever the terminal's is", () => {
        setFullConfigAtom({ settings: { "term:showstatsbadge": false } } as never);
        const t = setup({ meta: { view: "web" } });
        expect(q(t.view.container, '[data-testid="stats"]')).not.toBeNull();
    });

    it("measures a remote shell only for a terminal", () => {
        const term = setup({ meta: { view: "term", connection: "me@host" } });
        expect(q(term.view.container, '[data-testid="stats"]')!.getAttribute("data-connection")).toBe("me@host");
        cleanup();
        const other = setup({ meta: { view: "web", connection: "me@host" } });
        expect(q(other.view.container, '[data-testid="stats"]')!.getAttribute("data-connection")).toBe("");
    });
});

describe("the colours", () => {
    const hue = { view: "term", "frame:hue": 210 };

    it("a drag preview carries no agent colour and no identity colour", () => {
        const t = setup({ preview: true, meta: hue });
        const el = frame(t.view.container);
        expect(el.classList.contains("has-agent-color")).toBe(false);
        expect(style(t.view.container).getPropertyValue("--block-agent-color")).toBe("transparent");
        expect(style(t.view.container).getPropertyValue("--block-identity-color")).toBe("");
    });

    it("a view without the hue border takes none, however the block is coloured", () => {
        const t = setup({ meta: { view: "web", "frame:hue": 210, "frame:activebordercolor": "#ff8800" } });
        expect(frame(t.view.container).classList.contains("has-agent-color")).toBe(false);
        expect(style(t.view.container).getPropertyValue("--block-agent-color")).toBe("transparent");
    });

    it("a colour that would not show as a ring is not taken", () => {
        const t = setup({ meta: { view: "term", "frame:activebordercolor": "transparent" } });
        expect(frame(t.view.container).classList.contains("has-agent-color")).toBe(false);
        expect(style(t.view.container).getPropertyValue("--block-agent-color")).toBe("transparent");
    });

    it("the border colour and the identity colour follow the theme", () => {
        const meta = hue as never;
        const dark = computeBlockActiveBorderColor(meta, false);
        const light = computeBlockActiveBorderColor(meta, true);
        expect(light).not.toBe(dark);
        const darkPane = setup({ meta: hue });
        expect(style(darkPane.view.container).getPropertyValue("--block-agent-color")).toBe(dark);
        expect(style(darkPane.view.container).getPropertyValue("--block-identity-color")).toBe(
            computeBlockIdentityColor(meta, false)
        );
        cleanup();
        h.currentTheme = "omarchy-white";
        h.settledTheme = "omarchy-white";
        const lightPane = setup({ meta: hue });
        expect(style(lightPane.view.container).getPropertyValue("--block-agent-color")).toBe(light);
        expect(computeBlockIdentityColor(meta, true)).not.toBe(computeBlockIdentityColor(meta, false));
        expect(style(lightPane.view.container).getPropertyValue("--block-identity-color")).toBe(
            computeBlockIdentityColor(meta, true)
        );
    });

    it("a header follows the click's chosen theme before it settles, so its view icon recolours in the first frame", () => {
        h.currentTheme = "omarchy-white";
        h.settledTheme = "omarchy-anduril-bluechip";
        const t = setup({ noHeader: false, meta: { view: "term" } });
        const header = q(t.view.container, ".block-frame-default-header") as HTMLElement;
        expect(q(header, ".block-frame-view-icon")).not.toBeNull();
        expect(header.getAttribute("style") ?? "").toContain("block-bg-solid-color");
    });
});

describe("the identity colour inside a backdrop", () => {
    // The agent pane's working-status text, spinner and progress bar read it (`var(--block-identity-color)`).
    const base = { view: "agent", "frame:hue": 270 };
    const identityOf = (meta: Record<string, unknown>) => {
        const t = setup({ meta });
        const value = style(t.view.container).getPropertyValue("--block-identity-color");
        cleanup();
        return value;
    };
    const pick = (hex: string) => ({ ...base, backdrop: { kind: "color", hex, polarity: "follow", version: 1 } });
    const layersOf = (hex: string) => Object.values(deriveInk(hex).surfaces);

    it("is as it was with no backdrop", () => {
        expect(identityOf(base)).toBe(computeBlockIdentityColor(base as never, false));
    });

    it.each(["#ffffff", "#fff6b0", "#e8f4ff"])("reads on a light backdrop (%s): moved in lightness until it clears 4.5:1 on every layer", (hex) => {
        const own = computeBlockIdentityColor(base as never, false)!;
        const inside = identityOf(pick(hex));
        expect(inside).not.toBe(own);
        for (const layer of layersOf(hex)) expect(contrastRatio(inside, layer), `${inside} on ${layer}`).toBeGreaterThanOrEqual(4.5);
    });

    it.each(["#000000", "#101820", "#1b1b2f"])("is left as it was on a dark backdrop (%s) where it already reads", (hex) => {
        const own = computeBlockIdentityColor(base as never, false)!;
        expect(identityOf(pick(hex))).toBe(own);
    });
});

describe("the header of a pane with a backdrop", () => {
    const base = { view: "agent", "frame:hue": 270 };
    const headerOf = (meta: Record<string, unknown>) => {
        const t = setup({ meta, noHeader: false });
        const el = t.view.container.querySelector<HTMLElement>('[data-role="block-header"]');
        const out = el ? { bg: el.style.backgroundColor, color: el.style.color } : undefined;
        cleanup();
        return out;
    };

    it("takes the pane's surface and ink, not the identity tint", () => {
        const plain = headerOf(base);
        const inside = headerOf({ ...base, backdrop: { kind: "color", hex: "#fff6b0", polarity: "follow", version: 1 } });
        expect(inside).toEqual({ bg: "var(--block-bg-solid-color)", color: "var(--main-text-color)" });
        expect(plain?.bg).not.toBe("var(--block-bg-solid-color)");
    });
});

describe("a drag preview", () => {
    it("is lit as focused whether or not the pane is, and is not interactive", () => {
        const t = setup({ preview: true, focused: false });
        const el = frame(t.view.container);
        expect(el.classList.contains("block-focused")).toBe(true);
        expect((el as HTMLElement & { inert?: boolean }).inert).toBe(true);
        cleanup();
        const live = setup({ focused: false });
        expect(frame(live.view.container).classList.contains("block-focused")).toBe(false);
        expect(!!(frame(live.view.container) as HTMLElement & { inert?: boolean }).inert).toBe(false);
    });

    it("shows the view's own icon", () => {
        const t = setup({ preview: true, viewIcon: "rocket" });
        expect(q(t.view.container, ".block-frame-preview .block-frame-view-icon i")!.className).toContain("rocket");
    });

    it("takes no background", () => {
        const bg = { bg: "#123456", "bg:opacity": 0.5 };
        const t = setup({ preview: true, blockBg: bg });
        expect(q(t.view.container, ".block-frame-default-inner")!.getAttribute("style")).toBeNull();
    });

    it("draws no connection bar, even over a lost connection", () => {
        h.conn["me@host"] = { connection: "me@host", status: "error", hasconnected: true, error: "x" };
        const t = setup({ preview: true, meta: { view: "term", connection: "me@host" } });
        expect(q(t.view.container, ".connstatus-overlay")).toBeNull();
    });

    it("draws no splitter badge, even during a drag", () => {
        const t = setup({ preview: true, dragging: true });
        expect(q(t.view.container, '[data-testid="size-badge"]')).toBeNull();
    });

    it("never shows the switch-connection modal, even with its flag set", async () => {
        const t = setup({ preview: true, manageConnection: true });
        const flag = useBlockAtom(t.blockId, "changeConn", () =>
            util.createSignalAtom(false)
        ) as util.SignalAtom<boolean>;
        flag._set(true);
        await flush();
        expect(q(t.view.container, '[data-testid="conn-modal"]')).toBeNull();
    });
});

describe("the body's background", () => {
    it("comes from the view's own background", () => {
        const t = setup({ blockBg: { bg: "#123456", "bg:opacity": 0.5 } });
        const inner = q(t.view.container, ".block-frame-default-inner") as HTMLElement;
        expect(inner.style.background).toContain("rgb(18, 52, 86)");
        expect(inner.style.opacity).toBe("0.5");
    });

    it("is none when the view has none", () => {
        const t = setup();
        expect(q(t.view.container, ".block-frame-default-inner")!.getAttribute("style")).toBeNull();
    });
});

describe("the title bar", () => {
    it("carries the pane's own title", () => {
        const t = setup({ meta: { view: "term", "pane-title": "Pinned title" } });
        expect(q(t.view.container, '[data-testid="titlebar"]')!.getAttribute("data-title")).toBe("Pinned title");
    });

    it("has no title of its own when the pane is not given one", () => {
        const t = setup({ meta: { view: "term", "display:name": "Build box" } });
        expect(q(t.view.container, '[data-testid="titlebar"]')!.getAttribute("data-title")).toBe("");
    });
});

describe("the connection bar", () => {
    const lost = { connection: "me@host", status: "disconnected", hasconnected: true, error: null };

    it("shows over a pane whose connection is gone", () => {
        h.conn["me@host"] = lost;
        const t = setup({ meta: { view: "term", connection: "me@host" } });
        expect(q(t.view.container, ".connstatus-overlay")!.textContent).toContain('Disconnected from "me@host"');
    });

    it("is not drawn for a pane the view has no model for", () => {
        h.conn["me@host"] = lost;
        const t = setup({ noViewModel: true, meta: { view: "term", connection: "me@host" } });
        expect(q(t.view.container, ".connstatus-overlay")).toBeNull();
    });

    it("is not drawn for a connection that is up", () => {
        h.conn["me@host"] = { ...lost, status: "connected" };
        const t = setup({ meta: { view: "term", connection: "me@host" } });
        expect(q(t.view.container, ".connstatus-overlay")).toBeNull();
    });
});

describe("the switch-connection modal", () => {
    function open(t: ReturnType<typeof setup>) {
        const flag = useBlockAtom(t.blockId, "changeConn", () =>
            util.createSignalAtom(false)
        ) as util.SignalAtom<boolean>;
        flag._set(true);
        return flag;
    }

    it("is given the frame's own parts, and closes through the flag", async () => {
        const t = setup({ manageConnection: true });
        expect(q(t.view.container, '[data-testid="conn-modal"]')).toBeNull();
        const flag = open(t);
        await flush();
        expect(q(t.view.container, '[data-testid="conn-modal"]')).not.toBeNull();
        const p = h.modalProps.at(-1);
        expect(p.blockId).toBe(t.blockId);
        expect(p.nodeModel).toBe(t.nodeModel);
        expect(p.viewModel).toBe(t.viewModel);
        expect(p.blockRef).toBe(t.blockRef);
        expect(p.changeConnModalOpen()).toBe(true);
        p.setChangeConnModalOpen(false);
        await flush();
        expect(flag()).toBe(false);
        expect(q(t.view.container, '[data-testid="conn-modal"]')).toBeNull();
    });

    it("anchors on the one holder the block keeps for its connection button", async () => {
        const t = setup({ manageConnection: true });
        open(t);
        await flush();
        const holder = h.modalProps.at(-1).connBtnRef;
        const kept = useBlockAtom(t.blockId, "connBtnRef", () => () => {
            throw new Error("the frame should have made it");
        })();
        expect(kept).toBe(holder);
    });

    it("is not drawn for a pane with no view model", async () => {
        const t = setup({ noViewModel: true });
        open(t);
        await flush();
        expect(q(t.view.container, '[data-testid="conn-modal"]')).toBeNull();
    });
});

describe("the splitter badge", () => {
    it("measures the frame, for its own block, while a splitter is dragged", () => {
        const t = setup({ dragging: true });
        expect(q(t.view.container, '[data-testid="size-badge"]')).not.toBeNull();
        const p = h.badgeProps.at(-1);
        expect(p.blockId).toBe(t.blockId);
        expect(p.target()).toBe(frame(t.view.container));
    });
});

describe("the block's component model", () => {
    it("is left as the view had it for a pane the frame does not manage", () => {
        const bcm: { openSwitchConnection: null | (() => void) } = { openSwitchConnection: null };
        registerBlockComponentModel("bp-fixed", bcm as never);
        setup({ blockId: "bp-fixed" });
        expect(bcm.openSwitchConnection).toBeNull();
        unregisterBlockComponentModel("bp-fixed");
    });
});

describe("Maximize on a lone pane", () => {
    const maximizeOf = (node: Record<string, unknown>) => {
        const t = setup({ noHeader: false, node });
        return q(t.view.container, ".block-frame-magnify");
    };

    it("is drawn when the tab has more than one pane", () => {
        expect(maximizeOf({ numLeafs: () => 2 })).not.toBeNull();
    });

    it("is left out when the tab has one pane", () => {
        expect(maximizeOf({ numLeafs: () => 1 })).toBeNull();
    });

    it("keeps Restore for a magnified pane, whatever the count", () => {
        expect(maximizeOf({ numLeafs: () => 1, isMagnified: () => true })).not.toBeNull();
    });
});
