// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * `--prompt-suggestions` for Claude Code CLI 2.1.354 and newer.
 *
 * The CLI's own help and its reference say the flag emits a `prompt_suggestion`
 * message after a turn in print or SDK mode (`--output-format stream-json` and
 * `--verbose`, plus `-p`/`--print` or `--input-format stream-json`). The flag
 * alone does not emit one: the process also needs
 * `CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION=true`, unless the person already set
 * that variable. The first turn emits none. An older or unknown binary must
 * not be given the flag: it rejects an argument it does not know. When
 * suggestions are off, a new enough CLI gets `--prompt-suggestions false` and
 * the variable forced to false. Turning them back on restores a value the
 * person set, and otherwise asks again. The same flag rules live in
 * `crates/srv-core/src/backend/prompt_suggestions.rs`.
 */

import { settingsAtom } from "@/app/store/config-signals";

export const PROMPT_SUGGESTIONS_SINCE = "2.1.354";
export const PROMPT_SUGGESTIONS_FLAG = "--prompt-suggestions";
export const PROMPT_SUGGESTION_ENV = "CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION";
export const CLI_VERSION_META = "agent:cli_version";
/** The person's own value, kept while the setting forces the variable off. `value: null` means they had not set it. */
export const PROMPT_SUGGESTION_HELD = "agent:prompt_suggestion_held" as const;

type SuggestionHeld = { value: string | null };

type SuggestionLaunch = {
    "cmd:args": string[];
    "cmd:env"?: Record<string, string>;
    "agent:prompt_suggestion_held"?: SuggestionHeld | null;
};

const OFF_WORDS = new Set(["false", "0", "no", "off"]);
const ON_WORDS = new Set(["true", "1", "yes", "on"]);

/** Absent, or anything but an explicit false, means the composer may suggest a next message. */
export function promptSuggestionsWanted(): boolean {
    try {
        return settingsAtom()?.["agent:promptsuggestions"] !== false;
    } catch {
        return true;
    }
}

function versionTriple(version: string): [number, number, number] | null {
    const token = version.trim().split(/\s+/)[0] ?? "";
    const core = token.split(/[-+]/)[0] ?? "";
    const parts = core.split(".");
    if (parts.length < 3) return null;
    const nums = parts.slice(0, 3).map((part) => (/^\d+$/.test(part) ? Number(part) : Number.NaN));
    if (nums.some((n) => !Number.isFinite(n))) return null;
    return [nums[0], nums[1], nums[2]];
}

/** Three numeric parts. A short version, `latest`, or anything non-numeric is not new enough. */
export function versionAtLeast(version: string | null | undefined, floor: string): boolean {
    if (!version) return false;
    const got = versionTriple(version);
    const need = versionTriple(floor);
    if (!got || !need) return false;
    for (let i = 0; i < 3; i++) {
        if (got[i] !== need[i]) return got[i] > need[i];
    }
    return true;
}

function flagValue(args: readonly string[], name: string): string | undefined {
    for (let i = 0; i < args.length; i++) {
        const arg = args[i];
        if (arg === name) return args[i + 1];
        if (arg.startsWith(`${name}=`)) return arg.slice(name.length + 1);
    }
    return undefined;
}

function flagPresent(args: readonly string[]): boolean {
    return args.some((arg) => arg === PROMPT_SUGGESTIONS_FLAG || arg.startsWith(`${PROMPT_SUGGESTIONS_FLAG}=`));
}

/** Print mode (`-p`) or SDK mode (`--input-format stream-json`), both with stream-json and `--verbose`. */
export function acceptsPromptSuggestions(args: readonly string[]): boolean {
    const verbose = args.includes("--verbose");
    const format = flagValue(args, "--output-format");
    const input = flagValue(args, "--input-format");
    const print = args.includes("-p") || args.includes("--print");
    return verbose && format === "stream-json" && (print || input === "stream-json");
}

function isOffWord(value: string | undefined): boolean {
    return value !== undefined && OFF_WORDS.has(value.toLowerCase());
}

function isOnWord(value: string): boolean {
    return ON_WORDS.has(value.toLowerCase());
}

function stripPromptSuggestionsFlag(args: readonly string[]): string[] {
    const out: string[] = [];
    for (let i = 0; i < args.length; i++) {
        const arg = args[i];
        if (arg === PROMPT_SUGGESTIONS_FLAG) {
            if (isOffWord(args[i + 1]) || isOnWord(args[i + 1] ?? "")) i += 1;
            continue;
        }
        if (arg.startsWith(`${PROMPT_SUGGESTIONS_FLAG}=`)) continue;
        out.push(arg);
    }
    return out;
}

/** The bare flag, or an explicit on. An explicit false, or no flag, is not asking. */
export function flagAsksForSuggestion(args: readonly string[]): boolean {
    for (let i = 0; i < args.length; i++) {
        const arg = args[i];
        if (arg === PROMPT_SUGGESTIONS_FLAG) {
            const next = args[i + 1];
            if (next === undefined || next.startsWith("-")) return true;
            return isOnWord(next);
        }
        if (arg.startsWith(`${PROMPT_SUGGESTIONS_FLAG}=`)) return isOnWord(arg.slice(PROMPT_SUGGESTIONS_FLAG.length + 1));
    }
    return false;
}

/**
 * Append the bare flag when this launch can emit a suggestion. A flag already
 * present, including an explicit `false`, is left as it is. When suggestions
 * are off, a new enough print or SDK launch gets `false` instead, and an
 * older CLI loses the flag so an unknown argument cannot fail the start.
 */
export function withPromptSuggestions(args: readonly string[], version: string | null | undefined, wanted = true): string[] {
    if (!wanted) {
        const stripped = stripPromptSuggestionsFlag(args);
        if (!acceptsPromptSuggestions(stripped) || !versionAtLeast(version, PROMPT_SUGGESTIONS_SINCE)) return stripped;
        stripped.push(PROMPT_SUGGESTIONS_FLAG, "false");
        return stripped;
    }
    const copy = [...args];
    if (flagPresent(copy) || !acceptsPromptSuggestions(copy) || !versionAtLeast(version, PROMPT_SUGGESTIONS_SINCE)) return copy;
    copy.push(PROMPT_SUGGESTIONS_FLAG);
    return copy;
}

/**
 * `true` when suggestions are on and the person has not set the variable
 * (an empty value counts as set). `false` overwrites whatever they set when
 * suggestions are off.
 */
export function applyPromptSuggestionEnv(env: Record<string, string>, wanted: boolean): void {
    if (!wanted) {
        env[PROMPT_SUGGESTION_ENV] = "false";
        return;
    }
    if (!Object.hasOwn(env, PROMPT_SUGGESTION_ENV)) env[PROMPT_SUGGESTION_ENV] = "true";
}

/**
 * What a Claude launch records beside the environment while suggestions are off:
 * the person's own value, or `{ value: null }` when they had not set it.
 * Undefined when suggestions are on, so no marker is written.
 */
export function launchPromptSuggestionHeld(env: Record<string, string>): SuggestionHeld | undefined {
    if (!promptSuggestionsWanted()) {
        const held = captureHeld(env);
        applyPromptSuggestionEnv(env, false);
        return held;
    }
    applyPromptSuggestionEnv(env, true);
    return undefined;
}

/** True when the recorded env asks the CLI to emit. Absent or off does not. */
export function envEnablesPromptSuggestion(env: unknown): boolean {
    if (!env || typeof env !== "object" || Array.isArray(env)) return false;
    const raw = (env as Record<string, unknown>)[PROMPT_SUGGESTION_ENV];
    return typeof raw === "string" && isOnWord(raw);
}

function copyStringEnv(env: unknown): Record<string, string> | null {
    if (!env || typeof env !== "object" || Array.isArray(env)) return null;
    const copy: Record<string, string> = {};
    for (const [key, value] of Object.entries(env as Record<string, unknown>)) {
        if (typeof value === "string") copy[key] = value;
    }
    return copy;
}

function readHeld(held: unknown): SuggestionHeld | undefined {
    if (!held || typeof held !== "object" || Array.isArray(held)) return undefined;
    const value = (held as { value?: unknown }).value;
    if (value === null) return { value: null };
    if (typeof value === "string") return { value };
    return undefined;
}

function captureHeld(env: Record<string, string>): SuggestionHeld {
    if (!Object.hasOwn(env, PROMPT_SUGGESTION_ENV)) return { value: null };
    return { value: env[PROMPT_SUGGESTION_ENV] };
}

function restoreHeld(env: Record<string, string>, held: SuggestionHeld): void {
    if (held.value === null) {
        delete env[PROMPT_SUGGESTION_ENV];
        return;
    }
    env[PROMPT_SUGGESTION_ENV] = held.value;
}

function withHeld(args: string[], env: Record<string, string>, held: SuggestionHeld | null | undefined): SuggestionLaunch {
    if (held === undefined) return { "cmd:args": args, "cmd:env": env };
    return { "cmd:args": args, "cmd:env": env, [PROMPT_SUGGESTION_HELD]: held };
}

/**
 * Args for this turn, and for a Claude pane the env the next spawn should
 * use. A missing env map is left untouched so a partial write cannot wipe it.
 * `held` is the person's own value, kept while the setting forces the variable
 * off, so the next time the setting is on that value comes back.
 */
export function suggestionLaunchMeta(args: string[], env: unknown, providerId: string, held?: unknown): SuggestionLaunch {
    if (providerId !== "claude") return { "cmd:args": args };
    const copy = copyStringEnv(env);
    if (!copy) return { "cmd:args": args };
    const wanted = promptSuggestionsWanted();
    const remembered = readHeld(held);
    if (!wanted) {
        const saved = remembered ?? captureHeld(copy);
        applyPromptSuggestionEnv(copy, false);
        return withHeld(args, copy, saved);
    }
    if (remembered) restoreHeld(copy, remembered);
    applyPromptSuggestionEnv(copy, true);
    return withHeld(args, copy, remembered ? null : undefined);
}

export function recordedCliVersion(meta: Record<string, unknown> | undefined): string | undefined {
    const version = meta?.[CLI_VERSION_META];
    return typeof version === "string" && version ? version : undefined;
}
