// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The dropup's state: its signals, the two DOM refs, what the pane is configured to run, and the labels and
 * the change that follow from it. Nothing here makes an effect; the hook groups that do take this object.
 */

import { createMemo, createSignal } from "solid-js";
import { labelFromId } from "../../../agent-model/model-tag";
import { createReplyFacts } from "./runtime-dropup-reply";
import { getRuntimeConfig, providerSupportsModelFlag } from "../buildRuntimeArgs";
import { getProvider, type ProviderModel } from "../providers";
import type { RuntimeAgreement } from "../process-runtime";
import { patchRuntime } from "../runtime-apply";
import { PROVIDER_FLAGS_META_KEY } from "../launch-args";
import { codexEffort, codexModeFor, effectiveRuntime, effortApplies, hasContainerModes } from "../runtime-capabilities";
import type { AgentRuntimeConfig, PermissionMode } from "../../../agent-model/types";
import { createHarnessFacts } from "./runtime-dropup-harness";
import { createRuntimeWriters } from "./runtime-dropup-writes";
import { createRoutePanel, routeModelOf } from "./runtime-dropup-routes";
import {
    EFFORT_OPTIONS,
    FALLBACK_MODEL_OPTIONS,
    MODE_OPTIONS,
    type AgentRuntimeDropupProps,
} from "./runtime-dropup-options";

/** The dropup's signals. */
function createDropupSignals() {
    const [open, setOpen] = createSignal(false);
    const [selectedOptIndex, setSelectedOptIndex] = createSignal(0);
    // Why the last change did not apply, or null. The menu shows what was
    // REQUESTED (`agent:runtime`); when applying it failed — the process may be
    // running something else — it says so instead of looking fine.
    const [applyError, setApplyError] = createSignal<string | null>(null);
    // The model the last reply of the running process came from, as srv says (`useRuntimeAgreement` sets it).
    const [observedModel, setObservedModel] = createSignal<string | null>(null);
    const [shownAgreement, setShownAgreement] = createSignal<RuntimeAgreement>({ kind: "unknown" });
    // The trigger's width while the panel is open: what it was when it opened.
    // Its label changes with every pick, and the composer strip lays its slots
    // out by measured width, so a trigger that resized could move, or move to
    // another row, and take the panel (anchored to it) along.
    const [heldWidth, setHeldWidth] = createSignal<number | null>(null);
    return {
        open,
        setOpen,
        selectedOptIndex,
        setSelectedOptIndex,
        applyError,
        setApplyError,
        shownAgreement,
        setShownAgreement,
        observedModel,
        setObservedModel,
        heldWidth,
        setHeldWidth,
    };
}

export function createDropupState(props: AgentRuntimeDropupProps) {
    const sig = createDropupSignals();
    const runtime = (): AgentRuntimeConfig => getRuntimeConfig(props.blockAtom()?.meta);

    const { updateRuntime, migrateModel } = createRuntimeWriters(props, sig.setApplyError);
    const harness = createHarnessFacts(props, sig.setApplyError, updateRuntime);
    const { isHarness, pickHarness } = harness;

    // Codex's model list comes from its account's cache, which a fresh sign-in
    // only gets on its first turn: fetch it again (throttled) as a Codex
    // process starts, and when this menu opens.
    const isCodex = () => getProvider(props.providerId)?.id === "codex";
    // A CLI never given `--model` runs its own (only its definition's reaches it): the stored one is a placeholder.
    const takesModel = () => providerSupportsModelFlag(getProvider(props.providerId)?.id ?? props.providerId);
    const modelOptions = (): ProviderModel[] => {
        if (isHarness()) return harness.models();
        return takesModel() ? (getProvider(props.providerId)?.models ?? FALLBACK_MODEL_OPTIONS) : [];
    };

    // "" is no model named: the CLI picks (Codex before its account's list is known).
    const modelLabel = (value: string): string =>
        modelOptions().find((o) => o.value === value)?.label ?? (value === "" ? "CLI default" : value);
    const effortLabel = (value: string): string =>
        isHarness() ? harness.effortLabel(value) : (EFFORT_OPTIONS.find((o) => o.value === value)?.label ?? value);
    const modeLabel = (value: string): string =>
        isCodex()
            ? codexModeFor(value as PermissionMode).label
            : (MODE_OPTIONS.find((o) => o.value === value)?.label ?? value);

    // What the process actually runs. An agent definition's own `--model` /
    // `--effort` (appended after the runtime's) win over the stored selection, so
    // the menu shows THAT — it must never claim a selection the definition
    // overrides. Picking something here removes the overriding flag from this
    // pane (`patchRuntime`), so the pick then holds.
    const named = () => (takesModel() || isHarness() ? runtime() : { ...runtime(), model: "" });
    const containerModes = (): boolean => hasContainerModes(props.providerId, props.blockAtom()?.meta?.["agentMode"]);
    const shown = (): AgentRuntimeConfig =>
        effectiveRuntime(named(), props.blockAtom()?.meta?.[PROVIDER_FLAGS_META_KEY], containerModes());
    const runningModel = (): string => (isHarness() ? harness.runningModel() : shown().model);
    // The effort the agent runs at. Codex: the selection when its model takes
    // it, otherwise that model's default (codexEffort).
    const runningEffort = (): string =>
        isHarness()
            ? harness.runningEffort()
            : isCodex()
              ? (codexEffort(runningModel(), shown().effort).effort ?? shown().effort)
              : shown().effort;

    // The model that really answers when the agent is on a model route (srv writes it on the pane at each launch).
    const routeModel = () => routeModelOf(props.blockAtom()?.meta);
    const routes = createRoutePanel(props);

    const { replyModel, replyMismatchId } = createReplyFacts(props, sig, shown, routeModel);
    const compactSummary = (): string => {
        if (isHarness()) {
            const effort = runningEffort();
            const model = routeModel()?.label ?? (runningModel() ? modelLabel(runningModel()) : "Model");
            return [model, ...(effort ? [effortLabel(effort)] : [])].join(" · ");
        }
        const r = shown();
        // Effort is left out when it does nothing for this pane: the label says
        // what the agent runs, and "Haiku · high" would claim an effort it never gets.
        // With no model named to the CLI, its last reply says which it used.
        const own = !takesModel() && !r.model && props.lastReplyModel;
        const asked = routeModel()?.label ?? (own ? labelFromId(own) : modelLabel(r.model));
        const answered = replyMismatchId();
        const parts = [modeLabel(r.permissionMode), answered ? `${labelFromId(answered)} (asked ${asked})` : asked];
        if (effortApplies(props.providerId, runningModel())) parts.push(effortLabel(runningEffort()));
        return parts.join(" · ");
    };

    return {
        props,
        ...sig,
        runtime,
        updateRuntime,
        migrateModel,
        isCodex,
        isHarness,
        harnessLevels: harness.levels,
        pickHarness,
        modelOptions,
        takesModel,
        routeModel,
        routes,
        modelLabel,
        effortLabel,
        modeLabel,
        containerModes,
        shown,
        runningModel,
        runningEffort,
        compactSummary,
        replyModel,
        replyMismatchId,
        /** The trigger button and the floating panel, set by the view. */
        referenceEl: undefined as HTMLButtonElement | undefined,
        floatingEl: undefined as HTMLDivElement | undefined,
    };
}

export type DropupState = ReturnType<typeof createDropupState>;
