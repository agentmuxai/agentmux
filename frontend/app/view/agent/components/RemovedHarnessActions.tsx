// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What a person can do with an agent on a harness AgentMux no longer offers: move it to one that is offered, or delete it. An
// agent on a harness that another has replaced (Gemini CLI) is only offered the move, to its replacement.
// Both ask inside the row that offered them (a confirm panel, not a window). Moving makes a copy on the chosen harness
// (srv: `forkagentdefinition` with a provider): the old agent keeps its provider and its history until it is deleted.

import { ConfirmPanel } from "@/app/element/ui/ConfirmPanel";
import { Button } from "@/app/element/ui/Button";
import { Select } from "@/app/element/ui/inputs";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { PROVIDERS } from "@/app/view/agent/providers";
import { createSignal, Show, type JSX } from "solid-js";
import "./removed-harness-actions.scss";

/** The harnesses an agent can move to: every one AgentMux offers, by its name. */
export function offeredHarnesses(): { value: string; label: string }[] {
    return Object.values(PROVIDERS)
        .map((p) => ({ value: p.id, label: p.displayName }))
        .sort((a, b) => a.label.localeCompare(b.label));
}

/** Why a move or a delete was refused, in the words a person reads (srv's refusals carry a code in front). */
function refusal(e: unknown): string {
    return (e instanceof Error ? e.message : String(e)).replace(/^[a-z]+: /i, "");
}

export function RemovedHarnessActions(props: {
    agentId: string;
    name: string;
    /** The harness that replaces the agent's own, which still works: the move is offered to it, and there is no delete. */
    replacedBy?: string;
    /** After the move or the delete: the list shows the change by itself, this is for what the caller keeps. */
    onChanged?: () => void;
}): JSX.Element {
    const [mode, setMode] = createSignal<"move" | "delete" | null>(null);
    const [target, setTarget] = createSignal(
        offeredHarnesses().find((h) => h.value === (props.replacedBy ?? "claude"))?.value ?? offeredHarnesses()[0]?.value ?? "",
    );
    const [failed, setFailed] = createSignal("");
    const run = async (work: () => Promise<unknown>) => {
        setFailed("");
        try {
            await work();
            setMode(null);
            props.onChanged?.();
        } catch (e) {
            setFailed(refusal(e));
        }
    };
    return (
        <div
            class="removed-harness-actions"
            data-testid="removed-harness-actions"
            // A press inside is the control's own: it is not a click on the row that holds it.
            onClick={(e) => e.stopPropagation()}
            onKeyDown={(e) => e.stopPropagation()}
        >
            <Show when={mode() === null}>
                <Button density="compact" data-testid="removed-harness-move" onClick={() => setMode("move")}>
                    {props.replacedBy ? t("removedHarness.moveReplaced", { name: PROVIDERS[props.replacedBy]?.displayName ?? props.replacedBy }) : t("removedHarness.move")}
                </Button>
                <Show when={!props.replacedBy}>
                    <Button density="compact" tone="danger" data-testid="removed-harness-delete" onClick={() => setMode("delete")}>
                        {t("removedHarness.delete")}
                    </Button>
                </Show>
            </Show>
            <Show when={mode() === "move"}>
                <ConfirmPanel
                    title={t("removedHarness.moveTitle", { name: props.name })}
                    confirmLabel={t("removedHarness.moveConfirm")}
                    cancelLabel={t("removedHarness.cancel")}
                    onCancel={() => setMode(null)}
                    onConfirm={() =>
                        run(() => RpcApi.ForkAgentDefinitionCommand(TabRpcClient, { source_id: props.agentId, branch_label: "", provider: target() }))
                    }
                >
                    <p>{t("removedHarness.moveBody")}</p>
                    <Select ariaLabel={t("removedHarness.moveTo")} value={target()} onChange={setTarget} options={offeredHarnesses()} />
                </ConfirmPanel>
            </Show>
            <Show when={mode() === "delete"}>
                <ConfirmPanel
                    destructive
                    title={t("removedHarness.deleteTitle", { name: props.name })}
                    confirmLabel={t("removedHarness.deleteConfirm")}
                    cancelLabel={t("removedHarness.cancel")}
                    onCancel={() => setMode(null)}
                    onConfirm={() => run(() => RpcApi.DeleteAgentDefinitionCommand(TabRpcClient, { id: props.agentId }))}
                >
                    <p>{t("removedHarness.deleteBody")}</p>
                </ConfirmPanel>
            </Show>
            <Show when={failed()}>
                <div class="removed-harness-actions__error" role="alert">
                    {failed()}
                </div>
            </Show>
        </div>
    );
}
