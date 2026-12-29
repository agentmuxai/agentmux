// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The stopped pane of an agent Move in created: it waits, with no process, until the person starts it. */
import { t } from "@/app/i18n/i18n";
import { refusalWords } from "@/app/notification/action-failed";
import { Button } from "@/app/element/ui";
import { setBlockMeta } from "@/app/store/block-meta";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { agentMountSettled } from "@/app/tab/agent-mount-watch";
import { createSignal, onMount, Show, type JSX } from "solid-js";
import "./AgentHeldPane.scss";

/** Block meta on a Move in agent pane created stopped; the backend clears it when the agent starts. */
export const HELD_META_KEY = "moveIn:held";

export const AgentHeldPane = (props: { blockId: string; agentId: string; name: string }): JSX.Element => {
    // reactive-coverage: one-shot the held card reads nothing and starts the agent only when Start is clicked; onMount only settles the agent view's mount watch.
    // This pane stands in for the agent view the mount watch waits for; without this the stalled "history is loading" banner appears over a stopped agent.
    onMount(() => agentMountSettled(props.blockId));
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const start = async () => {
        setBusy(true);
        setError(null);
        try {
            await RpcApi.AgentStartCommand(TabRpcClient, { agent_id: props.agentId });
            await setBlockMeta(props.blockId, {
                "moveIn:held": null,
                "agent:desired": "running",
            } as unknown as MetaType);
        } catch (e) {
            setError(refusalWords(e instanceof Error ? e.message : String(e)));
        } finally {
            setBusy(false);
        }
    };
    return (
        <div class="agent-held-pane" data-testid="agent-held-pane">
            <div class="agent-held-pane__box">
                <div class="agent-held-pane__name">{props.name}</div>
                <p class="agent-held-pane__note">{t("moveIn.held.note")}</p>
                <p class="agent-held-pane__hint">{t("moveIn.held.hint")}</p>
                <Show when={error()}>
                    {(why) => <p class="agent-held-pane__error">{t("moveIn.held.failed", { reason: why() })}</p>}
                </Show>
                <Button tone="accent" pending="lock" disabled={busy()} onClick={() => start()} data-testid="agent-held-start">
                    {t("moveIn.held.start", { name: props.name })}
                </Button>
            </div>
        </div>
    );
};
