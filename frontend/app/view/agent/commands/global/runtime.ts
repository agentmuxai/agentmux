// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Runtime-config slash commands: /model /effort /permission-mode /bypass
 * /plan /runtime.
 *
 * Step 2 of docs/specs/SPEC_SLASH_COMMAND_ARCHITECTURE_2026_04_14.md —
 * /model, /effort, and /permission-mode are now `enum` arg kind so a
 * bare `/model` opens the inline picker. Aliases (e.g.
 * `claude-sonnet` → `sonnet`) live on each SlashChoice for backwards
 * compatibility with PR #378's parsing.
 *
 * The `choices` factory reads the current runtime config so the picker
 * marks the active option — the user opens `/model`, sees `Opus
 * (current)`, and Enter is a no-op confirmation.
 */

import { t } from "@/app/i18n/i18n";
import { getRuntimeConfig } from "../../buildRuntimeArgs";
import { patchRuntime } from "../../runtime-apply";
import { isPersistentLaunch, PROVIDER_FLAGS_META_KEY } from "../../launch-args";
import {
    CONTAINER_MODES,
    effectiveModel,
    effectiveRuntime,
    effortLevels,
    effortNotUsedReason,
    hasContainerModes,
    permissionModeText,
} from "../../runtime-capabilities";
import type { AgentRuntimeConfig, EffortLevel, PermissionMode } from "../../../../agent-model/types";
import type { SlashChoice, SlashCommand, SlashCommandContext, SlashResult } from "../types";

type RuntimeUpdateResult =
    | { ok: true; updated: AgentRuntimeConfig }
    | { ok: false; error: string };

/**
 * Mutate block.meta["agent:runtime"] with a partial runtime config.
 * Returns the merged config on success or the underlying error
 * message on RPC failure. Callers fold the error into a SlashResult
 * so the user sees the real reason instead of a generic "failed".
 */
async function updateRuntime(
    ctx: SlashCommandContext,
    patch: Partial<AgentRuntimeConfig>,
): Promise<RuntimeUpdateResult> {
    try {
        // Persist + (for persistent Claude) rebuild cmd:args & force-restart so
        // the change applies to the running agent. Shared with the Runtime menu
        // via patchRuntime — one queue per pane, so a slash command and a menu
        // click (or two commands) cannot undo each other.
        const updated = await patchRuntime(ctx.blockId, ctx.provider(), patch, () => ctx.block()?.meta);
        return { ok: true, updated };
    } catch (err: any) {
        return { ok: false, error: err?.message ?? String(err) };
    }
}

function runtimeError(error: string): SlashResult {
    return { kind: "error", message: t("slashCmd.runtime.updateFailed", { error }) };
}

/**
 * The runtime the pane actually has: the agent definition's own `--model` /
 * `--effort` win over the stored selection, so choices and `/runtime` show them.
 */
function shownRuntime(ctx: SlashCommandContext): AgentRuntimeConfig {
    const meta = ctx.block()?.meta;
    return effectiveRuntime(getRuntimeConfig(meta), meta?.[PROVIDER_FLAGS_META_KEY], containerModes(ctx));
}

function containerModes(ctx: SlashCommandContext): boolean {
    return hasContainerModes(ctx.provider()?.id, ctx.block()?.meta?.["agentMode"]);
}

/** Change the permission mode, unless this pane cannot run the one asked for. */
async function setPermissionMode(ctx: SlashCommandContext, mode: PermissionMode): Promise<SlashResult> {
    if (containerModes(ctx) && !CONTAINER_MODES.includes(mode)) {
        return { kind: "error", message: t("runtimeModes.containerOnly") };
    }
    const result = await updateRuntime(ctx, { permissionMode: mode });
    if (result.ok === false) return runtimeError(result.error);
    return { kind: "ok", message: t("slashCmd.permission-mode.set", { mode: result.updated.permissionMode }) };
}

// ── /model ────────────────────────────────────────────────────────────

function modelChoices(ctx: SlashCommandContext): SlashChoice[] {
    const current = shownRuntime(ctx).model;
    // Per-provider model list — Claude shows opus/sonnet/haiku, codex shows the
    // gpt-5.x line, etc. Providers without a `models` list (kimi/openclaw/pi/
    // copilot/gemini/qwen/muxcode pick their model in their own config) show no
    // choices here.
    const models = ctx.provider()?.models ?? [];
    return models.map((m) => ({
        value: m.value,
        label: m.label,
        description: m.description ?? m.value,
        current: current === m.value,
        aliases: m.aliases,
    }));
}

const modelCommand: SlashCommand = {
    name: "model",
    category: "runtime",
    get description() {
        return t("slashCmd.model.description");
    },
    arg: { kind: "enum", required: true, choices: modelChoices },
    availability: "any-agent",
    handler: async (ctx, arg): Promise<SlashResult> => {
        const result = await updateRuntime(ctx, { model: arg });
        if (result.ok === false) return runtimeError(result.error);
        return { kind: "ok", message: t("slashCmd.model.set", { model: result.updated.model }) };
    },
};

// ── /effort ───────────────────────────────────────────────────────────

function effortChoices(ctx: SlashCommandContext): SlashChoice[] {
    const current = shownRuntime(ctx).effort;
    const make = (
        value: string,
        label: string,
        description: string,
        effort: EffortLevel,
        aliases?: string[],
    ): SlashChoice => ({
        value,
        label,
        description,
        current: current === effort,
        aliases,
    });
    // Codex: the running model's own levels (they differ per model).
    if (ctx.provider()?.id === "codex") {
        const model = effectiveModel(shownRuntime(ctx).model, ctx.block()?.meta?.[PROVIDER_FLAGS_META_KEY]);
        return effortLevels("codex", model).map((v) => make(v, v, t("slashCmd.effort.codex"), v as EffortLevel));
    }
    return [
        make("low", "low", t("slashCmd.effort.low"), "low"),
        make("medium", "medium", t("slashCmd.effort.medium"), "medium", ["med"]),
        make("high", "high", t("slashCmd.effort.high"), "high"),
        make("xhigh", "xhigh", t("slashCmd.effort.xhigh"), "xhigh", ["extra-high", "x-high"]),
        make("max", "max", t("slashCmd.effort.max"), "max"),
    ];
}

const effortCommand: SlashCommand = {
    name: "effort",
    category: "runtime",
    get description() {
        return t("slashCmd.effort.description");
    },
    arg: { kind: "enum", required: true, choices: effortChoices },
    availability: "any-agent",
    handler: async (ctx, arg): Promise<SlashResult> => {
        const result = await updateRuntime(ctx, { effort: arg as EffortLevel });
        if (result.ok === false) return runtimeError(result.error);
        // Recorded either way (it is remembered for when the model takes it),
        // but say plainly when it changes nothing now.
        const notUsed = effortNotUsedReason(
            ctx.provider()?.id,
            effectiveModel(result.updated.model, ctx.block()?.meta?.[PROVIDER_FLAGS_META_KEY]),
        );
        if (notUsed !== null) {
            const message = t("slashCmd.effort.noEffect", { effort: result.updated.effort, reason: notUsed });
            return { kind: "ok", message, answer: true };
        }
        return { kind: "ok", message: t("slashCmd.effort.set", { effort: result.updated.effort }) };
    },
};

// ── /permission-mode ──────────────────────────────────────────────────

function permissionChoices(ctx: SlashCommandContext): SlashChoice[] {
    const current = shownRuntime(ctx).permissionMode;
    // A persistent agent's permission prompts are answered for the user, so its
    // modes mostly behave alike — say what actually happens (see permissionModeText).
    const provider = ctx.provider();
    const autoAnswers = !!provider && isPersistentLaunch(provider, ctx.block()?.meta?.["agentMode"] as string | undefined);
    const make = (
        value: string,
        label: string,
        description: string,
        mode: PermissionMode,
        aliases?: string[],
    ): SlashChoice => {
        // The palette has room for the full explanation; the runtime panel shows the short note.
        const text = permissionModeText(mode, autoAnswers, provider?.id ?? "");
        return {
            value,
            label,
            description: text.detail ?? text.note ?? description,
            current: current === mode,
            aliases,
        };
    };
    const choices = [
        make("default", t("permissionMode.default"), t("slashCmd.permission-mode.default"), "default"),
        make("auto", t("permissionMode.auto"), t("slashCmd.permission-mode.auto"), "auto"),
        make("acceptEdits", t("permissionMode.acceptEdits"), t("slashCmd.permission-mode.acceptEdits"), "acceptEdits", [
            "accept",
            "acceptedits",
            "accept-edits",
        ]),
        make("plan", t("permissionMode.plan"), t("slashCmd.permission-mode.plan"), "plan"),
        make("bypass", t("permissionMode.bypass"), t("slashCmd.permission-mode.bypass"), "bypass", [
            "dangerous",
            "skip",
            "dangerously-skip-permissions",
        ]),
    ];
    return containerModes(ctx) ? choices.filter((c) => CONTAINER_MODES.includes(c.value as PermissionMode)) : choices;
}

const permissionModeCommand: SlashCommand = {
    name: "permission-mode",
    aliases: ["permission", "perm"],
    category: "runtime",
    get description() {
        return t("slashCmd.permission-mode.description");
    },
    arg: { kind: "enum", required: true, choices: permissionChoices },
    availability: "any-agent",
    handler: (ctx, arg): Promise<SlashResult> => setPermissionMode(ctx, arg as PermissionMode),
};

// ── /bypass ───────────────────────────────────────────────────────────
// Shortcut: bare `/bypass` enables; `/bypass off` (or `default`) reverts.
// Not an enum because the no-arg case has the *opposite* meaning of
// /model — bare `/bypass` should DO something, not open a picker.

const bypassCommand: SlashCommand = {
    name: "bypass",
    category: "runtime",
    get description() {
        return t("slashCmd.bypass.description");
    },
    arg: { kind: "freeform", placeholder: "(empty) | off | default", required: false },
    availability: "any-agent",
    handler: async (ctx, arg): Promise<SlashResult> => {
        const key = arg.toLowerCase();
        if (key === "") return setPermissionMode(ctx, "bypass");
        if (key === "off" || key === "default") return setPermissionMode(ctx, "default");
        return { kind: "error", message: t("slashCmd.bypass.unknownArg", { arg }) };
    },
};

// ── /plan ─────────────────────────────────────────────────────────────

const planCommand: SlashCommand = {
    name: "plan",
    category: "runtime",
    get description() {
        return t("slashCmd.plan.description");
    },
    arg: { kind: "none" },
    availability: "any-agent",
    handler: async (ctx): Promise<SlashResult> => {
        const result = await updateRuntime(ctx, { permissionMode: "plan" });
        if (result.ok === false) return runtimeError(result.error);
        return { kind: "ok", message: t("slashCmd.permission-mode.set", { mode: "plan" }) };
    },
};

// ── /runtime ──────────────────────────────────────────────────────────

const runtimeCommand: SlashCommand = {
    name: "runtime",
    category: "runtime",
    get description() {
        return t("slashCmd.runtime.description");
    },
    arg: { kind: "none" },
    availability: "any-agent",
    handler: async (ctx): Promise<SlashResult> => {
        const r = shownRuntime(ctx);
        const message = t("slashCmd.runtime.summary", { permission: r.permissionMode, model: r.model, effort: r.effort });
        return { kind: "ok", message, answer: true };
    },
};

export const RUNTIME_COMMANDS: SlashCommand[] = [
    modelCommand,
    effortCommand,
    permissionModeCommand,
    bypassCommand,
    planCommand,
    runtimeCommand,
];
