// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { setProviderModels } from "./model-overlay";

/**
 * Claude's model list from the authoritative catalog (`providers.models`, srv's read of /v1/models with a signed-in
 * account's token). Fetched at startup and again whenever the model menu opens, so a model that shipped since the app
 * started, or a sign-in that came after it, shows without a restart. An answer with models is not asked for again
 * for `FRESH_MS`; one with none (no login yet, offline) is asked for again after `RETRY_MS`.
 */
export const FRESH_MS = 10 * 60_000;
export const RETRY_MS = 30_000;

let notBefore = Number.NEGATIVE_INFINITY;

export function refreshClaudeModels(now: number = Date.now()): void {
    if (now < notBefore) return;
    notBefore = now + RETRY_MS;
    void Promise.resolve()
        .then(() => RpcApi.ProvidersModelsCommand(TabRpcClient, { provider_id: "claude" }))
        .then((res) => {
            const models = (res?.models ?? []).map((m) => ({ value: m.id, label: m.display_name }));
            if (models.length === 0) return;
            setProviderModels("claude", models);
            notBefore = now + FRESH_MS;
        })
        .catch(() => {
            // Best-effort: the curated list stays, and the next trigger retries.
        });
}

/** Forget when the list was last fetched (tests). */
export function _resetClaudeModelsRefreshForTests(): void {
    notBefore = Number.NEGATIVE_INFINITY;
}
