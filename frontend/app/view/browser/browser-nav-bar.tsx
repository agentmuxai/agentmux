// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { onCleanup, Show, type JSX } from "solid-js";
import { paneCommandFor } from "@/app/keybindings";
import { browserStartPageAtom } from "@/store/config-signals";
import { DEFAULT_BROWSER_URL } from "./browser-model";
import { closeBrowserTab } from "./browser-close-tab";
import { BrowserProfileButton, openIncognitoTab, openNewTab } from "./browser-profile-menu";
import { DownloadsButton } from "./browser-downloads-button";
import { BrowserSigninKey } from "./browser-signin-key";
import { BrowserSigninList } from "./browser-signin-list";
import { useBookmarkList, useBookmarkMenuItems, useStartPage } from "./browser-bookmarks-menu";
import { useAddressBarState, useAddressNavigation, type BrowserNavBarProps } from "./browser-nav-address";
import { useBrowserPaneShortcuts } from "./browser-nav-shortcuts";
import { AddressInput, BookmarksButton, LoadMark, NavButtons } from "./browser-nav-parts";
import { watchToolbarOrder } from "./browser-nav-order";

/**
 * Address bar + nav buttons (back/forward/reload/go). Owns the address-bar
 * text state and its two-way sync with `model.urlAtom()`, and decides
 * whether to hand a navigation to an already-created pane (via
 * `browser_pane_navigate`) or to create the pane for the first time.
 */
export function BrowserNavBar(props: BrowserNavBarProps): JSX.Element {
    const model = props.model;

    // The bar's menus stay inside the pane when they fit
    // (SPEC_BROWSER_PANE_THIN_BAR_AND_MENUS_IN_PANE_2026_10_18.md §5).
    let barRef: HTMLDivElement | undefined;
    const pane = () => barRef?.closest<HTMLElement>(".browser-view");

    const address = useAddressBarState(props);
    const nav = useAddressNavigation(props, address);

    // Home: the Home page (the start page, SPEC_BROWSER_PANE_START_PAGE), else
    // the default page (docs/specs/SPEC_BROWSER_PANE_PROFILES_MENU_2026_10_09.md §2).
    const home = () => browserStartPageAtom() || DEFAULT_BROWSER_URL;
    const goHome = () => nav.navigateTo(home());

    useBrowserPaneShortcuts(props, address, home, goHome);

    const list = useBookmarkList(model);
    const startPage = useStartPage(model);
    const bookmarkMenuItems = useBookmarkMenuItems(model, list, startPage, nav.navigateTo);

    // Re-armed each time the bar is created (controls can be hidden and shown).
    let releaseOrder = () => {};
    onCleanup(() => releaseOrder());
    const bindToolbarOrder = (grid: HTMLDivElement) => {
        // The ref can run before the grid is in the bar or before its rows exist.
        let current = () => {};
        let cancelled = false;
        releaseOrder();
        releaseOrder = () => {
            cancelled = true;
            current();
        };
        queueMicrotask(() => {
            if (cancelled || !grid.isConnected) return;
            const bar = grid.closest(".browser-nav-bar");
            if (!(bar instanceof HTMLElement)) return;
            current = watchToolbarOrder(bar, grid);
        });
    };

    return (
        <Show when={model.showControlsAtom()}>
            <div
                ref={barRef}
                class="browser-nav-bar"
                // The bar follows chrome zoom like the pane header above it, so
                // Ctrl+wheel over it zooms chrome too (store/chrome-zoom-target.ts).
                data-zoom-scope="chrome"
                // Ctrl/Cmd+Shift+N anywhere in the bar, the address bar included,
                // opens an Incognito tab, as in Chrome, not the app's new window; Ctrl/Cmd+T opens a tab
                // and Ctrl/Cmd+W closes this one.
                onKeyDown={(e) => {
                    if (e.defaultPrevented) return;
                    const command = paneCommandFor(e, "browser");
                    if (command === "browser:newIncognito") openIncognitoTab(model, home());
                    else if (command === "browser:newTab") openNewTab(model, home());
                    else if (command === "browser:closeTab") void closeBrowserTab(model);
                    else return;
                    e.preventDefault();
                    e.stopPropagation();
                }}
            >
                {/* One row in a wide pane. In a thin one the address bar, with Bookmarks
                    at its right, is the first row and the control buttons are the row
                    below. The grid areas do the visual move (browser-view.scss). The
                    child order is moved to match, without recreating the nodes, so Tab
                    starts at the address field while wrapped and a focused field stays
                    focused. Bookmarks is its own cell, just left of Profile at the right
                    end of a wide bar.
                    SPEC_BROWSER_PANE_NAV_BAR_RESPONSIVE_AND_CHROME_ZOOM_2026_10_14.md §3,
                    SPEC_BROWSER_PANE_THIN_BAR_AND_MENUS_IN_PANE_2026_10_18.md §3-§4. */}
                <div class="browser-nav-bar-grid" ref={(grid) => bindToolbarOrder(grid)}>
                    <NavButtons
                        model={model}
                        home={home}
                        goHome={goHome}
                        setCurrentAsStartPage={startPage.setCurrentAsStartPage}
                    />
                    <BookmarksButton
                        items={bookmarkMenuItems}
                        pane={pane}
                        onOpen={() => void list.loadBookmarks()}
                        bookmarksError={list.bookmarksError}
                        startPageError={startPage.startPageError}
                    />
                    <div class="browser-nav-break" aria-hidden="true" />
                    <AddressInput bar={props} address={address} nav={nav} />
                    <div class="browser-nav-group browser-nav-group--profile">
                        <LoadMark model={model} />
                        <DownloadsButton model={model} pane={pane} />
                        <BrowserSigninList blockId={model.blockId} meta={() => model.meta()} />
                        <BrowserSigninKey blockId={model.blockId} meta={() => model.meta()} />
                        <BrowserProfileButton model={model} home={home} containWithin={pane} />
                    </div>
                </div>
            </div>
        </Show>
    );
}
