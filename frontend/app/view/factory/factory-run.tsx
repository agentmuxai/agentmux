// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// "▶ Run" for a made factory. A factory does nothing by itself: Run asks one agent, named and free, to staff it and start its
// waiting work. That press is the person's approval, so the panel says all of what it asks for; it does not count on the card
// for making an agent, which a saved "always allow" or a setting skips.
//
// reactive-coverage: one-shot the seats are read when the panel opens, to preselect the lead; the agents and their states are the live runtime rows.

import { createMemo, createSignal, onMount, Show } from "solid-js";

import { Button, ConfirmPanel, Select } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { sharedAgentRuntime } from "@/app/store/agent-runtime-live";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

import { MAKE_GUARD_MS, useFactoryTemplates, type FactoryTemplateOption } from "./factory-templates";

/** What Run sends: fixed words, the template's id and the board's slug. Nothing a template or a person wrote enters it. */
export function factoryRunBrief(templateId: string, slug: string): string {
    return `Run the factory on board ${slug.trim()}, made from the template ${templateId.trim()}. Read its plan with Factory template. For each seat in its staffing that has no agent on this board, make one with Agents create and seat it with the Factory tool's staff action. Then start waiting work with Factory assign_next. Say in this pane what you made and started, and how to stop or undo it.`;
}

/** Whether a factory made from `template` has anyone to ask: a preview and a template with no seats have no Run. */
export function factoryCanRun(template: FactoryTemplateOption | undefined): boolean {
    return !!template && !template.preview && (template.staffing?.length ?? 0) > 0;
}

/** The agents that can be asked now: open in a pane and between turns. */
function freeAgents() {
    return sharedAgentRuntime()
        .rows()
        .filter((row) => row.state === "idle" && !!row.block_id);
}

/** The pane's Run: offered while the factory shown has seats to staff, and open only on the board it was pressed for. */
export function useFactoryRun(templateOf: () => string | undefined, slug: () => string | null) {
    const { templates } = useFactoryTemplates();
    const [running, setRunning] = createSignal<string | null>(null);
    const template = () => {
        const found = templates().find((next) => next.id === templateOf());
        return factoryCanRun(found) ? found : undefined;
    };
    return {
        onRun: () => (template() ? () => setRunning(slug()) : undefined),
        open: () => (running() !== null && running() === slug() ? template() : undefined),
        close: () => setRunning(null),
    };
}

/** The Run panel under the pane's toolbar, while it is open. `onSent` gets the line saying who has the request. */
export function FactoryRunSlot(props: {
    run: ReturnType<typeof useFactoryRun>;
    slug: string | null;
    boards: readonly { slug: string; name: string }[];
    onSent: (note: string) => void;
    /** Opens a new agent pane to make one in, for when none is free. */
    onCreateAgent: () => Promise<void>;
}) {
    return (
        <Show when={props.run.open()} keyed>
            {(template) => (
                <FactoryRunPanel
                    slug={props.slug ?? ""}
                    boardName={props.boards.find((b) => b.slug === props.slug)?.name ?? props.slug ?? ""}
                    template={template}
                    onClose={props.run.close}
                    onCreateAgent={props.onCreateAgent}
                    onSent={(name) => {
                        props.run.close();
                        props.onSent(t("factory.run.sent", { name }));
                    }}
                />
            )}
        </Show>
    );
}

export function FactoryRunPanel(props: {
    slug: string;
    boardName: string;
    template: FactoryTemplateOption;
    onSent: (agentName: string) => void;
    onClose: () => void;
    onCreateAgent?: () => Promise<void>;
}) {
    const opened = Date.now();
    const free = createMemo(freeAgents);
    const [chosen, setChosen] = createSignal<string | null>(null);
    // The foreman first, then the leaders.
    const [leads, setLeads] = createSignal<readonly string[]>([]);
    const [error, setError] = createSignal<string | null>(null);
    onMount(() => {
        void Promise.resolve()
            .then(() => RpcApi.ListAgentDefinitionsCommand(TabRpcClient))
            .then((defs) => setLeads(["foreman", "leader"].flatMap((role) => (defs ?? []).filter((d) => d.seat?.role === role).map((d) => d.id))))
            // No seats: nobody is preselected, and the person picks.
            .catch(() => undefined);
    });
    // The person's pick, else the foreman or a leader that is free. Never merely the first agent found.
    const target = () => {
        const picked = free().find((row) => row.agent_id === chosen());
        const lead = leads().map((id) => free().find((row) => row.agent_id === id)).find(Boolean);
        return picked ?? (chosen() === null ? lead : undefined);
    };
    const seats = () => (props.template.staffing ?? []).map((s) => s.seat).join(", ");

    // With no free agent the panel offers to make one, and becomes the Run question by itself once one is free.
    const nobody = () => !!props.onCreateAgent && free().length === 0;
    const [creating, setCreating] = createSignal(false);
    const create = async () => {
        setError(null);
        try {
            await props.onCreateAgent?.();
            setCreating(true);
        } catch (e) {
            setError(String((e as Error).message ?? e));
        }
    };

    const run = async () => {
        if (Date.now() - opened < MAKE_GUARD_MS) return;
        const agent = target();
        if (!agent?.block_id) {
            setError(t("factory.run.pickFirst"));
            return;
        }
        setError(null);
        try {
            await RpcApi.AgentInputCommand(TabRpcClient, { blockid: agent.block_id, message: factoryRunBrief(props.template.id, props.slug) });
            props.onSent(agent.name);
        } catch {
            setError(t("factory.run.sendFailed", { name: agent.name }));
        }
    };

    return (
        <ConfirmPanel
            operatorOnly
            class="factory-run"
            title={nobody() ? `No agent is free to run “${props.boardName}”` : t("factory.run.title", { name: props.boardName })}
            headless={nobody()}
            confirmLabel={nobody() ? "Create an agent" : t("factory.run.button")}
            cancelLabel={t("factory.run.cancel")}
            onConfirm={() => (nobody() ? create() : run())}
            onCancel={props.onClose}
        >
            <Show
                when={free().length > 0}
                fallback={
                    <p>
                        {!nobody()
                            ? t("factory.run.noneFree")
                            : creating()
                              ? "Set the agent up in the new pane. When it is ready and waiting, this turns into the Run question."
                              : "Create one, or wait for a busy one to finish."}
                    </p>
                }
            >
                <Select
                    density="compact"
                    ariaLabel={t("factory.run.who")}
                    value={target()?.agent_id ?? ""}
                    onChange={(id) => setChosen(id || null)}
                    options={[{ value: "", label: t("factory.run.who") }, ...free().map((row) => ({ value: row.agent_id, label: row.name }))]}
                />
                <p>{t("factory.run.asks", { name: target()?.name ?? t("factory.run.theAgent"), seats: seats() })}</p>
                <p>{t("factory.run.costs")}</p>
            </Show>
            <Show when={error()}>
                <p class="factory-look__error" role="alert">
                    {error()}
                </p>
            </Show>
        </ConfirmPanel>
    );
}
