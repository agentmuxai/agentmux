// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Shared "Open in ..." actions for a leaf widget's right-click menu.
 *
 * Consumed by BOTH of action-widgets.tsx's menu-rendering paths — the JS overlay
 * context menu (pinned-bar icon right-click, via ContextMenuModel) and the
 * DOM PopoverMenu (More-dropdown / pinned-parent-flyout item right-click) —
 * so the two menus read from one source of truth instead of each hand-building
 * the same three items and silently drifting apart. See
 * docs/specs/SPEC_WIDGET_CONTEXT_MENU_OPEN_ACTIONS_PHASE_2_2026_09_16.md.
 */

import { hostHas } from "@/util/host-caps";
import { openDestination } from "@/app/deeplinks/open";
import { openViewInNewTab } from "@/app/tab/tab-presets";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { MENU_ICON } from "@/app/util/menu-icons";
import { TabRpcClient } from "@/app/store/rpc-util";
import { atoms, getApi } from "@/store/global";
import { openWindowInheriting } from "@/app/store/window-appearance";
import { fireAndForget } from "@/util/util";
import { keyOfPinId } from "./action-widgets-config";

interface WidgetOpenAction {
    label: string;
    icon: string;
    run: () => void;
}

/**
 * Returns the "Open in ..." actions for the given leaf widget (only
 * "Open in New Tab" on a host without multiWindow), with the Factory widget's
 * "From a template…" entry first, or an empty array if `shortName` doesn't resolve
 * to a widget with a view (e.g. a parent/group widget — callers already
 * special-case those before reaching here, see action-widgets.tsx's `isParent` checks).
 */
export function buildWidgetOpenActions(
    shortName: string,
    wmap: Record<string, WidgetConfigType>
): WidgetOpenAction[] {
    const widgetDef = wmap[keyOfPinId(shortName)];
    const blockMeta = widgetDef?.blockdef?.meta as Record<string, unknown> | undefined;
    const view = (blockMeta?.["view"] as string) ?? null;
    if (!view) return [];
    const inNewTab: WidgetOpenAction = {
        label: t("widgetMenu.openNewTab"),
        icon: MENU_ICON.open,
        run: () => fireAndForget(async () => openViewInNewTab(view, blockMeta)),
    };
    // Setting up a factory starts in the Factory pane, at its template picker: the factory/new
    // place carries the one-shot `factory:new` meta there, cleared on arrival.
    const head: WidgetOpenAction[] =
        view === "factory"
            ? [
                  {
                      label: t("factory.newFactory"),
                      icon: MENU_ICON.add,
                      run: () => fireAndForget(async () => openDestination({ view: "factory", place: "new" }, { source: { kind: "person", via: "click" } })),
                  },
              ]
            : [];
    // A new window and a floating pane are both native windows.
    if (!hostHas("multiWindow")) return [...head, inNewTab];
    return [
        ...head,
        {
            label: t("widgetMenu.openNewWindow"),
            icon: MENU_ICON.open,
            run: () => fireAndForget(() => openWindowInheriting(() => getApi().openNewWindowWithView(view, blockMeta))),
        },
        {
            label: t("widgetMenu.openFloating"),
            icon: MENU_ICON.floatingPane,
            run: () =>
                fireAndForget(async () =>
                    // In this window's tab: with none the server picks the first workspace with an active tab,
                    // which can be another window.
                    RpcApi.PaneOpenCommand(TabRpcClient, { view, meta: blockMeta, floating: true, tab_id: atoms.activeTabId() }, {})
                ),
        },
        inNewTab,
    ];
}
