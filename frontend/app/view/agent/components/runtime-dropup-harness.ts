// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What the runtime menu reads of an ACP harness's pane: the model and effort it reports, the models it lists, and a pick. */

import { getProvider, type ProviderModel } from "../providers";
import { harnessEffortLevels, harnessPaneOf, isHarnessProvider, pickHarnessOption, type HarnessLevel } from "../harness-options";
import { rememberRuntime } from "../remembered-runtime";
import type { AgentRuntimeConfig } from "../../../agent-model/types";
import type { AgentRuntimeDropupProps } from "./runtime-dropup-options";

export function createHarnessFacts(
    props: AgentRuntimeDropupProps,
    setApplyError: (why: string | null) => void,
    updateRuntime: (patch: Partial<AgentRuntimeConfig>) => Promise<void>,
) {
    const isHarness = () => isHarnessProvider(props.providerId);
    const pane = () => harnessPaneOf(props.blockAtom()?.meta);
    const runningModel = (): string => pane()?.model?.current ?? "";

    // The models the harness reported. The pane's own model stays pickable, and shown, before the list has reached the catalog.
    const models = (): ProviderModel[] => {
        const reported = getProvider(props.providerId)?.models ?? [];
        const running = runningModel();
        return running && !reported.some((m) => m.value === running) ? [{ value: running, label: running }, ...reported] : reported;
    };

    // srv moves the open session to the pick; a refusal is the harness's own words.
    const pickHarness = async (kind: "model" | "effort", value: string) => {
        try {
            await pickHarnessOption(props.blockId, kind, value, props.blockAtom()?.meta);
            setApplyError(null);
            // The pane's runtime names the model it was picked onto too: a fork starts from it, and the agent remembers it.
            if (kind === "model") await updateRuntime({ model: value });
            // Its effort has no place in the runtime (a harness has levels `EffortLevel` does not name): the agent remembers it, so
            // a pane opened on the agent later starts on it. A fork of this pane takes the pick from its meta.
            else await rememberRuntime(props.blockAtom()?.meta?.["agentId"] as string | undefined, { effort: value });
        } catch (err: any) {
            setApplyError(err?.message ?? String(err));
        }
    };

    return {
        isHarness,
        pickHarness,
        models,
        runningModel,
        runningEffort: (): string => pane()?.effort?.current ?? "",
        levels: (): HarnessLevel[] => harnessEffortLevels(props.providerId, pane(), runningModel()),
        effortLabel: (value: string): string => pane()?.effort?.levels.find((l) => l.value === value)?.label ?? value,
    };
}
