// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The backdrop an agent's panes are born with, kept with the agent as `ui:backdrop`
 * (docs/specs/SPEC_PANE_BACKGROUND_THEMES_2026_11_15.md §9.1). It follows the agent's border colour until the person
 * picks a backdrop on one of its panes; from then on it is that pick, None included. srv reads the same values
 * (`backend/agent_backdrop.rs`).
 */

import { slotOf } from "@/app/theme/palette";
import { parseBackdrop, type BackdropMeta } from "./meta";

export const AGENT_BACKDROP_CONTENT = "ui:backdrop";
/** The same hue as the border. */
export const FOLLOW_BORDER = "border";
export const NO_BACKDROP = "none";

/** What a saved value means for a pane whose border is `colorHex`: a record for its meta, or null for none. */
export function agentBackdrop(stored: string, colorHex: string): BackdropMeta | null {
    const value = stored.trim();
    if (value === NO_BACKDROP) return null;
    if (value === FOLLOW_BORDER) {
        const slot = slotOf(colorHex);
        return slot && !slot.neutral ? { kind: "builtin", id: slot.id, polarity: "follow", version: 1 } : null;
    }
    try {
        return parseBackdrop(JSON.parse(value)) ?? null;
    } catch {
        return null;
    }
}

/** Whether a pane's `backdrop` is still the one that came with its `border` colour, not another the pane was given. */
export function followsBorder(backdrop: unknown, border: string | number | null | undefined): boolean {
    const slot = slotOf(border);
    if (!slot || slot.neutral) return backdrop == null;
    const record = parseBackdrop(backdrop);
    return record?.kind === "builtin" && record.id === slot.id;
}

/** What to keep with the agent for a pick made on one of its panes. */
export const storedBackdrop = (record: BackdropMeta | null): string => (record ? JSON.stringify(record) : NO_BACKDROP);
