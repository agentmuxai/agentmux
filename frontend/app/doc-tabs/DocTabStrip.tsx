// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The document-tab strip: a pane's documents, drawn with the shared
 * `PaneTabStrip`, under the pane header. The Editor and Media both draw
 * theirs with it, each from its `DocTabsModel`.
 * docs/specs/SPEC_DOCUMENT_TABS_2026_10_02.md §4.1,
 * docs/specs/PLAN_EDITOR_ON_SHARED_DOC_TABS_2026_10_10.md.
 *
 * Tabs drag as document tabs (`PaneTabStrip`'s `docDrag`): their own drag
 * kind, which never tears off into a window. Dropped on another tab of the
 * strip, a tab moves there; reorder by keys still works
 * (Ctrl+Shift+PageUp/PageDown). A tab of another pane of the same type
 * dropped on one of these moves into this pane, beside it (doc-tab-hosts.ts).
 * docs/reports/REPORT_DOC_TAB_DRAG_AND_DROP_2026_10_09.md.
 */

import { registerContextMenuRegion } from "@/app/block/context-menu-region";
import type { PaneMenuSection } from "@/app/block/pane-actions";
import { PaneTabStrip } from "@/app/element/PaneTabStrip";
import { t as translate } from "@/app/i18n/i18n";
import { onCleanup, onMount, Show, type JSX } from "solid-js";
import type { DocTab } from "./doc-tabs";
import type { DocTabsModel } from "./doc-tabs-controller";
import { dropDocTab } from "./doc-tab-hosts";
import { moveDocTabToNewPane } from "./doc-tab-new-pane";
import "./doc-tabs.scss";
import { keyLabel } from "@/app/keybindings";
import { MENU_ICON } from "@/app/util/menu-icons";
import { writeText } from "@/util/clipboard";

/** Every section of the pane menu: a tab's menu has none of them, only its own items. */
const PANE_MENU_SECTIONS: PaneMenuSection[] = ["viewItems", "clipboard", "split", "magnify", "close", "inspect"];

/**
 * A right-click on a tab shows the tab's menu and nothing else (blockframe's body
 * menu reads the region): the pane's own items (`own`), then the strip's; the pane
 * body's items and the pane's actions are left out, they have their own menus. The
 * tab is noted as the click starts, so the items, built a moment later, act on
 * it. A right-click on the strip with no tab under it keeps the pane menu as it was.
 * Returns the strip row's `ref`.
 */
function tabMenuBinder<P>(
    ctl: DocTabsModel<P>,
    blockId: string,
    own: (tab: DocTab<P>) => ContextMenuItem[],
    pathOf?: (tab: DocTab<P>) => string | undefined
): (el: HTMLDivElement) => void {
    let rightClicked: string | null = null;
    const noteTab = (e: MouseEvent) => {
        rightClicked = (e.target as Element | null)?.closest?.("[data-tab-id]")?.getAttribute("data-tab-id") ?? null;
    };
    const tabMenu = (): ContextMenuItem[] => {
        const id = rightClicked;
        const tabs = ctl.tabs();
        const at = id ? tabs.findIndex((t) => t.id === id) : -1;
        const tab = tabs[at];
        if (!id || !tab) return [];
        const path = pathOf?.(tab);
        return [
            ...own(tab),
            { label: tab.pinned ? translate("docTabs.unpinTab") : translate("docTabs.pinTab"), icon: tab.pinned ? MENU_ICON.unpin : MENU_ICON.pin, click: () => ctl.pin(id, !tab.pinned) },
            ...(path ? [{ label: translate("docTabs.copyPath"), icon: MENU_ICON.copy, click: () => void writeText(path).catch(() => {}) }] : []),
            { label: translate("docTabs.moveToNewPane"), icon: MENU_ICON.open, click: () => void moveDocTabToNewPane(blockId, id, blockId, "right") },
            { type: "separator" as const },
            { label: translate("tabItem.closeTip"), icon: MENU_ICON.close, click: () => void ctl.close(id) },
            // Pinned tabs stay, so a pane with only pinned others has nothing for these to close.
            {
                label: translate("docTabs.closeOthers"),
                enabled: tabs.some((t) => t.id !== id && !t.pinned),
                click: () => ctl.closeOthers(id),
            },
            {
                label: translate("docTabs.closeToRight"),
                enabled: tabs.slice(at + 1).some((t) => !t.pinned),
                click: () => ctl.closeToRight(id),
            },
        ];
    };
    return (el) => {
        onMount(() => {
            el.addEventListener("contextmenu", noteTab, true);
            const off = registerContextMenuRegion(el, {
                items: tabMenu,
                omit: () => (rightClicked && ctl.tabs().some((t) => t.id === rightClicked) ? PANE_MENU_SECTIONS : []),
            });
            onCleanup(() => {
                el.removeEventListener("contextmenu", noteTab, true);
                off();
            });
        });
    };
}

export function DocTabStrip<P>(props: {
    ctl: DocTabsModel<P>;
    /** Tooltip per tab (a full path); the title when omitted. */
    tooltipOf?: (tab: DocTab<P>) => string;
    /** No tooltip for this tab now: its label is a text box (`renderLabel`). */
    tooltipOff?: (tab: DocTab<P>) => boolean;
    addTitle?: string;
    /** The pane type ("media"): tabs move only between panes of one type. */
    docType: string;
    /** The block whose tabs these are. */
    blockId: string;
    /** Whether a tab can be dragged. */
    canDrag?: (tab: DocTab<P>) => boolean;
    /** Before the tabs, in the strip's row (the Editor's file tree toggle). */
    leading?: JSX.Element;
    /** Whether the row shows; `ctl.showStrip()` when omitted. */
    show?: () => boolean;
    /** A tab's label in place of its title (the Editor's Save As box), or
     *  undefined for the title. */
    renderLabel?: (tab: DocTab<P>) => JSX.Element | undefined;
    /** Classes a pane adds to a tab. */
    tabClass?: (tab: DocTab<P>) => Record<string, boolean>;
    /** A double-click on a kept tab (the Editor renames its file). A preview
     *  tab's double-click keeps it open instead, as before. */
    onRename?: (tab: DocTab<P>) => void;
    /** A pane's own items for a tab's menu, above the strip's. */
    menuItems?: (tab: DocTab<P>) => ContextMenuItem[];
    /** The tab's file path, for the menu's Copy Path; undefined for a tab with none (an untitled buffer). */
    pathOf?: (tab: DocTab<P>) => string | undefined;
    /** Which zoom the strip is drawn at, for a Ctrl+wheel over it (`data-zoom-scope`): "chrome" when the pane draws it at the chrome's. */
    zoomScope?: "chrome";
}): JSX.Element {
    const ctl = props.ctl;
    const bindMenu = tabMenuBinder(ctl, props.blockId, (tab) => props.menuItems?.(tab) ?? [], (tab) => props.pathOf?.(tab));
    return (
        <Show when={props.show?.() ?? ctl.showStrip()}>
            <div class="doc-tab-strip" role="presentation" ref={bindMenu} data-zoom-scope={props.zoomScope}>
                {props.leading}
                <Show when={ctl.tabs().length > 0}>
                    <PaneTabStrip<DocTab<P>>
                        tabs={ctl.tabs()}
                        activeId={ctl.activeId()}
                        animateWidth
                        getId={(t) => t.id}
                        getLabel={(t) => t.title}
                        getIcon={(t) => (
                            <>
                                {t.pinned && <i class="fa fa-thumbtack doc-tab-pin-mark" aria-label={translate("docTabs.pinned")} role="img" />}
                                {t.icon ? <i class={`fa fa-${t.icon}`} aria-hidden="true" /> : <></>}
                            </>
                        )}
                        getTooltip={(t) => {
                            const base = props.tooltipOf?.(t) ?? t.title;
                            return t.preview ? translate("docTabs.previewTip", { name: base }) : base;
                        }}
                        getTooltipOff={props.tooltipOff}
                        getAttention={(t) => !!t.dirty}
                        getTabClass={(t) => ({
                            "doc-tab--preview": t.preview,
                            "doc-tab--pinned": t.pinned,
                            "doc-tab--no-icon": !t.icon,
                            ...(props.tabClass?.(t) ?? {}),
                        })}
                        onActivate={(id) => ctl.activate(id)}
                        onClose={(id) => void ctl.close(id)}
                        onTabDoubleClick={(t) => {
                            if (t.preview) ctl.promote(t.id);
                            else props.onRename?.(t);
                        }}
                        renderLabel={
                            props.renderLabel
                                ? (t) => props.renderLabel!(t) ?? <span class="pane-tab-label">{t.title}</span>
                                : undefined
                        }
                        onAdd={ctl.canAddNew() ? () => void ctl.newDocument() : undefined}
                        addTitle={props.addTitle ?? translate("docTabs.newTab", { keys: keyLabel("ctrl+t") })}
                        docDrag={{
                            docType: props.docType,
                            blockId: props.blockId,
                            canDrag: (id) => {
                                const tab = ctl.tabs().find((t) => t.id === id);
                                return !!tab && (props.canDrag?.(tab) ?? true);
                            },
                            onReorder: (id, targetId, position) => ctl.moveTo(id, targetId, position),
                            onReceive: (sourceBlockId, tabId, at) => dropDocTab(sourceBlockId, tabId, props.blockId, at),
                        }}
                    />
                </Show>
            </div>
        </Show>
    );
}
