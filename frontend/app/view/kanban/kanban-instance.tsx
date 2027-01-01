// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A Kanban pane's instance, loaded with the first one (kanban.tsx). The board is the same one the Swarm
// showed in its Kanban section, with the same pane meta: `kanban:open` (a task to open), `kanban:lanes`,
// `kanban:collapsed` and `kanban:board` (the board shown).

import { createMemo, createSignal } from "solid-js";

import type { PaneTabHostContext, PaneTabInstance } from "@/app/store/pane-tab-registry";
import { paneZoom } from "@/app/store/pane-zoom-local";

import { FactoryOfferSlot } from "@/app/view/factory/factory-offer";

import { WAITS_FILTERS } from "./kanban-columns";
import { KanbanSection } from "./kanban-section";
import type { SortStore } from "./kanban-sort";

/** The pane's title: the Kanban, and how many tasks need the operator (SPEC_WARDEN_KANBAN_2026_10_20.md §6.1). */
export function kanbanTitleOf(needs: number): string {
    return needs > 0 ? `Kanban · ${needs} need${needs === 1 ? "s" : ""} you` : "Kanban";
}

/** The ids in the pane's `kanban:collapsed` meta, whatever else was written there. Which of them are stages of
 *  the board shown is the section's to say (a board has its own stages). */
function storedCollapsed(value: unknown): string[] {
    return Array.isArray(value) ? value.filter((x): x is string => typeof x === "string") : [];
}

/** The pane's `kanban:sort` meta, whatever was written there. Which entries are good is kanban-sort's to say. */
function storedSort(value: unknown): SortStore {
    return typeof value === "object" && value !== null && !Array.isArray(value) ? (value as SortStore) : {};
}

export function create(ctx: PaneTabHostContext): PaneTabInstance {
    // Set by the board once it is mounted; it names the pane.
    const [needs, setNeeds] = createSignal(0);
    // A pane saved as the Reviews pane (`view: "reviews"`, its task in `reviews:task`) opens here, on the filter that
    // showed what it did: cards with open pull requests.
    const open = createMemo<string | null>(() => {
        const id = ctx.meta()?.["kanban:open"] ?? ctx.meta()?.["reviews:task"];
        return typeof id === "string" && id ? id : null;
    });
    const waits = createMemo<string>(() => {
        const w = ctx.meta()?.["kanban:waits"];
        if (typeof w === "string" && (WAITS_FILTERS as readonly string[]).includes(w)) return w;
        return ctx.meta()?.view === "reviews" ? "open" : "";
    });
    return {
        component: () => (
            <div class="kanban-pane" style={{ zoom: paneZoom(ctx.blockId, ctx.meta()) }}>
                <FactoryOfferSlot />
                <KanbanSection
                    visible={ctx.visibility() === "active"}
                    openRequest={open()}
                    openFocus={ctx.meta()?.["deeplink:focus"] === true}
                    placeBlockId={ctx.blockId}
                    onOpenHandled={() => void ctx.setMeta({ "kanban:open": null, "reviews:task": null, "deeplink:focus": null })}
                    waits={waits()}
                    onWaits={(w) => void ctx.setMeta({ "kanban:waits": w })}
                    onNeedsCount={setNeeds}
                    view={typeof ctx.meta()?.["kanban:view"] === "string" ? (ctx.meta()?.["kanban:view"] as string) : null}
                    onView={(view) => void ctx.setMeta({ "kanban:view": view })}
                    lanes={ctx.meta()?.["kanban:lanes"] === true}
                    onLanes={(on) => void ctx.setMeta({ "kanban:lanes": on })}
                    board={typeof ctx.meta()?.["kanban:board"] === "string" ? (ctx.meta()?.["kanban:board"] as string) : null}
                    onBoard={(slug) => void ctx.setMeta({ "kanban:board": slug })}
                    collapsed={storedCollapsed(ctx.meta()?.["kanban:collapsed"])}
                    onCollapsed={(ids) => void ctx.setMeta({ "kanban:collapsed": ids })}
                    sorts={storedSort(ctx.meta()?.["kanban:sort"])}
                    onSort={(sorts) => void ctx.setMeta({ "kanban:sort": sorts })}
                    focusStage={typeof ctx.meta()?.["kanban:focus-stage"] === "string" ? (ctx.meta()?.["kanban:focus-stage"] as string) : null}
                    onFocusStageApplied={() => void ctx.setMeta({ "kanban:focus-stage": null })}
                />
            </div>
        ),
        liveTitle: () => ({ text: kanbanTitleOf(needs()) }),
    };
}
