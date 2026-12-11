// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The agents × skills grid (Memory → Skills). See SkillMatrixModel. A change reaches an agent's
 * files at its next launch.
 */

import { createEffect, For, Show, type JSX } from "solid-js";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { SkillCatalogModel } from "./skill-model";
import "./skill-matrix.scss";
import { CELL_TEXT, cellAction, cellState, SkillMatrixModel } from "./skill-matrix-model";
import { tip } from "@/app/element/tip";

export function SkillMatrix(props: { catalog: SkillCatalogModel }): JSX.Element {
    const matrix = new SkillMatrixModel();
    // Asked again when the catalog or the agent list changes (a bind, a reach switch, an import).
    createEffect(() => {
        props.catalog.revisionAtom();
        void matrix.load(props.catalog.agentsAtom());
    });
    const agents = () => props.catalog.agentsAtom().filter((a) => matrix.cellsAtom().has(a.id));
    return (
        <div class="skill-matrix" data-testid="skill-matrix">
            <h3 class="agent-primitive-modal-name">{t("skill.matrix.title")}</h3>
            <p class="agent-primitive-modal-global-note">
                {t("skill.matrix.note")}
            </p>
            <Show when={matrix.errorAtom()}>
                <div class="agent-primitive-modal-error">{matrix.errorAtom()}</div>
            </Show>
            <Show
                when={props.catalog.skillsAtom().length > 0 && agents().length > 0}
                fallback={
                    <div class="agent-primitive-modal-list-empty">
                        {matrix.loadingAtom() ? t("skill.matrix.loading") : t("skill.matrix.empty")}
                    </div>
                }
            >
                <div class="skill-matrix-scroll">
                    <table class="skill-matrix-table">
                        <thead>
                            <tr>
                                <th scope="col" class="skill-matrix-corner">
                                    {t("skill.matrix.agent")}
                                </th>
                                <For each={props.catalog.skillsAtom()}>
                                    {(skill) => (
                                        <th scope="col" {...tip(skill.name)}>
                                            <span class="skill-matrix-skill-name">{skill.name}</span>
                                        </th>
                                    )}
                                </For>
                            </tr>
                        </thead>
                        <tbody>
                            <For each={agents()}>
                                {(agent) => (
                                    <tr>
                                        <th scope="row" class="skill-matrix-agent" {...tip(agent.name)}>
                                            {agent.name}
                                        </th>
                                        <For each={props.catalog.skillsAtom()}>
                                            {(skill) => {
                                                const state = () => cellState(skill, matrix.cellsAtom().get(agent.id)?.get(skill.id));
                                                return (
                                                    <td>
                                                        <Button
                                                            density="compact"
                                                            class="skill-matrix-cell"
                                                            data-state={state()}
                                                            disabled={state() === "bundle"}
                                                            title={t("skill.matrix.cellTip", { action: cellAction(state()), agent: agent.name, skill: skill.name })}
                                                            aria-label={t("skill.matrix.cellAria", { agent: agent.name, skill: skill.name, state: CELL_TEXT[state()] || t("skill.matrix.notGiven"), action: cellAction(state()) })}
                                                            onClick={() => matrix.toggle(agent, skill, state(), props.catalog.agentsAtom())}
                                                        >
                                                            {CELL_TEXT[state()] || "—"}
                                                        </Button>
                                                    </td>
                                                );
                                            }}
                                        </For>
                                    </tr>
                                )}
                            </For>
                        </tbody>
                    </table>
                </div>
            </Show>
        </div>
    );
}
