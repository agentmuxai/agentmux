// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { pickBlockMeta, PICK_NOT_SAVED_ID, PICK_SAVE_TIMEOUT_MS } from "@/app/store/block-meta";
import { showSetting } from "@/app/store/config-signals";
import { MOS } from "@/app/store/global";
import { agentBackdrop, FOLLOW_BORDER, followsBorder } from "@/app/backdrop/agent-backdrop";
import { withSavedBackdrop } from "@/app/backdrop/saved-backdrop";
import { sayActionFailed } from "@/app/notification/action-failed";
import { t } from "@/app/i18n/i18n";
import { getSettingsKeyAtom } from "@/app/store/block-atom-cache";
import { slotById } from "@/app/theme/palette";
import { widgetColorKeys } from "./pane-identity";

/**
 * This pane's own colour pick (`null` is Default); a backdrop that follows the border takes the new hue too.
 * A pick is also kept as the agent's colour for its next panes (open ones don't repaint). Default is not kept:
 * clearing one pane must not reset the agent everywhere.
 */
export function setPaneColor(blockId: string, slotId: string | null, agentId?: string): void {
    const slot = slotId === null ? undefined : slotById(slotId);
    // First: it reads the border as it was.
    if (agentId) followBorder(blockId, agentId, slot?.hex);
    void pickBlockMeta(blockId, { "frame:color": slot?.id ?? null, "frame:hue": null } as any);
    if (slot && agentId) {
        void RpcApi.SetAgentContentCommand(TabRpcClient, {
            agent_id: agentId,
            content_type: "ui:color",
            content: slot.hex,
        });
    }
}

/** An agent's pane whose backdrop follows the border gets the hue of the border it now has. */
function followBorder(blockId: string, agentId: string, picked: string | undefined): void {
    const block = () => MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", blockId))()?.meta;
    const meta = block();
    if (meta?.view !== "agent") return;
    const border = meta["frame:color"] ?? meta["frame:hue"] ?? meta["frame:activebordercolor"];
    // With no pick the border is the color the pane was born with.
    const hex = picked ?? String(meta["frame:activebordercolor"] ?? "");
    withSavedBackdrop(agentId, ({ choice, template }) => {
        // None saved is the default, following the border, but a template has no backdrop.
        if (choice ? choice !== FOLLOW_BORDER : template) return;
        // Read now, not at the click: an earlier quick pick may just have moved it to that border's hue.
        if (!followsBorder(block()?.backdrop, border as string | number | undefined)) return;
        void pickBlockMeta(blockId, { backdrop: agentBackdrop(FOLLOW_BORDER, hex) } as never);
    });
}

/** A widget type's colour (`pane:colors`): a slot id sets it, `null` gives none, `undefined` the built-in one. */
export function setWidgetColor(view: string, slotId: string | null | undefined): Promise<unknown> {
    const next: Record<string, string | number | null> = { ...getSettingsKeyAtom("pane:colors")() };
    // A color saved under the widget's former id goes too, or it would keep
    // applying after a reset.
    for (const former of widgetColorKeys(view).slice(1)) delete next[former];
    if (slotId === undefined) delete next[view];
    else next[view] = slotId === null ? null : (slotById(slotId)?.id ?? null);
    // A null value deletes the key on disk; SettingsType has no null.
    const value = Object.keys(next).length > 0 ? next : null;
    const data: Record<string, unknown> = { "pane:colors": value };
    // Shown at once, the write behind it; a refusal puts the old colors back.
    const undo = showSetting("pane:colors", value);
    return Promise.resolve(RpcApi.SetConfigCommand(TabRpcClient, data as SettingsType, { timeout: PICK_SAVE_TIMEOUT_MS })).catch((e) => {
        undo();
        throw e;
    });
}

/** "Use for all <Label> panes": this pane's pick becomes its widget's color,
 *  and the pane goes back to following it (spec §3.7). */
export function applyColorToAllPanes(blockId: string, view: string, slotId: string): void {
    setWidgetColor(view, slotId).catch((e) => sayActionFailed(t("paneColorNotSaved.title"), e, PICK_NOT_SAVED_ID));
    setPaneColor(blockId, null);
}
