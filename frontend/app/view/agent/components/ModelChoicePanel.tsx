// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A first prompt held because the model the pane asked for is a local one and its harness would run a hosted model
 * instead (#49491). Nothing is sent until the person answers: "Use <hosted> this time" sends it on the hosted model for
 * this run; "Stop" leaves it unsent so they can change the model or stop the agent.
 *
 * srv writes the choice to the pane's block meta (`agent:model-choice`), naming both models; the answer goes back as
 * `agent.modelChoice` (`AcpController::resolve_model_choice`).
 */

import { Show, createSignal, type Accessor, type JSX } from "solid-js";
import { Button } from "@/app/element/ui/Button";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

export const MODEL_CHOICE_META_KEY = "agent:model-choice";

export interface ModelChoice {
    /** The local model the pane asked for. */
    asked: string;
    /** The hosted model the harness would run instead. */
    hosted: string;
}

/** The held choice on a pane's block meta, or undefined when none is held. */
export function modelChoiceOf(meta: MetaType | undefined): ModelChoice | undefined {
    const raw = meta?.[MODEL_CHOICE_META_KEY];
    if (!raw || typeof raw !== "object") return undefined;
    const choice = raw as Record<string, unknown>;
    const asked = typeof choice.asked === "string" ? choice.asked.trim() : "";
    const hosted = typeof choice.hosted === "string" ? choice.hosted.trim() : "";
    return asked && hosted ? { asked, hosted } : undefined;
}

interface ModelChoicePanelProps {
    blockId: string;
    /** The pane's own block meta, e.g. `block()?.meta`. */
    meta: Accessor<MetaType | undefined>;
}

export const ModelChoicePanel = (props: ModelChoicePanelProps): JSX.Element => {
    const [answering, setAnswering] = createSignal<"accept_hosted" | "stop" | null>(null);
    const [failed, setFailed] = createSignal<string | null>(null);

    const answer = async (choice: "accept_hosted" | "stop") => {
        if (answering()) return;
        setAnswering(choice);
        setFailed(null);
        try {
            await RpcApi.AgentModelChoiceCommand(TabRpcClient, { block_id: props.blockId, choice });
            // srv clears the pane's meta with the answer; the panel goes with it.
        } catch (e) {
            setFailed(`could not answer the model choice: ${e instanceof Error ? e.message : String(e)}`);
        } finally {
            setAnswering(null);
        }
    };

    return (
        <Show when={modelChoiceOf(props.meta())}>
            {(choice) => (
                <div class="agent-model-choice-panel" role="alertdialog" aria-live="polite" aria-label="Choose a model">
                    <div class="agent-model-choice-text">
                        This agent is set to run <strong>{choice().asked}</strong>, a local model, but its harness would run{" "}
                        <strong>{choice().hosted}</strong> instead. Nothing has been sent.
                    </div>
                    <div class="agent-model-choice-actions">
                        <Button
                            density="compact"
                            disabled={answering() !== null}
                            onClick={() => void answer("accept_hosted")}
                            title={`Send this prompt to ${choice().hosted} for this run`}
                        >
                            {answering() === "accept_hosted" ? "Sending…" : `Use ${choice().hosted} this time`}
                        </Button>
                        <Button density="compact" disabled={answering() !== null} onClick={() => void answer("stop")} title="Leave the prompt unsent and stop the agent">
                            Stop
                        </Button>
                    </div>
                    <Show when={failed()}>
                        <div class="agent-model-choice-error" role="alert">
                            {failed()}
                        </div>
                    </Show>
                </div>
            )}
        </Show>
    );
};

ModelChoicePanel.displayName = "ModelChoicePanel";
