// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The models Ollama and LM Studio serve on this computer, as one-click choices in the New Agent form for a harness that can be
 * pointed at an endpoint of its own: a click fills the endpoint and the model. srv probes the two loopback addresses when
 * `omarchy.detect` runs, on every operating system. The list is empty when neither program answers. Nothing here starts a model.
 */

// reactive-coverage: one-shot the form reads the list once when it opens; a model started afterwards shows the next time it opens
import { createResource, For, Show, type Accessor, type JSX } from "solid-js";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { LocalModel } from "@/types/rpc/LocalModel";

const PROGRAM_NAMES: Record<string, string> = { ollama: "Ollama", lmstudio: "LM Studio" };

/** What a model's button says: its name and the program that serves it. */
export function localModelLabel(model: LocalModel): string {
    return t("agentCreate.local.use", { model: model.id, program: PROGRAM_NAMES[model.source] ?? model.source });
}

/** The models on this computer, fetched once the form is for a harness that takes an endpoint; never throws. */
export function useLocalModels(enabled: Accessor<boolean>): Accessor<LocalModel[]> {
    const [models] = createResource(enabled, async (on) => {
        if (!on) return [];
        try {
            return (await RpcApi.OmarchyDetectCommand(TabRpcClient)).localModels ?? [];
        } catch {
            return [];
        }
    });
    return () => models() ?? [];
}

export function LocalModelsField(props: { models: Accessor<LocalModel[]>; disabled: Accessor<boolean>; onUse: (model: LocalModel) => void }): JSX.Element {
    return (
        <Show when={props.models().length > 0}>
            <div class="agent-create-form-field" role="group" aria-labelledby="create-from-template-local-models-label">
                <span class="agent-create-form-label" id="create-from-template-local-models-label">
                    {t("agentCreate.local.label")}
                </span>
                <div class="agent-create-form-choices">
                    <For each={props.models()}>
                        {(model) => (
                            <Button
                                density="compact"
                                disabled={props.disabled()}
                                onClick={() => props.onUse(model)}
                                data-testid="create-from-template-local-model"
                            >
                                {localModelLabel(model)}
                            </Button>
                        )}
                    </For>
                </div>
                <span class="agent-create-form-note">{t("agentCreate.local.note")}</span>
            </div>
        </Show>
    );
}
