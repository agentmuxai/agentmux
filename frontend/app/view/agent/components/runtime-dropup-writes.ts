// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** How the runtime menu changes a pane's stored runtime: a pick, and the quiet correction of a model id the catalog replaced. */

import { getProvider } from "../providers";
import { patchRuntime } from "../runtime-apply";
import type { AgentRuntimeConfig } from "../../../agent-model/types";
import type { AgentRuntimeDropupProps } from "./runtime-dropup-options";

export interface RuntimeWriteOptions {
    restart?: boolean;
}

export function createRuntimeWriters(props: AgentRuntimeDropupProps, setApplyError: (why: string | null) => void) {
    // Goes through `patchRuntime`: changes to a pane are applied one at a time,
    // each built on the last, so two quick selections (the panel stays open for
    // exactly that) cannot undo each other. True when the change was saved; false
    // (with the error shown) when it was not, so a caller that goes on to end the
    // conversation with a fresh session can stop first.
    const updateRuntime = async (patch: Partial<AgentRuntimeConfig>, opts: RuntimeWriteOptions = {}): Promise<boolean> => {
        try {
            if (opts.restart === undefined) {
                await patchRuntime(props.blockId, getProvider(props.providerId), patch, () => props.blockAtom()?.meta);
            } else {
                await patchRuntime(props.blockId, getProvider(props.providerId), patch, () => props.blockAtom()?.meta, {
                    restart: opts.restart,
                });
            }
            setApplyError(null);
            return true;
        } catch (err: any) {
            setApplyError(err?.message ?? String(err));
            return false;
        }
    };

    // A model id the catalog has replaced is corrected quietly: opening a menu
    // must not restart the agent, nor count as the user's pick. The process
    // keeps running until its next spawn; the drift notice covers the gap.
    const migrateModel = async (model: string) => {
        try {
            await patchRuntime(props.blockId, getProvider(props.providerId), { model }, () => props.blockAtom()?.meta, {
                migration: true,
            });
        } catch (err) {
            console.warn("could not migrate the stored model id", err);
        }
    };

    return { updateRuntime, migrateModel };
}
