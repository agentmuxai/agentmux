// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What the runtime menu reads of an ACP harness's pane: the model and effort it reports, the models it lists, and a pick. */

import { getProvider, type ProviderModel } from "../providers";
import { harnessEffortLevels, harnessPaneOf, isHarnessProvider, pickHarnessOption, type HarnessLevel } from "../harness-options";
import { rememberRuntime } from "../remembered-runtime";
import type { AgentRuntimeConfig } from "../../../agent-model/types";
import type { AgentRuntimeDropupProps } from "./runtime-dropup-options";
import { harnessModelLabel } from "./harness-model-label";
import { routeModelOf } from "./runtime-dropup-routes";
import type { RuntimeWriteOptions } from "./runtime-dropup-writes";

export function createHarnessFacts(
    props: AgentRuntimeDropupProps,
    setApplyError: (why: string | null) => void,
    updateRuntime: (patch: Partial<AgentRuntimeConfig>, opts?: RuntimeWriteOptions) => Promise<boolean>,
) {
    const isHarness = () => isHarnessProvider(props.providerId);
    const pane = () => harnessPaneOf(props.blockAtom()?.meta);
    const runningModel = (): string => pane()?.model?.current ?? "";

    // The models the harness reported. The pane's own model stays pickable, and shown, before the list has reached the catalog;
    // on a model route the pane's model is the route's, under the harness's name for it, and isn't one of them.
    const models = (): ProviderModel[] => {
        const reported = getProvider(props.providerId)?.models ?? [];
        const running = runningModel();
        const own = running && !routeModelOf(props.blockAtom()?.meta);
        return own && !reported.some((m) => m.value === running) ? [{ value: running, label: harnessModelLabel(running) }, ...reported] : reported;
    };

    // srv moves the open session to the pick; a refusal is the harness's own words. True when the pick was saved.
    // `open: false` only remembers it (the session is about to be replaced); `opts.restart: false` saves the runtime
    // without restarting, so a fresh session can start on it through srv.
    const pickHarness = async (kind: "model" | "effort", value: string, open = true, opts: RuntimeWriteOptions = {}): Promise<boolean> => {
        try {
            await pickHarnessOption(props.blockId, kind, value, props.blockAtom()?.meta, open);
            setApplyError(null);
            // The pane's runtime names the model it was picked onto too: a fork starts from it, and the agent remembers it.
            if (kind === "model") {
                return opts.restart === undefined ? await updateRuntime({ model: value }) : await updateRuntime({ model: value }, opts);
            }
            // Its effort has no place in the runtime (a harness has levels `EffortLevel` does not name): the agent remembers it, so
            // a pane opened on the agent later starts on it. A fork of this pane takes the pick from its meta.
            await rememberRuntime(props.blockAtom()?.meta?.["agentId"] as string | undefined, { effort: value });
            return true;
        } catch (err: any) {
            setApplyError(err?.message ?? String(err));
            return false;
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
