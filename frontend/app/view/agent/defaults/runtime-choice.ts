// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { getSettingPref, setSettingPref } from "@/app/store/ui-pref";
import { parseRuntimeKind } from "@/util/runtime-kind";

/**
 * The runtime (Container or Native) the person last chose themselves in the
 * new-agent form, kept in the `agentcreate:lastruntime` setting like the agent
 * list's sort order. The form preselects it next time (`shouldPreselectContainer`);
 * a default the probes picked is never stored. The key below is where an older
 * version kept it in the browser; it is read once if the setting has none.
 */
const LAST_RUNTIME_KEY = "agentCreate:lastRuntime";

export type RuntimeChoice = "host" | "container";

const legacyRuntime = (): string | undefined => localStorage.getItem(LAST_RUNTIME_KEY) ?? undefined;

export function loadLastRuntime(): RuntimeChoice | null {
    return parseRuntimeKind(getSettingPref("agentcreate:lastruntime", legacyRuntime) ?? null) ?? null;
}

export function storeLastRuntime(choice: RuntimeChoice): void {
    setSettingPref("agentcreate:lastruntime", choice);
}
