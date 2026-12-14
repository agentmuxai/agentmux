// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/*
 * The palette's zoom commands for a pane with parts: "Zoom in file tree", "Reset editor zoom", "Reset zoom
 * in file tree and editor". The generic "Zoom In" / "Zoom Out" / "Actual Size" act on the part that has the
 * keyboard (`zoomSubjectForKeys`); these name a part, and are listed only while the selected pane is that
 * view and the part is on screen. A pane that declares parts (`paneZoom.parts`) adds a row here.
 */

import { t } from "@/app/i18n/i18n";
import type { CommandEntry } from "./command-registry";
import { getBlockComponentModel, getFocusedBlockId } from "./block-component-registry";
import { MAIN_PART, zoomPartElement } from "./zoom-parts";
import { zoomIn, zoomOut, zoomPaneReset, zoomReset } from "./zoom";

interface PartRow {
    view: string;
    part: string;
    /** Each command's whole name, as a dictionary key: a language may not build it around the part's noun. */
    inKey: string;
    outKey: string;
    resetKey: string;
}

const ROWS: readonly PartRow[] = [
    { view: "editor", part: "tree", inKey: "zoomCommand.tree.in", outKey: "zoomCommand.tree.out", resetKey: "zoomCommand.tree.reset" },
    { view: "editor", part: MAIN_PART, inKey: "zoomCommand.editor.in", outKey: "zoomCommand.editor.out", resetKey: "zoomCommand.editor.reset" },
];

/** For each view with parts, the name of the command that resets them all. */
const RESET_BOTH: Record<string, { labelKey: string }> = { editor: { labelKey: "zoomCommand.editor.resetBoth" } };

function selectedPaneShows(view: string, part: string): boolean {
    const blockId = getFocusedBlockId();
    if (!blockId || getBlockComponentModel(blockId)?.viewModel?.viewType !== view) return false;
    return part === MAIN_PART || zoomPartElement(blockId, part) != null;
}

export function zoomPartCommands(): CommandEntry[] {
    const entries: CommandEntry[] = ROWS.flatMap(({ view, part, inKey, outKey, resetKey }) => {
        const when = () => selectedPaneShows(view, part);
        const base = { category: "View", when, keywords: "zoom size text" };
        return [
            { ...base, id: `view:zoom:${view}:${part}:in`, get label() { return t(inKey); }, icon: "magnifying-glass-plus", execute: () => zoomIn(undefined, part) },
            { ...base, id: `view:zoom:${view}:${part}:out`, get label() { return t(outKey); }, icon: "magnifying-glass-minus", execute: () => zoomOut(undefined, part) },
            { ...base, id: `view:zoom:${view}:${part}:reset`, get label() { return t(resetKey); }, icon: "magnifying-glass", execute: () => zoomReset(part) },
        ];
    });
    for (const view of new Set(ROWS.map((r) => r.view))) {
        entries.push({
            id: `view:zoom:${view}:resetBoth`,
            get label() { return t(RESET_BOTH[view].labelKey); },
            category: "View",
            icon: "magnifying-glass",
            keywords: "zoom size actual",
            when: () => selectedPaneShows(view, MAIN_PART),
            execute: () => zoomPaneReset(),
        });
    }
    return entries;
}
