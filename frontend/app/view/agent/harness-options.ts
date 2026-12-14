// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The model and effort an ACP harness (Grok Build, OpenCode, Pi, ...) offers and runs, as the harness itself reports them.
 *
 * srv reads them from the harness's own answers (`backend/harness_options.rs`): the models it lists reach the provider
 * catalog through `providers.models` (the same overlay Codex's list uses), and what each pane runs, with the effort levels
 * it can take, is on the pane's meta (`agent:harness-options`). Nothing here names a model. A pick is moved onto the open
 * session by srv (`agent.harness.switch`) and kept on the pane (`agent:harness-choice`), so it applies again whenever the
 * harness opens a new session.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import * as MOS from "@/app/store/mos";
import { getProvider, PROVIDERS, replaceProviderModels } from "./providers";
import { refreshClaudeModels } from "./providers/claude-models-refresh";
import { refreshCodexModels } from "./providers/codex-models-refresh";

export const HARNESS_OPTIONS_META_KEY = "agent:harness-options";
export const HARNESS_CHOICE_META_KEY = "agent:harness-choice";

export interface HarnessLevel {
    value: string;
    label: string;
}

/** What a pane's harness reports running (srv writes it at each session and each switch). */
export interface HarnessPane {
    model?: { config_id: string; current: string };
    effort?: { config_id: string; current: string; levels: HarnessLevel[] };
}

/** The pane's reported model and effort, or undefined before the harness has opened a session. */
export function harnessPaneOf(meta: Record<string, unknown> | undefined): HarnessPane | undefined {
    const raw = meta?.[HARNESS_OPTIONS_META_KEY] as HarnessPane | undefined;
    return raw && typeof raw === "object" ? raw : undefined;
}

/** The model and effort picked on a pane (`agent:harness-choice`), as strings; undefined when it holds neither. */
export function harnessChoiceOf(meta: Record<string, unknown> | undefined): Record<string, string> | undefined {
    const raw = meta?.[HARNESS_CHOICE_META_KEY];
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) return undefined;
    const out: Record<string, string> = {};
    for (const key of ["model", "effort"] as const) {
        const value = (raw as Record<string, unknown>)[key];
        if (typeof value === "string" && value) out[key] = value;
    }
    return Object.keys(out).length > 0 ? out : undefined;
}

/** Whether the provider is an ACP harness whose model and effort come from the harness (Claude and Codex keep their own menus). */
export function isHarnessProvider(providerId: string | undefined): boolean {
    if (!providerId || providerId === "claude" || providerId === "codex") return false;
    return getProvider(providerId)?.controllerType === "acp";
}

/** The ACP harnesses a model route serves (`HARNESSES` in srv's `model_gateway/catalog.rs`). */
const ROUTE_HARNESSES: ReadonlySet<string> = new Set(["grok", "opencode", "pi", "hermes"]);

/**
 * Whether the pane has anything to pick: a model route serves the harness, or the harness has reported models, now or on
 * an earlier run, or this pane's session has. A harness that was never signed in reports none and can still take a route.
 */
export function harnessOffersChoice(providerId: string | undefined, meta: Record<string, unknown> | undefined): boolean {
    if (!isHarnessProvider(providerId)) return false;
    if (ROUTE_HARNESSES.has(providerId!)) return true;
    return (getProvider(providerId!)?.models?.length ?? 0) > 0 || harnessPaneOf(meta)?.model !== undefined;
}

/** The effort levels the running model takes: the model's own, when the harness lists them per model, else the pane's. */
export function harnessEffortLevels(providerId: string | undefined, pane: HarnessPane | undefined, model: string): HarnessLevel[] {
    const all = pane?.effort?.levels ?? [];
    const own = getProvider(providerId ?? "")?.models?.find((m) => m.value === model)?.efforts;
    if (!own?.length) return all;
    return own.map((value) => ({ value, label: all.find((l) => l.value === value)?.label ?? value }));
}

/** How long after a pick a pane's own record of it is preferred over the pane's meta, which lags the write. */
const META_CATCH_UP_MS = 3000;

/** Each pane's picks run one at a time, each built on the choice the one before it wrote. */
const pickQueues = new Map<string, { tail: Promise<unknown>; last?: { choice: Record<string, string>; at: number } }>();

/**
 * Pick the harness's model or effort for a pane: remember it on the pane, then move the open session to it. The session may
 * not be open yet (the pick is then applied when it opens); a refusal by the harness rejects with its own reason. With
 * `open` false it is only remembered: the session is about to be replaced, and takes the pick when the new one opens.
 */
export function pickHarnessOption(
    blockId: string,
    kind: "model" | "effort",
    value: string,
    meta: Record<string, unknown> | undefined,
    open = true,
): Promise<void> {
    const queue = pickQueues.get(blockId) ?? { tail: Promise.resolve() };
    pickQueues.set(blockId, queue);
    const run = queue.tail.then(async () => {
        const recent = queue.last && Date.now() - queue.last.at < META_CATCH_UP_MS ? queue.last.choice : undefined;
        const previous = recent ?? (meta?.[HARNESS_CHOICE_META_KEY] as Record<string, string> | undefined) ?? {};
        const choice = { ...previous, [kind]: value };
        await RpcApi.SetMetaCommand(TabRpcClient, {
            oref: MOS.makeORef("block", blockId),
            // `MetaType` is a closed list that doesn't name this key; other launch keys are written as plain records too.
            meta: { [HARNESS_CHOICE_META_KEY]: choice } as MetaType,
        });
        queue.last = { choice, at: Date.now() };
        if (!open) return;
        try {
            await RpcApi.AgentHarnessSwitchCommand(TabRpcClient, { block_id: blockId, kind, value }, { timeout: 20_000 });
        } catch (err: any) {
            const why = String(err?.message ?? err);
            // No open session yet: the pick waits on the pane and applies when the session opens.
            if (/not open yet|no controller/i.test(why)) return;
            throw err;
        }
    });
    queue.tail = run.catch(() => undefined);
    return run;
}

export const MIN_REFRESH_INTERVAL_MS = 30_000;
const lastRefresh = new Map<string, number>();

/** Ask srv for the models a harness last reported and put them in the provider catalog; at most once per interval per harness. */
export function refreshHarnessModels(providerId: string, now: number = Date.now()): void {
    if (!isHarnessProvider(providerId)) return;
    if (now - (lastRefresh.get(providerId) ?? Number.NEGATIVE_INFINITY) < MIN_REFRESH_INTERVAL_MS) return;
    lastRefresh.set(providerId, now);
    void Promise.resolve()
        .then(() => RpcApi.ProvidersModelsCommand(TabRpcClient, { provider_id: providerId }))
        .then((res) =>
            replaceProviderModels(
                providerId,
                (res?.models ?? []).map((m) => ({ value: m.id, label: m.display_name, efforts: m.efforts, defaultEffort: m.default_effort })),
            ),
        )
        .catch(() => lastRefresh.delete(providerId));
}

/** At startup: Claude's list (the live catalog), Codex's (from its CLI's cache), and each ACP harness's from what it last reported. */
export function refreshProviderModelLists(): void {
    refreshClaudeModels();
    refreshCodexModels();
    for (const id of Object.keys(PROVIDERS)) refreshHarnessModels(id);
}

/** Forget the picks in flight and the last refresh times (tests). */
export function _resetHarnessRefreshForTests(): void {
    lastRefresh.clear();
    pickQueues.clear();
}
