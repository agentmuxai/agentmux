// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The one-line warning, and the composer strip with Ollama's reported window in place of a larger one the CLI assumed.
 * The form and the pane both use it. A model that is not a loopback Ollama model is left as it was.
 */

// reactive-coverage: one-shot the served window and the startup size are read when the model or the agent changes; neither has an srv event, and a model started later shows the next time the form opens
import { createResource, Show, splitProps, type Accessor, type JSX } from "solid-js";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { AgentComposerStrip } from "./AgentComposerStrip";
import { useLocalModels } from "./agent-create-local-models";
import { contextMeterNote, contextShortfallText, isOllamaLoopback, servedContextTokens } from "./local-context";

type StripProps = Parameters<typeof AgentComposerStrip>[0];

/** The served context, and the warning when the startup instructions do not fit. The launch cost is read only once a context is known. */
export function useLocalContext(agentId: Accessor<string>, baseUrl: Accessor<string>, model: Accessor<string>) {
    const models = useLocalModels(() => isOllamaLoopback(baseUrl()));
    const context = () => servedContextTokens(models(), baseUrl(), model());
    const [cost] = createResource(
        () => {
            const id = agentId();
            return context() != null && id ? id : undefined;
        },
        async (id) => {
            try {
                const found = await RpcApi.MemoryLaunchCostCommand(TabRpcClient, { agent_id: id });
                return found.delivered_by_file ? found.total_tokens_est : null;
            } catch {
                return null;
            }
        },
    );
    const warning = () => contextShortfallText(context(), cost() ?? null);
    return { context, warning };
}

function LocalContextLine(props: { text: Accessor<string | null> }): JSX.Element {
    return (
        <Show when={props.text()}>
            {(text) => (
                <p class="agent-local-context" role="status" data-testid="local-context-warning">
                    {text()}
                </p>
            )}
        </Show>
    );
}

/** The form's warning, under the endpoint. Nothing shows until a served context is smaller than the startup instructions. */
export function LocalContextNotice(props: { agentId: string; baseUrl: Accessor<string>; model: Accessor<string> }): JSX.Element {
    const found = useLocalContext(() => props.agentId, props.baseUrl, props.model);
    return <LocalContextLine text={found.warning} />;
}

/**
 * The pane's strip. When Ollama reported a context, that is the meter's window and there is no Claude auto-compact
 * countdown. The warning sits on the line above.
 */
export function AgentLocalComposer(props: StripProps & { agentId: string; baseUrl: string; model: string }): JSX.Element {
    const [local, rest] = splitProps(props, ["agentId", "baseUrl", "model"]);
    const found = useLocalContext(
        () => local.agentId,
        () => local.baseUrl,
        () => local.model,
    );
    const served = () => found.context();
    return (
        <>
            <LocalContextLine text={found.warning} />
            <AgentComposerStrip
                {...rest}
                contextWindow={served() ?? rest.contextWindow}
                contextNote={served() != null ? contextMeterNote(served()!) : rest.contextNote}
                autoCompact={served() != null ? { kind: "off" } : rest.autoCompact}
            />
        </>
    );
}
