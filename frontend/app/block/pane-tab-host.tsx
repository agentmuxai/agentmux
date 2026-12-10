// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The host side of a NATIVE pane tab (a manifest with `create(ctx)`, Pane Tab
 * contract Phase 2b — docs/specs/SPEC_PANE_TAB_CONTRACT_V1_2026_09_24.md §3/§4):
 * the context the host hands an instance, and the adapter that presents the
 * instance as the ViewModel the rest of the host consumes today. Every pane
 * tab is native since #3836 removed the pre-contract ViewModel-class path.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { NodeModel } from "@/layout/index";
import { getMuxObjectAtom, makeORef } from "@/store/mos";
import type { PaneTabHostContext, PaneTabInstance, PaneTabManifest } from "@/app/store/pane-tab-registry";
import { usePaneTabVisibility } from "./pane-tab-visibility";

/** Call inside the instance's own reactive root (block.tsx's `makeViewModel`),
 *  which then pins the block for as long as the instance lives, and inherits
 *  the block's context (its window tab, for `visibility`). */
export function makePaneTabHostContext(blockId: string, nodeModel: NodeModel): PaneTabHostContext {
    const oref = makeORef("block", blockId);
    const block = getMuxObjectAtom<Block>(oref);
    return {
        blockId,
        meta: () => block()?.meta,
        setMeta: async (patch) => {
            await RpcApi.SetMetaCommand(TabRpcClient, { oref, meta: patch as MetaType });
        },
        isFocused: () => nodeModel.isFocused?.() ?? false,
        visibility: usePaneTabVisibility(blockId),
        splitterDragging: () => nodeModel.isSplitterDragging?.() ?? false,
    };
}

export function adaptPaneTabInstance(
    manifest: PaneTabManifest,
    ctx: PaneTabHostContext,
    instance: PaneTabInstance
): ViewModel {
    const Component = instance.component;
    const vm: ViewModel = {
        viewType: manifest.view,
        blockId: ctx.blockId,
        viewComponent: () => <Component ctx={ctx} />,
        dispose: () => instance.dispose?.(),
    };
    const title = instance.liveTitle;
    if (title) {
        vm.viewName = () => title().text;
        vm.viewNameIsPlaceholder = () => title().placeholder === true;
    }
    if (instance.rename) vm.setViewName = (name) => instance.rename!(name);
    if (instance.liveFavicon) vm.viewFaviconUrl = instance.liveFavicon;
    if (instance.headerIcon) vm.viewIcon = instance.headerIcon;
    if (instance.headerText) vm.viewText = instance.headerText;
    if (instance.headerActions) vm.endIconButtons = instance.headerActions;
    if (instance.contextMenu) vm.getBodyContextMenuItems = (c) => instance.contextMenu!(c);
    if (instance.menuLayout) vm.bodyMenuLayout = () => instance.menuLayout!();
    // A getter, as `search` below: the instance may only know it once its view has loaded.
    Object.defineProperty(vm, "pinInMenuOnly", { get: () => instance.pinInMenuOnly === true, enumerable: true });
    if (instance.keepsRightClick) vm.keepsRightClick = (e) => instance.keepsRightClick!(e);
    if (instance.copyMenu) vm.getCopyMenuItems = (selection) => instance.copyMenu!(selection);
    if (instance.settingsMenu) vm.getSettingsMenuItems = () => instance.settingsMenu!();
    if (instance.background) vm.blockBg = instance.background;
    if (manifest.capabilities?.connection) vm.manageConnection = instance.manageConnection ?? (() => true);
    if (manifest.capabilities?.noPadding) vm.noPadding = () => true;
    if (manifest.capabilities?.header === "none") vm.noHeader = () => true;
    if (instance.voice) vm.voiceHandle = () => instance.voice!();
    // A getter, not a copy: the find bar is created when the tab's view
    // mounts (`useSearch`), after this adapter runs.
    if (instance.search) {
        Object.defineProperty(vm, "searchAtoms", { get: () => instance.search!(), enumerable: true });
    }
    if (instance.selection) vm.getSelection = () => instance.selection!();
    if (instance.paste) vm.paste = (text) => instance.paste!(text);
    if (instance.progressMount) vm.setProgressBarMount = (el) => instance.progressMount!(el);
    if (instance.focus) vm.giveFocus = () => instance.focus!();
    if (instance.onKeyDown) vm.keyDownHandler = (e) => instance.onKeyDown!(e);
    if (instance.onActivate) vm.onActivate = () => instance.onActivate!();
    if (instance.onDeactivate) vm.onDeactivate = () => instance.onDeactivate!();
    return vm;
}
