// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The context Ollama reports for a model on this computer, and the one-line warning when the agent's startup
 * instructions do not fit in it. The meter uses that number instead of a window the CLI assumed. Nothing here
 * changes the server.
 */

import { t } from "@/app/i18n/i18n";
import type { LocalModel } from "@/types/rpc/LocalModel";
import { formatExactNumber } from "@/util/format-count";

/** The same range the probe keeps (`local_models.rs`). A number outside it is not a window. */
const MIN_CONTEXT = 1;
const MAX_CONTEXT = 100_000_000;

/** True when `baseUrl` is Ollama on this computer: loopback, `http`, port 11434. A path such as `/v1` still matches. */
export function isOllamaLoopback(baseUrl: string): boolean {
    try {
        const url = new URL(baseUrl.trim());
        const host = url.hostname.replace(/^\[|\]$/g, "");
        const loop = host === "127.0.0.1" || host === "localhost" || host === "::1";
        return url.protocol === "http:" && loop && url.port === "11434";
    } catch {
        return false;
    }
}

/**
 * The context Ollama reported for `modelId`, when `baseUrl` is that server and the list names the model.
 * Anything else (a Claude id, LM Studio, a missing report) is null: the meter keeps what it already had.
 */
export function servedContextTokens(models: readonly LocalModel[], baseUrl: string, modelId: string): number | null {
    if (!modelId || !isOllamaLoopback(baseUrl)) return null;
    const found = models.find((model) => model.source === "ollama" && model.id === modelId);
    const n = found?.contextTokens;
    if (typeof n !== "number" || !Number.isInteger(n) || n < MIN_CONTEXT || n > MAX_CONTEXT) return null;
    return n;
}

/** The warning when the startup instructions are larger than the served context. Null when either number is missing or they fit. */
export function contextShortfallText(context: number | null, instructions: number | null): string | null {
    if (context == null || instructions == null || !Number.isFinite(instructions) || instructions <= context) return null;
    return t("localContext.short", { context: formatExactNumber(context), need: formatExactNumber(instructions) });
}

/** What the meter's note says when the window is the one Ollama reported. */
export function contextMeterNote(context: number): string {
    return t("localContext.meter", { context: formatExactNumber(context) });
}
