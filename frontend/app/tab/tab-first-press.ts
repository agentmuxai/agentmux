// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * macOS: the first press on a window that is not in front only brings it forward, so that a click meant for the window
 * presses nothing in it. A tab is the exception, as in Chrome: it is picked, and dragged, with that same press; its
 * close button is not, so a click that was only to bring the window forward closes nothing. The
 * host answers macOS for the page before the page hears of the press (`ui_tasks/first_press.rs`), so it has to know
 * beforehand where the tabs are. It takes what it was told only for a page of the same size.
 */

import { createEffect, on, onCleanup, onMount, type Accessor } from "solid-js";
import { MEASURE_REVEAL, measureTask } from "@/app/element/measure-scheduler";
import { windowModalOpen } from "@/app/element/window-modals";
import { getApi, modalOpen } from "@/store/global";
import { isMacOS } from "@/util/platformutil";
import { tabWrapperRefs } from "./tabbar-dnd";

type Area = [left: number, top: number, width: number, height: number];

/** Where the tabs `tabIds` are on the page, as far as `strip` shows them, each up to its close button. */
function shownTabs(strip: HTMLElement, tabIds: string[]): Area[] {
    const box = strip.getBoundingClientRect();
    return tabIds.flatMap((id): Area[] => {
        const el = tabWrapperRefs.get(id);
        if (!el) return [];
        const tab = el.getBoundingClientRect();
        // It has its place also while it is not shown.
        const close = el.querySelector(".ui-close")?.getBoundingClientRect();
        const end = close && close.width > 0 ? Math.min(close.left, tab.right) : tab.right;
        const left = Math.max(tab.left, box.left);
        const width = Math.min(end, box.right) - left;
        return width > 0 && tab.height > 0 ? [[left, tab.top, width, tab.height]] : [];
    });
}

/** Keeps the host told where the tabs of this window's strip are. Call during the strip's setup. */
export function useFirstPressOnTabs(strip: () => HTMLElement | undefined, tabIds: Accessor<string[]>): void {
    if (!isMacOS()) return;
    const windowLabel = new URLSearchParams(window.location.search).get("windowLabel") || "main";
    let told = "";

    const tell = (tabs: Area[]) => {
        const areas = { width: window.innerWidth, height: window.innerHeight, tabs };
        const now = JSON.stringify(areas);
        if (now === told) return;
        told = now;
        getApi()
            .windows.setTabAreas(windowLabel, areas)
            .catch((e) => {
                if (told === now) told = "";
                console.warn("[tab-first-press] the host doesn't know where the tabs are", e);
            });
    };

    onMount(() => {
        const box = strip();
        if (!box) return;
        const covered = () => modalOpen() || windowModalOpen();
        const look = measureTask(MEASURE_REVEAL, () => {
            watchSizes();
            tell(covered() ? [] : shownTabs(box, tabIds()));
        });
        createEffect(on([tabIds, covered], () => look.request()));
        // The strip's own size also changes with the window's zoom, and a tab's with its name, which can come from
        // elsewhere while the window is in the back. Tabs that slide or grow are looked at when they are there. And once
        // more as the window goes to the back, which is when it matters.
        const sizes = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(() => look.request());
        const watched = new Set<Element>();
        const watchSizes = () => {
            const now = new Set<Element>([box, ...tabIds().flatMap((id) => tabWrapperRefs.get(id) ?? [])]);
            for (const el of watched) if (!now.has(el)) (sizes?.unobserve(el), watched.delete(el));
            for (const el of now) if (!watched.has(el)) (sizes?.observe(el), watched.add(el));
        };
        const onStrip = ["scroll", "transitionend"];
        const onWindow = ["resize", "blur"];
        for (const event of onStrip) box.addEventListener(event, look.request, { passive: true });
        for (const event of onWindow) window.addEventListener(event, look.request);
        onCleanup(() => {
            look.cancel();
            sizes?.disconnect();
            for (const event of onStrip) box.removeEventListener(event, look.request);
            for (const event of onWindow) window.removeEventListener(event, look.request);
            tell([]);
        });
    });
}
