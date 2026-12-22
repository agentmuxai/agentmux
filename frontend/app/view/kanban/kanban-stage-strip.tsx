// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The counted stage strip (docs/specs/SPEC_FACTORY_FLOW_LIVE_GRAPH_2026_12_19.md §5.1): the board's
// stages as one connected pipeline, each with its live count and oldest wait from `kanban.stage-counts`.
// Clicking a stage shows only it (the board collapses the rest, or goes to it in the narrow list).
// The same component is the Factory pane's header from step 2 (§4.3 of the spec), so the counts are
// read here from the endpoint, never recomputed from the loaded tasks.

import { For, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import { formatAge } from "@/app/view/warden-shared/warden-shared";

import { stageStripNameBreaks } from "./kanban-stage-name";
import type { KanbanStage } from "./kanban-stages";
import type { KanbanStageCounts } from "./kanban-types";

import "./kanban-stage-strip.scss";

export interface StageStripProps {
    /** The board's stages, in flow order. */
    stages: readonly KanbanStage[];
    /** The per-source counts (`kanban.stage-counts`); a stage sums the sources it takes. */
    counts: KanbanStageCounts | null;
    now: number;
    /** The stage shown alone, if one is. */
    focusedId?: string | null;
    onPick: (stageId: string) => void;
}

/** A stage's counts summed over the sources it takes. */
export function stageTotals(counts: KanbanStageCounts | null, stage: KanbanStage): { count: number; held: number; oldestUpdatedAt: number | null } {
    const bySource = new Map((counts?.stages ?? []).map((s) => [s.stage, s]));
    let count = 0;
    let held = 0;
    let oldest: number | null = null;
    for (const source of stage.takes) {
        const c = bySource.get(source);
        if (!c) continue;
        count += c.count;
        held += c.held;
        if (c.oldest_updated_at !== null) oldest = oldest === null ? c.oldest_updated_at : Math.min(oldest, c.oldest_updated_at);
    }
    return { count, held, oldestUpdatedAt: oldest };
}

export function KanbanStageStrip(props: StageStripProps): JSX.Element {
    const words = (stage: KanbanStage) => {
        const totals = stageTotals(props.counts, stage);
        const tasks = t(totals.count === 1 ? "kanbanBoard.collapsed.tasks.one" : "kanbanBoard.collapsed.tasks.other", { count: totals.count });
        const oldest =
            totals.oldestUpdatedAt === null ? "" : `, ${t("kanbanBoard.collapsed.oldest", { age: formatAge(Math.max(0, props.now - totals.oldestUpdatedAt)) })}`;
        return `${stage.name}: ${tasks}${oldest}`;
    };
    return (
        <div class="kanban-stage-strip" aria-label={t("kanban.strip.label")}>
            <For each={[...props.stages]}>
                {(stage, i) => {
                    const totals = () => stageTotals(props.counts, stage);
                    return (
                        <>
                            <Show when={i() > 0}>
                                <span class="kanban-stage-strip__arrow" aria-hidden="true">
                                    →
                                </span>
                            </Show>
                            <Button
                                density="compact"
                                tone="quiet"
                                pressed={props.focusedId === stage.id}
                                class="kanban-stage-strip__stage"
                                data-strip-stage-id={stage.id}
                                aria-label={words(stage)}
                                {...tip(words(stage))}
                                onClick={() => props.onPick(stage.id)}
                            >
                                <span
                                    class="kanban-stage-strip__name"
                                    classList={{ "kanban-stage-strip__name--break": stageStripNameBreaks(stage.name) }}
                                >
                                    {stage.name}
                                </span>
                                <span class="kanban-stage-strip__count">{totals().count}</span>
                                <Show when={totals().oldestUpdatedAt !== null}>
                                    <span class="kanban-stage-strip__oldest">
                                        {t("kanbanBoard.collapsed.oldest", {
                                            age: formatAge(Math.max(0, props.now - (totals().oldestUpdatedAt as number))),
                                        })}
                                    </span>
                                </Show>
                            </Button>
                        </>
                    );
                }}
            </For>
        </div>
    );
}
