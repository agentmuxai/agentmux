// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The controls at the top of Memory → Dreams (docs/specs/SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md §9):
// the switch that turns Dreams on (they are off until the person does, and while off nothing is sent to a model) and
// "Dream now" for one agent. Both are the person's: srv takes `agent:memory:dream_now` from the AgentMux window only.
// reactive-coverage: the switch reads the `dreams:enabled` setting, which the settings atom keeps current; the list
// above it is read again when a dream is queued

import { createSignal, Show, type JSX } from "solid-js";
import { Button, Notice, Select, Switch } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { getSettingsKeyAtom } from "@/app/store/global";
import { errorText, modeOf, MODES, shownMode, type DreamMode } from "./dreams-model";
import { ReviewFirstRow } from "./dreams-review-first";

export interface DreamAgent {
    id: string;
    name: string;
    slug: string;
}

/** The mode select with its note, and the line that says why dreams wait when no second model can check them. */
function ModeRows(props: { chosen: DreamMode; secondModel: boolean | null; disabled: boolean; onChange: (value: string) => void }): JSX.Element {
    const mode = () => shownMode(props.chosen, props.secondModel);
    return (
        <>
            <div class="dreams-control-row">
                <Select
                    ariaLabel={t("memory.dreams.mode.label")}
                    value={mode()}
                    disabled={props.disabled}
                    options={MODES.map((m) => ({ value: m.id, label: t(m.labelKey) }))}
                    onChange={props.onChange}
                />
                <span class="dreams-control-note">{t(MODES.find((m) => m.id === mode())?.noteKey ?? "memory.dreams.mode.offNote")}</span>
            </div>
            <Show when={props.secondModel === false && props.chosen !== "off"}>
                <p class="dreams-control-note">{t("memory.dreams.mode.noSecondModel")}</p>
            </Show>
        </>
    );
}

/** `secondModel`: srv says a second model can check a pass (`null`: not read yet). */
export function DreamControls(props: { agents: DreamAgent[]; secondModel: boolean | null; onQueued: () => void }): JSX.Element {
    const enabled = () => getSettingsKeyAtom("dreams:enabled")() === true;
    const chosen = () => modeOf(getSettingsKeyAtom("dreams:mode")());
    const [agent, setAgent] = createSignal("");
    const [switching, setSwitching] = createSignal(false);
    const [asking, setAsking] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const [queued, setQueued] = createSignal<"running" | "waiting" | null>(null);

    const turn = (on: boolean) => {
        setSwitching(true);
        setError(null);
        Promise.resolve(RpcApi.SetConfigCommand(TabRpcClient, { "dreams:enabled": on }))
            .catch((e) => setError(t("memory.dreams.switch.failed", { error: errorText(e) })))
            .finally(() => setSwitching(false));
    };
    const setMode = (value: string) => {
        setSwitching(true);
        setError(null);
        Promise.resolve(RpcApi.SetConfigCommand(TabRpcClient, { "dreams:mode": modeOf(value) satisfies DreamMode }))
            .catch((e) => setError(t("memory.dreams.mode.failed", { error: errorText(e) })))
            .finally(() => setSwitching(false));
    };
    const ask = () => {
        setAsking(true);
        setError(null);
        setQueued(null);
        RpcApi.DreamNowCommand(TabRpcClient, { agent_id: agent() })
            .then(
                () => {
                    setQueued(enabled() ? "running" : "waiting");
                    props.onQueued();
                },
                (e) => setError(t("memory.dreams.now.failed", { error: errorText(e) }))
            )
            .finally(() => setAsking(false));
    };
    const options = () => [
        { value: "", label: t("memory.dreams.now.choose") },
        ...props.agents.map((a) => ({ value: a.id, label: a.name || a.slug || a.id })),
    ];

    return (
        <div class="dreams-controls">
            <div class="dreams-control-row">
                <Switch
                    checked={enabled()}
                    disabled={switching()}
                    ariaLabel={t("memory.dreams.switch.label")}
                    onChange={turn}
                />
                <span class="dreams-control-label">{t("memory.dreams.switch.label")}</span>
                {/* Both notes sit in one cell, so the row is as tall as the longer one and does not move when it is turned. */}
                <span class="dreams-control-note">
                    <span class={enabled() ? "" : "dreams-note-unused"} aria-hidden={enabled() ? undefined : "true"}>
                        {t("memory.dreams.switch.on")}
                    </span>
                    <span class={enabled() ? "dreams-note-unused" : ""} aria-hidden={enabled() ? "true" : undefined}>
                        {t("memory.dreams.switch.off")}
                    </span>
                </span>
            </div>
            <ModeRows chosen={chosen()} secondModel={props.secondModel} disabled={switching()} onChange={setMode} />
            <Show when={shownMode(chosen(), props.secondModel) === "autonomous" && props.agents.length > 0}>
                <ReviewFirstRow agents={props.agents} />
            </Show>
            <div class="dreams-control-row">
                <Select
                    ariaLabel={t("memory.dreams.now.agent")}
                    value={agent()}
                    options={options()}
                    onChange={(id) => {
                        setAgent(id);
                        setQueued(null);
                    }}
                />
                <Button density="compact" tone="accent" busy={asking()} disabled={asking() || agent() === ""} onClick={ask}>
                    {t("memory.dreams.now.button")}
                </Button>
            </div>
            <Show when={error()}>
                <Notice tone="danger">{error()}</Notice>
            </Show>
            <Show when={queued()}>
                {(when) => (
                    <Notice tone="success">
                        {when() === "running" ? t("memory.dreams.now.queuedOn") : t("memory.dreams.now.queuedOff")}
                    </Notice>
                )}
            </Show>
        </div>
    );
}
