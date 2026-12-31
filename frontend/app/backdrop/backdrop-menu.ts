// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The pane's Backdrop menu: a submenu of the pane's header menu laid out like Pane Color (None, the 12 hues, then
 * Black and White, each an exact-colour square), and the same row behaviour: a pick applies at once and the menu stays
 * open, so backdrops can be tried one after another. A pane that already has a custom colour or a fixed polarity keeps
 * it (the menu does not offer to make one; None clears the record), and a pick keeps the polarity the pane has.
 * On an agent's pane a pick, None included, is also kept with the agent, for the panes it opens next.
 */

import { pickBlockMeta } from "@/app/store/block-meta";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { MOS } from "@/app/store/global";
import { MENU_ICON } from "@/app/util/menu-icons";
import { openMenuAt } from "@/app/element/ui/open-menu-at";
import { slotById } from "@/app/theme/palette";
import { isLightThemeActive } from "../block/pane-identity";
import { t } from "@/app/i18n/i18n";
import { AGENT_BACKDROP_CONTENT, storedBackdrop } from "./agent-backdrop";
import { parseBackdrop, type BackdropMeta } from "./meta";
import { builtinOptions, builtinRecord, schemeFor } from "./picker-model";
import { forgetSavedBackdrop, noteSavedBackdrop } from "./saved-backdrop";
import { backdropOffReason, type BackdropOffReason } from "./usePaneBackdrop";

type LiveBlock = () => Block | undefined;

const OFF_KEYS: Record<BackdropOffReason, { label: string; hint: string }> = {
    "window-theme": { label: "pane.backdrop.off.window", hint: "pane.backdrop.off.windowHint" },
    "app-theme": { label: "pane.backdrop.off.app", hint: "pane.backdrop.off.appHint" },
    "forced-colors": { label: "pane.backdrop.off.forced", hint: "pane.backdrop.off.forcedHint" },
};

/**
 * While backdrops are suppressed (High Contrast, or the system's forced colors: usePaneBackdrop.ts) a pick is saved but draws
 * nothing, which reads as a menu that does nothing. A disabled row on top says so and where to change it; the picks stay, so a pane
 * keeps the backdrop it is given for when the theme changes.
 */
function offNotice(): ContextMenuItem[] {
    const reason = backdropOffReason();
    if (!reason) return [];
    const keys = OFF_KEYS[reason];
    return [{ label: t(keys.label), description: t(keys.hint), icon: "circle-info", enabled: false }, { type: "separator" }];
}

/** A pick on the pane, kept too with the agent the pane is of: its new panes are born with it. */
function pick(block: Block, record: BackdropMeta | null): void {
    void pickBlockMeta(block.oid, { backdrop: record } as never);
    const agentId = block.meta?.agentId;
    if (block.meta?.view !== "agent" || !agentId) return;
    const content = storedBackdrop(record);
    noteSavedBackdrop(agentId, content);
    void Promise.resolve(RpcApi.SetAgentContentCommand(TabRpcClient, { agent_id: agentId, content_type: AGENT_BACKDROP_CONTENT, content })).catch(() =>
        forgetSavedBackdrop(agentId)
    );
}

/** The backdrop rows: None, the 12 hues, a divider, Black and White; the checked row follows the pane while the menu is open. */
export function backdropMenuItems(blockData: Block, live?: LiveBlock): ContextMenuItem[] {
    const now = () => live?.() ?? blockData;
    const record = (b: Block) => parseBackdrop(b?.meta?.backdrop);
    const pickedId = (b: Block) => (record(b)?.kind === "builtin" ? record(b)!.id : undefined);
    const scheme = schemeFor(record(blockData)?.polarity ?? "follow", isLightThemeActive() ? "light" : "dark");
    const swatch = (option: { value: string; label: string; color: string }): ContextMenuItem => ({
        label: option.label,
        swatchColor: option.color,
        checked: pickedId(blockData) === option.value,
        live: () => ({ checked: pickedId(now()) === option.value }),
        keepOpen: true,
        click: () => pick(now(), builtinRecord(option.value, record(now())?.polarity ?? "follow")),
    });
    const options = builtinOptions(scheme);
    const neutral = (o: { value: string }) => !!slotById(o.value)?.neutral;
    return [
        ...offNotice(),
        {
            label: t("settingsWidgetColors.none"),
            checked: !record(blockData),
            live: () => ({ checked: !record(now()) }),
            keepOpen: true,
            click: () => pick(now(), null),
        },
        { type: "separator" },
        ...options.filter((o) => !neutral(o)).map(swatch),
        { type: "separator" },
        ...options.filter(neutral).map(swatch),
    ];
}

/** The "Backdrop" row of the header menu: the rows above, as a submenu. */
export function backdropSubmenuItem(blockData: Block, live?: LiveBlock): ContextMenuItem {
    return { label: t("backdropMenu.title"), icon: MENU_ICON.paneColor, type: "submenu", submenu: backdropMenuItems(blockData, live) };
}

/** The palette's "Backdrop": the same rows as a menu on the pane's own frame, as the header menu opens them. */
export function openBackdropMenu(blockId: string): void {
    const frame = document.querySelector<HTMLElement>(`[data-blockid="${blockId}"]`);
    const blockAtom = MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", blockId));
    const blockData = blockAtom();
    if (!frame || !blockData) return;
    const rect = frame.getBoundingClientRect();
    openMenuAt(backdropMenuItems(blockData, blockAtom), { stopPropagation() {}, clientX: rect.left + 12, clientY: rect.top + 36, target: frame });
}
