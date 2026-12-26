// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The controls at the top of Memory → Dreams (docs/specs/SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md §9):
// the switch that turns Dreams on (they are off until the person does, and while off nothing is sent to a model) and
// the mode, in one row; "Dream now" and the per-agent review-first switch sit in the Passes group.
// Both are the person's: srv takes `agent:memory:dream_now` from the AgentMux window only.
// reactive-coverage: the switch reads the `dreams:enabled` setting, which the settings atom keeps current; the list
// above it is read again when a dream is queued

import { createSignal, Show, type JSX } from "solid-js";
import { Button, Notice, Select, Switch } from "@/app/element/ui";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { getSettingsKeyAtom } from "@/app/store/global";
import { ALL_AGENTS, createDreamAll, DreamAllError, DreamAllPlanPanel, DreamAllProgress } from "./dreams-all";
import { errorText, modeOf, MODES, shownMode, type DreamMode } from "./dreams-model";
import { ReviewFirstRow } from "./dreams-review-first";

export interface DreamAgent {
    id: string;
    name: string;
    slug: string;
}

const modeNoteOf = (mode: DreamMode): string => t(MODES.find((m) => m.id === mode)?.noteKey ?? "memory.dreams.mode.offNote");

/** The switch and the mode in one compact row; their longer notes are the row's tooltips. */
export function DreamTopControls(props: { secondModel: boolean | null }): JSX.Element {
    const enabled = () => getSettingsKeyAtom("dreams:enabled")() === true;
    const chosen = () => modeOf(getSettingsKeyAtom("dreams:mode")());
    const [switching, setSwitching] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const mode = () => shownMode(chosen(), props.secondModel);
    const switchNote = () => t(enabled() ? "memory.dreams.switch.on" : "memory.dreams.switch.off");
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

    return (
        <div class="dreams-controls dreams-top-controls">
            <div class="dreams-control-row dreams-top-row">
                <span class="dreams-switch-control" {...tip(switchNote())}>
                    <Switch
                        checked={enabled()}
                        disabled={switching()}
                        ariaLabel={t("memory.dreams.switch.label")}
                        onChange={turn}
                    />
                    <span class="dreams-control-label">{t("memory.dreams.switch.label")}</span>
                </span>
                <span class="dreams-mode-control" {...tip(modeNoteOf(mode()))}>
                    <Select
                        ariaLabel={t("memory.dreams.mode.label")}
                        aria-description={modeNoteOf(mode())}
                        value={mode()}
                        disabled={switching()}
                        options={MODES.map((m) => ({ value: m.id, label: t(m.labelKey) }))}
                        onChange={setMode}
                    />
                </span>
            </div>
            <Show when={props.secondModel === false && chosen() !== "off"}>
                <p class="dreams-control-note">{t("memory.dreams.mode.noSecondModel")}</p>
            </Show>
            <Show when={error()}>
                <Notice tone="danger">{error()}</Notice>
            </Show>
        </div>
    );
}

/** The per-agent override, when dreams apply on their own, and the "Dream now" row, at the top of Passes. */
export function DreamPassControls(props: { agents: DreamAgent[]; secondModel: boolean | null; onQueued: () => void }): JSX.Element {
    const chosen = () => modeOf(getSettingsKeyAtom("dreams:mode")());
    const enabled = () => getSettingsKeyAtom("dreams:enabled")() === true;
    const [agent, setAgent] = createSignal("");
    const [asking, setAsking] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const [queued, setQueued] = createSignal<"running" | "waiting" | null>(null);
    const all = createDreamAll(() => props.onQueued());
    const allChosen = () => agent() === ALL_AGENTS;
    const nothingForAll = () => (all.plan()?.will_dream ?? 0) === 0;
    const ask = () => {
        if (allChosen()) {
            setError(null);
            void all.start();
            return;
        }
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
        { value: ALL_AGENTS, label: t("memory.dreams.all.option") },
        // Global Memory has no agent of its own: srv takes the id `global` as its pass (dream_global_run.rs).
        { value: "global", label: t("memory.dreams.memory.global") },
        ...props.agents.map((a) => ({ value: a.id, label: a.name || a.slug || a.id })),
    ];

    return (
        <div class="dreams-pass-controls">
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
                        // Fresh numbers each time it is chosen: agents have worked since the last read.
                        if (id === ALL_AGENTS) void all.read();
                    }}
                />
                <Button
                    density="compact"
                    tone="accent"
                    busy={asking() || all.busy()}
                    disabled={asking() || all.busy() || agent() === "" || (allChosen() && nothingForAll())}
                    onClick={ask}
                >
                    {t("memory.dreams.now.button")}
                </Button>
            </div>
            {/* While passes run and there is nothing more to start, the progress line below says it all. */}
            <Show when={allChosen() && !(nothingForAll() && (all.plan()?.batch?.open ?? 0) > 0) && all.plan()}>
                {(plan) => <DreamAllPlanPanel plan={plan()} />}
            </Show>
            <Show when={all.plan()?.batch}>
                {(batch) => (
                    <Show when={batch().open + batch().waiting_for_limit > 0 || allChosen()}>
                        <DreamAllProgress batch={batch()} dreamsOn={enabled()} busy={all.busy()} onStop={() => void all.stop()} />
                    </Show>
                )}
            </Show>
            <DreamAllError state={all} />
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
