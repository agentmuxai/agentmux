// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * openMenuAt: a right-click menu drawn by the kit `Menu`, at the pointer. It takes the same
 * `ContextMenuItem[]` the JS context menu (`ContextMenuModel.showContextMenu`) takes, so a site changes one
 * call and its item builders stay as they are. One menu is open at a time: opening another closes the
 * first. Like the JS menu, it opens downward from the pointer (the kit's own menus open upward) and hands
 * focus back to what had it, so a menu that closes without a pick leaves the caret where it was. A menu opened on a
 * pane with a backdrop takes that pane's colours: the pane is the one the event's target is in. It has the keyboard
 * even when a web page had it (input-owner.ts), and closes the tooltips that would cover it.
 */

import { closeOpenTips } from "@/app/element/tooltip-timing";
import { closeMenuAt, menuAtOpening, setOpenMenuAt } from "@/app/util/menu-at-open";
import { render } from "solid-js/web";
import { Menu, type MenuEntry } from "./Menu";

/** The kit's rows for a `ContextMenuItem[]`: a hidden item is left out, `enabled: false` disables, `click` selects. */
export function menuEntriesFrom(items: ContextMenuItem[]): MenuEntry[] {
    return withoutStrayDividers(items
        .filter((item) => item.visible !== false)
        .map((item): MenuEntry => {
            if (item.type === "separator") return { label: "", divider: true };
            const choice = item.checked !== undefined || item.live?.().checked !== undefined;
            return {
                label: item.label ?? "",
                icon: item.icon,
                // A row that has `checked` and no type is a choice among its peers (the pane colours): a radio.
                type: item.type === "checkbox" || item.type === "radio" ? item.type : choice ? "radio" : undefined,
                // Read each time the row draws: a row with `live` follows what a pick changed while the menu stays open.
                get checked() {
                    return item.live ? item.live().checked : item.checked;
                },
                swatchColor: item.swatchColor,
                swatchBar: item.swatchBar,
                sublabel: item.sublabel,
                description: item.description,
                submenu: item.submenu?.length ? menuEntriesFrom(item.submenu) : undefined,
                get disabled() {
                    return (item.live ? item.live().enabled : item.enabled) === false;
                },
                onSelect: item.click,
                keepOpen: item.keepOpen,
                actions: item.actions?.map((a) => ({
                    label: a.label,
                    art: a.art,
                    icon: a.icon,
                    shortcut: a.shortcut,
                    disabled: a.enabled === false,
                    onSelect: a.click,
                })),
            };
        }));
}

/** No divider at the top or bottom of a menu, and never two in a row: whatever a hidden or empty group leaves behind goes. */
function withoutStrayDividers(entries: MenuEntry[]): MenuEntry[] {
    const out: MenuEntry[] = [];
    for (const entry of entries) {
        if (entry.divider && (out.length === 0 || out[out.length - 1].divider)) continue;
        out.push(entry);
    }
    if (out.length > 0 && out[out.length - 1].divider) out.pop();
    return out;
}

/**
 * Show `items` as a kit `Menu` at the pointer of `ev` (a right-click's `contextmenu` event); the arguments of
 * `showContextMenu`, so a site swaps one call. `header`: lines above the rows that say what the menu is about (or why
 * some rows are off, once); not rows.
 */
export function openMenuAt(
    items: ContextMenuItem[],
    ev: { stopPropagation(): void; clientX?: number; clientY?: number; target?: EventTarget | null },
    options?: { header?: string[] }
): void {
    ev.stopPropagation();
    const entries = menuEntriesFrom(items);
    // Before the menu this one replaces closes: what that one took from a web page is taken over, not given back.
    const giveKeysBack = entries.length > 0 ? menuAtOpening() : null;
    closeMenuAt();
    if (entries.length === 0) return;
    closeOpenTips();
    const opener = document.activeElement instanceof HTMLElement && document.activeElement !== document.body ? document.activeElement : null;
    const scope = ev.target instanceof Element ? ev.target : undefined;
    const host = document.createElement("div");
    let dispose: (() => void) | null = null;
    let closed = false;
    const close = (picked = false) => {
        // Twice is harmless, and a menu already replaced must not clear the one that replaced it.
        if (closed) return;
        closed = true;
        setOpenMenuAt(null);
        dispose?.();
        dispose = null;
        host.remove();
        // The keyboard came from a web page: it goes to the selection, not to what this document had focused behind the page.
        if (giveKeysBack) return giveKeysBack(picked);
        // After the chosen row has run: focus that fell to <body> goes back to where it was. A row that moved focus on purpose keeps it.
        queueMicrotask(() => {
            const active = document.activeElement;
            if ((active == null || active === document.body) && opener?.isConnected) opener.focus({ preventScroll: true });
        });
    };
    setOpenMenuAt(close);
    document.body.appendChild(host);
    dispose = render(
        () => (
            <Menu
                anchor={{ x: Math.round(ev.clientX ?? 0), y: Math.round(ev.clientY ?? 0) }}
                items={entries}
                scope={scope}
                alignIcons
                placement="bottom-start"
                header={options?.header?.length ? options.header.map((line) => <div>{line}</div>) : undefined}
                onClose={close}
            />
        ),
        host,
    );
}
