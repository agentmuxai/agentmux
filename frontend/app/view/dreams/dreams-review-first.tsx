// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The per-memory override of Memory → Dreams (docs/specs/SPEC_DREAMS_V2_AUTONOMOUS_PASSES_AND_HISTORY_2026_12_09.md §2.4):
// with dreams applied on their own, a person can put one agent back on review first. Its passes still run both checks and
// then wait for the person, as in v1. It only ever makes a pass stricter, so the row is shown only in the autonomous mode.
// reactive-coverage: reads the `dreams:reviewfirst` setting, which the settings atom keeps current

import { createSignal, Show, type JSX } from "solid-js";
import { Notice, Select, Switch } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { getSettingsKeyAtom } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { errorText, reviewFirstOf, withReviewFirst } from "./dreams-model";
import type { DreamAgent } from "./dreams-controls";

export function ReviewFirstRow(props: { agents: DreamAgent[] }): JSX.Element {
    const held = () => reviewFirstOf(getSettingsKeyAtom("dreams:reviewfirst")());
    const [agent, setAgent] = createSignal("");
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const nameOf = (a: DreamAgent) => a.name || a.slug || a.id;
    const options = () => [
        { value: "", label: t("memory.dreams.reviewFirst.choose") },
        ...props.agents.map((a) => ({
            value: a.id,
            label: held().includes(a.id) ? t("memory.dreams.reviewFirst.marked", { name: nameOf(a) }) : nameOf(a),
        })),
    ];
    const turn = (on: boolean) => {
        setBusy(true);
        setError(null);
        Promise.resolve(RpcApi.SetConfigCommand(TabRpcClient, { "dreams:reviewfirst": withReviewFirst(held(), agent(), on) }))
            .catch((e) => setError(t("memory.dreams.reviewFirst.failed", { error: errorText(e) })))
            .finally(() => setBusy(false));
    };
    return (
        <>
            <div class="dreams-control-row">
                <Select ariaLabel={t("memory.dreams.reviewFirst.agent")} value={agent()} options={options()} onChange={setAgent} />
                <Show when={agent() !== ""}>
                    <Switch
                        checked={held().includes(agent())}
                        disabled={busy()}
                        ariaLabel={t("memory.dreams.reviewFirst.switch")}
                        onChange={turn}
                    />
                    <span class="dreams-control-label">{t("memory.dreams.reviewFirst.switch")}</span>
                    <span class="dreams-control-note">{t("memory.dreams.reviewFirst.note")}</span>
                </Show>
            </div>
            <Show when={error()}>
                <Notice tone="danger">{error()}</Notice>
            </Show>
        </>
    );
}
