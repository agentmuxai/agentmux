// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What a pane's frame keeps wired up for its block: the connection, and the right-click menu on its body. */

import { floatingOnTopMenuItems } from "./floating-ontop";
import { pinMenuItems, pinnedMenuOmit } from "./pin-menu";
import { createEffect, onCleanup, onMount, type Accessor } from "solid-js";
import { openMenuAt } from "@/app/element/ui";
import { useWidthFit } from "@/app/element/width-fit";
import { getBlockComponentModel } from "@/app/store/block-component-registry";
import { chromeZoomAtom } from "@/app/store/chrome-zoom";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { getApi } from "@/util/app-api";
import * as util from "@/util/util";
import type { NodeModel } from "@/layout/index";
import { resolveContextMenuRegion } from "./context-menu-region";
import { canDockToSide, dockToSide } from "@/layout/lib/layoutKeyboard";
import { buildPaneContextMenu, joinMenuGroups, type PaneContextMenuOpts, type PaneMenuSection } from "./pane-actions";

/** The menu's "Minimize to Header" for an expanded pane that can minimize, else none. */
export function minimizeToHeader(nodeModel: NodeModel): (() => void) | undefined {
    if (nodeModel.isEphemeral() || nodeModel.isMinimized() || !(nodeModel.canMinimize?.() ?? true) || nodeModel.numLeafs() <= 1) {
        return undefined;
    }
    return () => nodeModel.toggleMinimize({ chip: true });
}

/** The menu's "Dock Left" / "Dock Right": each only where the pane can take that side (not already that column, not alone). */
export function dockMenuActions(nodeModel: NodeModel): PaneContextMenuOpts["dock"] {
    const model = nodeModel.layoutModel;
    if (!model) return undefined;
    const side = (s: "left" | "right") =>
        !nodeModel.isEphemeral() && canDockToSide(model, nodeModel.nodeId, s) ? () => void dockToSide(model, nodeModel.nodeId, s) : undefined;
    return { left: side("left"), right: side("right") };
}

/**
 * A narrow pane's header sheds its tab strip's last sliver, then its view's extra end buttons, then
 * its window controls (the grip's menu has them), so Close stays in the pane: `data-fit` "tabs",
 * "trim", then "min", which mixins.scss's header layout turns into what is hidden. Fitted again when
 * the header or its end controls change size, and when the chrome zoom does. A view's own buttons are not in the header
 * or its tabs: they are rows of the pane's menu (pane-action-menu.ts).
 */
export function useHeaderFit(getHeader: () => HTMLElement | undefined): void {
    useWidthFit(getHeader, ["tabs", "trim", "min"], (el) => [...el.querySelectorAll(".block-frame-end-icons")], () => [chromeZoomAtom()]);
}

/**
 * Keeps the connection of a pane whose view lets the frame manage it: the block's component model
 * can open the switch-connection modal while the frame stands, and the connection is ensured once
 * the block has one (never for a drag preview).
 */
export function useBlockConnection(opts: {
    nodeModel: NodeModel;
    manageConnection: boolean | null | undefined;
    changeConnModalAtom: util.SignalAtom<boolean>;
    blockData: Accessor<Block | undefined>;
    preview: boolean | undefined;
}): void {
    const { nodeModel, manageConnection, changeConnModalAtom, blockData } = opts;
    createEffect(() => {
        if (!manageConnection) {
            return;
        }
        const bcm = getBlockComponentModel(nodeModel.blockId);
        if (bcm != null) {
            bcm.openSwitchConnection = () => {
                changeConnModalAtom._set(true);
            };
        }
        onCleanup(() => {
            const bcm = getBlockComponentModel(nodeModel.blockId);
            if (bcm != null) {
                bcm.openSwitchConnection = null;
            }
        });
    });

    createEffect(() => {
        // on mount, if manageConnection, call ConnEnsure
        if (!manageConnection || blockData() == null || opts.preview) {
            return;
        }
        const connName = blockData()?.meta?.connection;
        if (!util.isBlank(connName)) {
            console.log("ensure conn", nodeModel.blockId, connName);
            RpcApi.ConnEnsureCommand(
                TabRpcClient,
                { connname: connName, logblockid: nodeModel.blockId },
                { timeout: 60000 }
            ).catch((e) => {
                console.log("error ensuring connection", nodeModel.blockId, connName, e);
            });
        }
    });
}

type BrowserMenuContext = Parameters<NonNullable<ViewModel["getBodyContextMenuItems"]>>[0];

/**
 * The body's right-click handler, and, for a browser pane, the host's own request for it.
 * `browserCtx` is only ever passed by the synthetic browser-pane path (real DOM contextmenu events
 * never carry it) — see getBodyContextMenuItems's doc comment in custom.d.ts.
 */
export function useBodyContextMenu(opts: {
    nodeModel: NodeModel;
    viewModel: ViewModel | null | undefined;
    blockData: Accessor<Block | undefined>;
    preview: boolean | undefined;
    frameEl: Accessor<HTMLDivElement | undefined>;
}): (e: MouseEvent, browserCtx?: BrowserMenuContext) => void {
    const { nodeModel, viewModel, blockData, frameEl } = opts;
    const onBodyContextMenu = (e: MouseEvent, browserCtx?: BrowserMenuContext) => {
        if (!blockData() || opts.preview) return;
        e.preventDefault();
        e.stopPropagation();
        if (viewModel?.keepsRightClick?.(e)) return;
        // A registered region (context-menu-region.ts) under the click — e.g.
        // the agent shell drawer — can add its own items and drop pane
        // sections that make no sense there. No region (every other click,
        // and the synthetic browser path, which has no DOM target): unchanged.
        const region = resolveContextMenuRegion(e.target, frameEl());
        const omit = new Set<PaneMenuSection>(typeof region?.omit === "function" ? region.omit() : region?.omit);
        for (const section of pinnedMenuOmit(blockData().oid)) omit.add(section);
        // A view with its own layout (the agent conversation) drops pane sections and adds its last rows, with its
        // own items: a region that leaves the view's items out (the shell drawer) leaves its layout out too.
        const layout = omit.has("viewItems") ? undefined : viewModel?.bodyMenuLayout?.();
        for (const section of layout?.omit ?? []) omit.add(section as PaneMenuSection);
        // A floating window's own row ("Always on Top") is the menu's first, ahead of the region's and the view's rows, so a
        // short floater that scrolls its menu shows it without scrolling.
        const menu = joinMenuGroups([
            floatingOnTopMenuItems(blockData().oid),
            region?.items?.() ?? [],
            omit.has("viewItems") ? [] : (viewModel?.getBodyContextMenuItems?.(browserCtx) ?? []),
            buildPaneContextMenu(
                blockData(),
                {
                    magnified: nodeModel.isMagnified(),
                    onMagnifyToggle: nodeModel.toggleMagnify,
                    onClose: nodeModel.onClose,
                    onMinimizeToHeader: minimizeToHeader(nodeModel),
                    dock: dockMenuActions(nodeModel),
                    pinItems: pinMenuItems(blockData().oid),
                    tail: layout?.tail,
                    inspectAt: { x: e.clientX, y: e.clientY },
                    omit,
                },
                viewModel
            ),
        ]);
        if (menu.length === 0) return;
        openMenuAt(menu, e);
    };

    // Browser panes: the page is a native overlay, so a right-click on it never fires a DOM
    // `contextmenu`. The host emits `browser-pane-context-menu` with the point in the pane's own
    // coordinates; it is translated to window coordinates and drives the same handler through a
    // synthetic event, so the menu is composed exactly as for every other pane
    // (docs/specs/SPEC_BROWSER_PANE_UNIFIED_CONTEXT_MENU_2026_08_15.md).
    onMount(() => {
        const unsubPromise = getApi().listen<{
            block_id: string;
            x: number;
            y: number;
            link_url: string;
            image_url?: string;
            selection_text: string;
            is_editable: boolean;
            can_go_back: boolean;
            can_go_forward: boolean;
        }>("browser-pane-context-menu", (payload) => {
            if (payload.block_id !== nodeModel.blockId) return;
            // CEF's xcoord/ycoord are relative to the browser render view,
            // which browser-view.tsx positions against the INNER
            // `.browser-placeholder` div — not `frameEl` (the outer wrapper,
            // which also contains the header/title bar/nav bar above the
            // content). Using frameEl's rect offset the menu downward by
            // that header chrome's height.
            const rect = frameEl()?.querySelector<HTMLElement>(".browser-placeholder")?.getBoundingClientRect();
            if (!rect) return;
            const synthetic = {
                clientX: rect.left + payload.x,
                clientY: rect.top + payload.y,
                preventDefault: () => {},
                stopPropagation: () => {},
            } as unknown as MouseEvent;
            onBodyContextMenu(synthetic, {
                x: payload.x,
                y: payload.y,
                linkUrl: payload.link_url || undefined,
                imageUrl: payload.image_url || undefined,
                selectionText: payload.selection_text || undefined,
                isEditable: payload.is_editable,
                canGoBack: payload.can_go_back,
                canGoForward: payload.can_go_forward,
            });
        });
        onCleanup(() => {
            void unsubPromise.then((unsub) => unsub());
        });
    });
    return onBodyContextMenu;
}
