// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A task's gate marks in the Kanban's task drawer: each gate it was marked at, what the mark is worth, and who made it.

import { For, Show, type JSX } from "solid-js";

import { t as tr } from "@/app/i18n/i18n";
import english from "@/app/i18n/locales/en.json";
import { Linkified } from "@/app/links/linkified";
import { formatAge } from "@/app/view/warden-shared/warden-shared";

import type { KanbanGateMarkEffect, KanbanTaskGateMark } from "./kanban-types";

const EFFECT_KEYS: Record<KanbanGateMarkEffect, string> = {
    passed: "kanban.gateMarks.passed",
    failed: "kanban.gateMarks.failed",
    passed_unattested: "kanban.gateMarks.passedUnattested",
    passed_stale: "kanban.gateMarks.passedStale",
    reset: "kanban.gateMarks.reset",
};

/** A built-in gate's name is translated; any other gate brings its own. */
function gateName(mark: KanbanTaskGateMark): string {
    const key = `factory.gate.${mark.gate}.label`;
    return key in english ? tr(key) : mark.label || mark.gate;
}

export function DrawerGateMarks(props: { marks: KanbanTaskGateMark[]; now: number }): JSX.Element {
    return (
        <Show when={props.marks.length > 0}>
            <section class="kanban-drawer__section">
                <h4>{tr("kanban.drawer.gateMarks")}</h4>
                <ul class="kanban-gate-marks">
                    <For each={props.marks}>
                        {(m) => (
                            <li data-gate-mark={m.gate} classList={{ "kanban-gate-marks__failed": m.effect === "failed" }}>
                                <span>
                                    {tr("kanban.gateMarks.line", { gate: gateName(m), effect: tr(EFFECT_KEYS[m.effect]), by: m.by, age: formatAge(Math.max(0, props.now - m.at)) })}
                                </span>
                                <Show when={m.quote}>{(q) => <span>{tr("kanban.gateMarks.quote", { text: q().text, person: q().person })}</span>}</Show>
                                <Show when={m.note}>
                                    {(note) => (
                                        <span class="warden-manager-dim">
                                            <Linkified text={note()} />
                                        </span>
                                    )}
                                </Show>
                            </li>
                        )}
                    </For>
                </ul>
            </section>
        </Show>
    );
}
