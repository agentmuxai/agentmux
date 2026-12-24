// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The structure browser-view.scss's two layouts depend on: one grid holding the
 * navigation buttons, the address bar and Profile, in a bar that follows chrome
 * zoom. There is no Go button; Enter submits.
 * jsdom does no layout, container queries or `zoom`; the layouts themselves are
 * checked live (SPEC_BROWSER_PANE_NAV_BAR_RESPONSIVE_AND_CHROME_ZOOM_2026_10_14.md §6).
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";

const menu = vi.hoisted(() => ({ show: vi.fn() }));
vi.mock("@/app/element/ui/open-menu-at", async (original) => ({ ...(await original<typeof import("@/app/element/ui/open-menu-at")>()), openMenuAt: menu.show }));

import { isOverChrome } from "@/app/store/chrome-zoom-target";
import { makeTestHostApi } from "@/app/host/test-host";
import { BrowserNavBar } from "./browser-nav-bar";
import type { BrowserViewModel } from "./browser-model";

afterEach(() => {
    cleanup();
    menu.show.mockClear();
});

function renderBar(opts: { loading?: () => boolean; reload?: () => Promise<void>; stop?: () => Promise<void> } = {}) {
    window.api = makeTestHostApi({
        browserPanes: {
            reload: opts.reload ?? (() => Promise.resolve()),
            stop: opts.stop ?? (() => Promise.resolve()),
        } as unknown as AppApi["browserPanes"],
    });
    const model = {
        loadingAtom: opts.loading ?? (() => false),
        answeringAtom: () => false,
        blockId: "block-1",
        urlAtom: () => "https://example.com/",
        titleAtom: () => "Example",
        faviconUrlAtom: () => "",
        showControlsAtom: () => true,
        pastDownloadsAtom: () => [],
        canGoBackAtom: () => false,
        canGoForwardAtom: () => false,
        meta: () => ({}),
        navigate: () => {},
        goBack: () => {},
        goForward: () => {},
        onError: () => {},
    } as unknown as BrowserViewModel;
    const { container } = render(() => (
        <BrowserNavBar
            model={model}
            windowLabel="main"
            diag={() => {}}
            paneCreated={() => false}
            createPane={async () => {}}
        />
    ));
    return container.querySelector<HTMLElement>(".browser-nav-bar")!;
}

const titles = (el: Element) => [...el.querySelectorAll<HTMLElement>(":scope > *")].map((c) => c.getAttribute("title") ?? c.getAttribute("aria-label") ?? c.className);

describe("BrowserNavBar layout structure", () => {
    it("is a chrome-zoom scope, so Ctrl+wheel over it zooms chrome", () => {
        const bar = renderBar();
        expect(bar.dataset.zoomScope).toBe("chrome");
        expect(isOverChrome(bar.querySelector<HTMLElement>(".browser-address-bar")!)).toBe(true);
    });

    it("holds the navigation buttons, Bookmarks, the thin layout's line, the address bar and Profile in one grid, with no Go button", () => {
        const bar = renderBar();
        const grid = bar.querySelector(":scope > .browser-nav-bar-grid")!;
        expect(grid).toBeTruthy();
        const children = [...grid.children].map((c) => c.classList[c.classList.length - 1]);
        // Source order, the Tab order of a wide bar. jsdom gives the bar no width, so the
        // reorder waits. A thin bar moves the address field first (browser-nav-order.ts).
        expect(children).toEqual([
            "browser-nav-group--nav",
            "browser-nav-group--bookmarks",
            "browser-nav-break",
            "browser-address-wrap",
            "browser-nav-group--profile",
        ]);
        expect(grid.querySelector(".browser-nav-break")!.getAttribute("aria-hidden")).toBe("true");
        expect(bar.querySelector('[title="Go"]')).toBeNull();
        expect(grid.querySelector(".browser-address-wrap > input.browser-address-bar")).toBeTruthy();
    });

    it("puts Back, Forward, Reload and Home in the nav group, Bookmarks in its own cell and Profile, after the loading mark's slot, on the right", () => {
        const bar = renderBar();
        const nav = bar.querySelector(".browser-nav-group--nav")!;
        expect(titles(nav).slice(0, 3)).toEqual(["Back", "Forward", "Reload"]);
        expect(nav.children).toHaveLength(4); // and Home
        expect(bar.querySelector('.browser-nav-group--bookmarks [title="Bookmarks"]')).toBeTruthy();
        const profile = bar.querySelector(".browser-nav-group--profile")!;
        // The sign-in list's hidden anchor (display: none) takes no place in the row.
        // The loading mark's slot is always there, so the bar does not shift while a page loads.
        expect([...profile.children].filter((c) => !c.classList.contains("browser-signin-list-anchor") && !c.classList.contains("browser-load-mark"))).toHaveLength(1);
        expect(profile.querySelector(".browser-load-mark")).toBeTruthy();
        expect(profile.querySelector(".browser-profile-btn")).toBeTruthy();
    });
});

describe("the Reload / Stop button", () => {
    const button = (bar: Element) => bar.querySelector<HTMLButtonElement>('[data-testid="browser-reload-stop"]')!;

    it("is Reload while the page is idle, and a press reloads", () => {
        const reload = vi.fn(() => Promise.resolve());
        const stop = vi.fn(() => Promise.resolve());
        const bar = renderBar({ reload, stop });
        const b = button(bar);
        expect(b.textContent).toBe("↻");
        expect(b.getAttribute("title")).toBe("Reload");
        expect(b.getAttribute("aria-label")).toBe("Reload");
        fireEvent.click(b);
        expect(reload).toHaveBeenCalledWith("block-1");
        expect(stop).not.toHaveBeenCalled();
    });

    it("is Stop while the page loads, and a press stops the load instead of reloading", () => {
        const reload = vi.fn(() => Promise.resolve());
        const stop = vi.fn(() => Promise.resolve());
        const bar = renderBar({ loading: () => true, reload, stop });
        const b = button(bar);
        expect(b.textContent).toBe("✕");
        expect(b.getAttribute("title")).toBe("Stop loading");
        expect(b.getAttribute("aria-label")).toBe("Stop loading");
        fireEvent.click(b);
        expect(stop).toHaveBeenCalledWith("block-1");
        expect(reload).not.toHaveBeenCalled();
    });

    it("goes back to Reload, with its tooltip and name, when the load ends", () => {
        const [loading, setLoading] = createSignal(true);
        const bar = renderBar({ loading });
        const b = button(bar);
        expect(b.getAttribute("aria-label")).toBe("Stop loading");
        setLoading(false);
        expect(b.textContent).toBe("↻");
        expect(b.getAttribute("title")).toBe("Reload");
        expect(b.getAttribute("aria-label")).toBe("Reload");
    });
});

describe("the Home and Bookmarks icons", () => {
    it("are outlines, not Font Awesome's solid glyphs", () => {
        const bar = renderBar();
        const home = bar.querySelector('[data-testid="browser-home"]')!;
        const bookmarks = bar.querySelector('.browser-nav-group--bookmarks button[title="Bookmarks"]')!;
        for (const el of [home, bookmarks]) {
            const svg = el.querySelector("svg")!;
            expect(svg.getAttribute("fill")).toBe("none");
            expect(svg.getAttribute("stroke")).toBe("currentColor");
            expect(el.querySelector(".fa-solid")).toBeNull();
        }
    });

    it("open a right-click menu on Home that offers to make this page the Home page", () => {
        const home = renderBar().querySelector('[data-testid="browser-home"]')!;
        fireEvent.contextMenu(home);
        expect(menu.show).toHaveBeenCalledTimes(1);
        const items = menu.show.mock.calls[0][0] as ContextMenuItem[];
        expect(items.map((i) => i.label)).toEqual(["Set this page as Home"]);
    });

    it("keep Home's tooltip and accessible name", () => {
        const home = renderBar().querySelector('[data-testid="browser-home"]')!;
        expect(home.getAttribute("title")).toMatch(/^Home: /);
        expect(home.getAttribute("aria-label")).toMatch(/^Home: /);
    });
});

describe("the Profile and Bookmarks menus", () => {
    const menuRows = () => [...document.querySelectorAll('[role="menu"] [role="menuitem"]')] as HTMLElement[];

    it("open the kit Menu: the Profile menu names who this tab is, marks Personal as the current one and keeps its shortcut", () => {
        const bar = renderBar();
        fireEvent.click(bar.querySelector(".browser-profile-btn")!);
        const rows = menuRows();
        expect(rows[0].classList.contains("browser-profile-header")).toBe(true);
        expect(rows[0].querySelector(".label")?.textContent).toBe("PersonalYour saved sign-ins");
        expect(rows.map((r) => r.querySelector(".label")?.firstChild?.textContent)).toEqual([
            "Personal",
            "Open new Incognito tab",
            "Personal",
            "New profile…",
            "Manage profiles…",
        ]);
        expect(rows[2].querySelector(".browser-profile-current")?.getAttribute("aria-label")).toBe("this tab");
        expect(rows[0].querySelector(".browser-profile-current")).toBeNull();
        expect(rows[1].querySelector(".menu-item-shortcut")).not.toBeNull();
    });

    it("open the kit Menu: the Bookmarks menu offers to bookmark the page, and says there are none yet", () => {
        const bar = renderBar();
        fireEvent.click(bar.querySelector('.browser-nav-group--bookmarks button[title="Bookmarks"]')!);
        expect(menuRows().map((r) => r.querySelector(".label")?.textContent)).toEqual(
            expect.arrayContaining(["Set as Home Page", "Bookmark This Page"]),
        );
    });
});

describe("the toolbar's grid areas", () => {
    const scss = readFileSync(resolve(process.cwd(), "frontend/app/view/browser/browser-view.scss"), "utf8");

    it("keeps Bookmarks just left of Profile in the single row, and at the right of the address bar when it has its own row", () => {
        const wide = scss.match(/grid-template-areas:\s*"([^"]+)";/)![1].split(/\s+/);
        expect(wide).toEqual(["nav", "address", "bookmarks", "profile"]);
        const thinAreas = scss.match(/@container[^{]*\{[\s\S]*?grid-template-areas:([^;]+);/)![1];
        const rows = [...thinAreas.matchAll(/"([^"]+)"/g)].map((m) => m[1].split(/\s+/));
        // The address bar with Bookmarks on its row, a line, then the buttons (Profile over the last two
        // columns, so the last one is only as wide as Bookmarks, above Profile's right edge).
        expect(rows).toEqual([
            ["address", "address", "address", "bookmarks"],
            ["break", "break", "break", "break"],
            ["nav", ".", "profile", "profile"],
        ]);
        const thin = scss.split("@container browser-nav")[1];
        expect(thin).toMatch(/reading-flow:\s*grid-rows/);
        expect(scss.split("@container browser-nav")[0]).not.toMatch(/reading-flow/);
    });

    it("takes the grid gap back at the address bar's right, so it meets Bookmarks in both layouts", () => {
        const wrap = scss.match(/\.browser-address-wrap\s*\{([^}]*)\}/)![1];
        expect(wrap).toMatch(/margin-inline-end:\s*calc\(-1 \* var\(--space-1\)\)/);
        // No Bookmarks alignment in the thin layout that would leave the button short of its column's edge.
        expect(scss).not.toMatch(/\.browser-nav-group--bookmarks\s*\{[^}]*justify-self/);
    });
});

describe("isOverChrome", () => {
    it.each([
        ["window-header", '<div class="window-header"><span></span></div>'],
        ["status-bar", '<div class="status-bar"><span></span></div>'],
        ["pane header", '<div class="block-frame-default-header"><span></span></div>'],
        ["chrome zoom scope", '<div data-zoom-scope="chrome"><span></span></div>'],
    ])("is true inside the %s", (_name, html) => {
        const host = document.createElement("div");
        host.innerHTML = html;
        document.body.append(host);
        expect(isOverChrome(host.querySelector("span")!)).toBe(true);
        host.remove();
    });

    it("is false in pane content", () => {
        const el = document.createElement("div");
        el.dataset.blockid = "b";
        document.body.append(el);
        expect(isOverChrome(el)).toBe(false);
        el.remove();
    });
});
