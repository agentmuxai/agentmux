// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Kanban section's markup in parts (kanban-section.tsx): the toolbar, the agent strip, the board
// (one, or a lane each) and the open task's drawer. Each reads the section's state (kanban-section-state.ts).

import { For, Show, type JSX } from "solid-js";

import { Button, FilterInput, IconButton, Select, Switch } from "@/app/element/ui";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";

import { KanbanBoard, useCardDrop } from "./kanban-board";
import { ShareFaces } from "@/app/view/people/share/share-faces";
import { KanbanBoardPicker } from "./kanban-board-picker";
import { AgentChip, agentStateWords } from "./kanban-card";
import { agentLabel, columnOf, isFinishedColumn, repoLabel, WAITS_FILTERS } from "./kanban-columns";
import { KanbanDrawer } from "./kanban-drawer";
import { ViewSwitch } from "./kanban-epics-view";
import type { KanbanModel } from "./kanban-model";
import { KANBAN_REMINDERS_DESCRIPTION, kanbanRemindersOn, setKanbanReminders } from "./kanban-reminders";
import { ReportsToSelect } from "./kanban-seats";
import { settingsAtom } from "@/app/store/config-signals";
import { openSettingsAt } from "@/app/view/settings/open-settings";
import type { KanbanSectionState } from "./kanban-section-state";
import type { KanbanAgent, KanbanTask } from "./kanban-types";

type Part = { s: KanbanSectionState };

/** A value of the "waits on" filter, in words. */
function waitsFilterLabel(w: (typeof WAITS_FILTERS)[number]): string {
    switch (w) {
        case "open":
            return t("kanban.waits.open");
        case "author":
            return t("kanban.waits.author");
        case "reviewer":
            return t("kanban.waits.reviewer");
        case "ci":
            return t("kanban.waits.ci");
        case "queue":
            return t("kanban.waits.queue");
        case "person":
            return t("kanban.waits.person");
        default:
            return t("kanban.waits.any");
    }
}

export function KanbanToolbar(props: Part): JSX.Element {
    const s = props.s;
    return (
        <div class="kanban-toolbar">
            {/* One epic's tasks come from any board, and a task filed from here would not be in it. */}
            <Show when={!s.pickedEpic()}>
                <ViewSwitch s={s} />
                <KanbanBoardPicker s={s} />
            </Show>
            <Show when={!s.pickedEpic() && s.selectedInfo()}>
                {(board) => <ShareFaces kind="kanban_board" thingRef={board().id} title={board().name} />}
            </Show>
            <div class="kanban-toolbar__find">
                <FilterInput
                    value={s.query()}
                    onInput={s.setQuery}
                    placeholder={t("kanban.find.placeholder")}
                    ariaLabel={t("kanbanBoard.toolbar.find")}
                />
            </div>
            <Show when={s.repos().length > 1}>
                <Select
                    density="compact"
                    ariaLabel={t("kanbanBoard.toolbar.repository")}
                    value={s.repo()}
                    onChange={s.setRepo}
                    options={[
                        { value: "", label: t("kanbanBoard.toolbar.allRepos") },
                        ...s.repos().map((r) => ({ value: r, label: r })),
                    ]}
                />
            </Show>
            <Select
                density="compact"
                ariaLabel={t("kanban.waits.label")}
                value={s.waits()}
                onChange={s.setWaits}
                options={WAITS_FILTERS.map((w) => ({ value: w, label: waitsFilterLabel(w) }))}
            />
            <ReportsToSelect value={s.lead()} onChange={s.setLead} />
            <label class="kanban-toolbar__switch" {...tip(t("kanbanBoard.toolbar.lanesTip"))}>
                <Switch checked={s.lanes()} onChange={s.setLanes} density="compact" ariaLabel={t("kanbanBoard.toolbar.lanesLabel")} />
                {t("kanbanBoard.toolbar.lanes")}
            </label>
            {/* An epic's view has its tasks alone. */}
            <Show when={!s.pickedEpic()}>
                <label
                    class="kanban-toolbar__switch"
                    {...tip(t("kanbanBoard.toolbar.untrackedTip"))}
                >
                    <Switch
                        checked={s.showUntracked()}
                        onChange={s.setShowUntracked}
                        density="compact"
                        ariaLabel={t("kanbanBoard.toolbar.untrackedLabel")}
                    />
                    {t("kanbanBoard.toolbar.untracked")}
                </label>
            </Show>
            <label class="kanban-toolbar__switch" {...tip(KANBAN_REMINDERS_DESCRIPTION)}>
                <Switch
                    checked={kanbanRemindersOn(settingsAtom() as unknown as Record<string, unknown>)}
                    onChange={setKanbanReminders}
                    density="compact"
                    ariaLabel={t("kanbanBoard.toolbar.remindersLabel")}
                />
                {t("kanbanBoard.toolbar.reminders")}
            </label>
            <Show when={!s.pickedEpic()}>
                <Button
                    density="compact"
                    tone="accent"
                    icon="plus"
                    disabled={s.readOnly()}
                    title={s.readOnly() ? t("kanbanBoard.toolbar.archivedReadOnly") : undefined}
                    onClick={() => s.setAdding(true)}
                >
                    {t("kanbanBoard.toolbar.newTask")}
                </Button>
            </Show>
            <IconButton icon="rotate" label={t("kanbanBoard.toolbar.refresh")} onClick={() => s.model.refresh()} />
            <IconButton
                icon="gear"
                label={t("kanban.settings")}
                onClick={() => void openSettingsAt("kanban", s.selectedSlug())}
            />
        </div>
    );
}

function AgentStripChip(props: { agent: KanbanAgent; model: KanbanModel; onOpenAgent: (blockId: string) => void }): JSX.Element {
    let el: HTMLButtonElement | undefined;
    // A waiting task dropped on an agent starts there now.
    const hover = useCardDrop(
        () => el,
        (id) => void props.model.act({ action: "start", id, agent: props.agent.name })
    );
    return (
        <Button
            ref={el}
            density="compact"
            tone="quiet"
            class={hover() ? "kanban-strip__agent kanban-drop--hover" : "kanban-strip__agent"}
            title={t("kanbanBoard.strip.chipTip", { name: agentLabel(props.agent), state: agentStateWords(props.agent.state) })}
            onClick={() => props.onOpenAgent(props.agent.block_id)}
        >
            <AgentChip name={props.agent.name} agent={props.agent} plain />
        </Button>
    );
}

export function AgentStrip(props: Part): JSX.Element {
    const s = props.s;
    return (
        <Show when={s.agents().length > 0}>
            <div class="kanban-strip" aria-label={t("kanbanBoard.strip.agents")}>
                <For each={s.agents()}>{(a) => <AgentStripChip agent={a} model={s.model} onOpenAgent={s.openAgent} />}</For>
            </div>
        </Show>
    );
}

/** The board over some tasks and untracked agents: the whole board, or one lane of it. */
function SectionBoard(props: Part & { tasks: KanbanTask[]; untracked: KanbanAgent[]; sectionBar?: boolean }): JSX.Element {
    const s = props.s;
    return (
        <KanbanBoard
            tasks={props.tasks}
            untracked={props.untracked}
            agents={s.agents()}
            model={s.model}
            now={s.now()}
            holding={s.holding}
            onOpen={s.open}
            onOpenAgent={s.openAgent}
            reviewLimit={s.reviewLimit()}
            reviewTotal={s.reviewTotal()}
            stages={s.stages()}
            colors={s.agentColors()}
            openId={s.openId()}
            narrow={s.narrow()}
            sectionBar={props.sectionBar}
            oneRepository={props.s.oneRepository()}
            collapsed={s.collapsed()}
            onToggleCollapsed={s.toggleColumn}
            sorts={s.stageSorts()}
            onSort={s.setSort}
            // The strip counts a whole board, which a picked epic's columns are not.
            stageCounts={props.sectionBar && !s.pickedEpic() ? s.stageCounts() : undefined}
        />
    );
}

function LaneHead(props: Part & { repo: string; label: string; tasks: KanbanTask[] }): JSX.Element {
    const s = props.s;
    return (
        <Button
            density="compact"
            tone="quiet"
            icon={s.folded().has(props.repo) ? "chevron-right" : "chevron-down"}
            class="kanban-lane__head"
            aria-expanded={!s.folded().has(props.repo)}
            onClick={() => s.fold(props.repo)}
        >
            <span class="kanban-lane__name">{props.label}</span>
            <span class="warden-manager-dim">
                {t("kanbanBoard.lane.counts", {
                    open: props.tasks.filter((t) => !isFinishedColumn(columnOf(t))).length,
                    needs: props.tasks.filter((t) => columnOf(t) === "needs").length,
                })}
            </span>
        </Button>
    );
}

/** One row of columns per repository, with the untracked work (which belongs to no task, so to no lane) first. */
function LanesView(props: Part): JSX.Element {
    const s = props.s;
    return (
        <div class="kanban-lanes">
            {/* Untracked work belongs to no task, so to no lane: its own row, In progress only. */}
            <Show when={s.untracked().length > 0}>
                <section class="kanban-lane" aria-label={t("kanbanBoard.lane.untrackedLabel")}>
                    <div class="kanban-lane__head">
                        <span class="kanban-lane__name">{t("kanbanBoard.lane.untracked")}</span>
                        <span class="warden-manager-dim">{s.untracked().length}</span>
                    </div>
                    <SectionBoard s={s} tasks={[]} untracked={s.untracked()} />
                </section>
            </Show>
            {/* Keyed by repository (a string), so a lane stays mounted when the board refreshes. */}
            <For each={s.laneList().map((l) => l.repo)}>
                {(repo) => (
                    <Show when={s.laneList().find((l) => l.repo === repo)}>
                        {(lane) => (
                            <section class="kanban-lane" aria-label={repoLabel(repo)}>
                                <LaneHead s={s} repo={repo} label={lane().label} tasks={lane().tasks} />
                                <Show when={!s.folded().has(repo)}>
                                    <SectionBoard s={s} tasks={lane().tasks} untracked={[]} />
                                </Show>
                            </section>
                        )}
                    </Show>
                )}
            </For>
        </div>
    );
}

/** The board, or one lane each; a note while it loads. */
export function BoardArea(props: Part): JSX.Element {
    const s = props.s;
    return (
        <Show
            when={s.board()}
            fallback={<p class="warden-manager-dim">{s.model.loadError() ? "" : t("kanbanBoard.loading")}</p>}
        >
            <Show when={s.lanes()} fallback={<SectionBoard s={s} tasks={s.tasks()} untracked={s.untracked()} sectionBar />}>
                <LanesView s={s} />
            </Show>
        </Show>
    );
}

export function OpenDrawer(props: Part): JSX.Element {
    const s = props.s;
    return (
        <Show when={s.openTask()}>
            {(t) => (
                <KanbanDrawer
                    model={s.model}
                    task={t()}
                    agents={s.agents()}
                    boards={s.boards()}
                    now={s.now()}
                    onClose={() => s.setOpenId(null)}
                    onOpenAgent={s.openAgent}
                    onOpenTask={s.openById}
                    epic={s.epics.epics()?.find((e) => e.task_ids.includes(t().id))}
                    epicUnread={!!s.epics.error()}
                    onEpicChanged={s.epics.reload}
                    place={s.linked()?.id === t().id ? s.linked() : null}
                    onPlaced={() => s.setLinked(null)}
                />
            )}
        </Show>
    );
}
