// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * `--prompt-suggestions` for Claude Code CLI 2.1.354 and newer.
 *
 * The CLI's own help and its reference say the flag emits a `prompt_suggestion`
 * message after a turn in print or SDK mode (`--output-format stream-json` and
 * `--verbose`, plus `-p`/`--print` or `--input-format stream-json`). An older
 * or unknown binary must not be given the flag: it rejects an argument it does
 * not know. The same rules live in `crates/srv-core/src/backend/prompt_suggestions.rs`.
 */

export const PROMPT_SUGGESTIONS_SINCE = "2.1.354";
export const PROMPT_SUGGESTIONS_FLAG = "--prompt-suggestions";
export const CLI_VERSION_META = "agent:cli_version";

function versionTriple(version: string): [number, number, number] | null {
    const core = version.trim().split(/[-+]/)[0] ?? "";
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

/**
 * Append the bare flag when this launch can emit a suggestion. A flag already
 * present, including an explicit `false`, is left as it is.
 */
export function withPromptSuggestions(args: readonly string[], version: string | null | undefined): string[] {
    const copy = [...args];
    if (flagPresent(copy) || !acceptsPromptSuggestions(copy) || !versionAtLeast(version, PROMPT_SUGGESTIONS_SINCE)) return copy;
    copy.push(PROMPT_SUGGESTIONS_FLAG);
    return copy;
}

export function recordedCliVersion(meta: Record<string, unknown> | undefined): string | undefined {
    const version = meta?.[CLI_VERSION_META];
    return typeof version === "string" && version ? version : undefined;
}
