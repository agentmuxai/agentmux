// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The name to show for a model a harness runs that is not (yet) in the list it reported. The DeepSeek Harness names a model by
 * a JSON pair, `["deepseek-official","deepseek-v4-flash"]` (provider route, model), and calls the choice by the model's own
 * name; shown as it is, the pair is raw JSON in the chip. Any other value is shown as it is.
 */
export function harnessModelLabel(value: string): string {
    const text = value.trim();
    if (!text.startsWith("[")) return value;
    try {
        const parts: unknown = JSON.parse(text);
        const last = Array.isArray(parts) ? parts[parts.length - 1] : undefined;
        return Array.isArray(parts) && parts.every((p) => typeof p === "string") && typeof last === "string" && last.trim() ? last.trim() : value;
    } catch {
        return value;
    }
}
