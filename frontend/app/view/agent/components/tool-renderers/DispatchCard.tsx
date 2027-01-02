// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * DispatchCard — renders an Agent/Task/Workflow tool call as a compact card
 * showing the live dispatch state (name, running/done, member count for a
 * Workflow) that the Swarm panel already tracks for the same call, instead
 * of the generic CompactResult JSON dump.
 *
 * The dispatch is supplied via `ToolRenderContext.dispatchMatch` — an
 * ordinal match (see `activity/dispatch-correlation.ts`), not an exact id
 * link. When no confident match was found, falls back to `CompactResult`,
 * unchanged from today's behavior.
 */

import { Show, type JSX } from "solid-js";
import { createNewPaneBlock } from "@/app/store/block-layout-actions";
import type { AgentDispatch } from "../../../swarm/swarm-model";
import type { ToolNode } from "../../../../agent-model/types";
import { renderAgent, renderTask, renderWorkflow } from "./builtins";
import { byKind, type ToolRenderContext, type ToolRendererEntry } from "./registry";
import { t } from "@/app/i18n/i18n";

// No-match fallback must reproduce the SAME per-kind rendering the
// priority-0 builtins give every OTHER Agent/Task/Workflow call (the report as
// markdown, no-result gating) — not a bare CompactResult, which loses both
// (reagent/codex P1 on PR #2676, when the body also carried the description,
// now in the row header; hits the
// Agent History tab unconditionally, since correlation is designed to never
// match there).
function renderFallback(node: ToolNode): JSX.Element {
    switch (node.tool) {
        case "Workflow":
            return renderWorkflow(node);
        case "Task":
            return renderTask(node);
        default:
            return renderAgent(node);
    }
}

function openSwarmPane(): void {
    void createNewPaneBlock({ meta: { view: "swarm" } });
}

function DispatchCardView(props: { dispatch: AgentDispatch }): JSX.Element {
    const isWorkflow = () => props.dispatch.kind === "workflow";
    const isRunning = () => props.dispatch.status === "running";
    const name = () => props.dispatch.dispatch_name ?? (isWorkflow() ? "Workflow" : "Subagent");

    return (
        <div
            class="agent-dispatch-card"
            classList={{ "agent-dispatch-card-running": isRunning(), "agent-dispatch-card-done": !isRunning() }}
            role="button"
            tabindex="0"
            onClick={openSwarmPane}
            onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    openSwarmPane();
                }
            }}
        >
            <span class="agent-dispatch-card-status-icon">{isRunning() ? "⏳" : "✓"}</span>
            <span class="agent-dispatch-card-name">{name()}</span>
            <Show when={isWorkflow()}>
                <span class="agent-dispatch-card-members">
                    {t("dispatchCard.membersDone", { done: props.dispatch.members_done, total: props.dispatch.member_count })}
                </span>
            </Show>
            <span class="agent-dispatch-card-view-link">{t("dispatchCard.viewInSwarm")}</span>
        </div>
    );
}

function DispatchCard(props: { node: ToolNode; ctx?: ToolRenderContext }): JSX.Element {
    return (
        <Show when={props.ctx?.dispatchMatch} fallback={renderFallback(props.node)}>
            {(d) => <DispatchCardView dispatch={d()} />}
        </Show>
    );
}

DispatchCard.displayName = "DispatchCard";

// Registered (tool-renderers/index.ts) above the priority-0 Agent/Task/Workflow
// built-ins in builtins.tsx — wins whenever a confident dispatch match exists;
// its own internal fallback covers the no-match case, so the priority-0
// builtins remain reachable only as defense-in-depth if this entry were
// ever removed.
export const dispatchCardRenderer: ToolRendererEntry = {
    priority: 10,
    label: "dispatch:card",
    match: byKind("Agent", "Task", "Workflow"),
    render: (node, ctx) => <DispatchCard node={node} ctx={ctx} />,
};
