// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The privacy level of each provider and model route (`docs/specs/SPEC_PRIVACY_LEVEL_PER_PROVIDER_2026_12_15.md`
 * section 3): the keys the level is kept under, the default each has, and the search entries for the rows in
 * Settings › Advanced. `crates/srv-core/src/privacy.rs` is what answers a level; the defaults here only say what an
 * unset row shows, and `privacy-settings.test.ts` pins them to the schema's, which a Rust test pins to that function.
 */
import { settingEntry, type SettingsIndexEntry } from "../settings-model";

export type PrivacyLevel = "private" | "trusted" | "limited";

/** In the order the row offers them: the strictest first. */
export const PRIVACY_LEVELS: readonly PrivacyLevel[] = ["limited", "trusted", "private"];

export interface PrivacySubject {
    kind: "route" | "provider";
    id: string;
    /** The app setting the person's level is kept under. */
    key: string;
    defaultLevel: PrivacyLevel;
    entry: SettingsIndexEntry;
}

const GROUP = "settings.advanced.group.privacy";
const DESCRIPTION = "settings.advanced.privacy.description";
const WORDS = ["privacy", "trust", "limited", "trusted", "private", "global memory", "startup context"];

function subject(
    kind: PrivacySubject["kind"],
    id: string,
    defaultLevel: PrivacyLevel,
    labelKey: string,
    more: string[],
): PrivacySubject {
    const key = `${kind === "route" ? "model" : "provider"}:privacy:${id}`;
    const entry = settingEntry({
        id: `advanced.privacy.${id}`,
        labelKey,
        descriptionKey: DESCRIPTION,
        section: "advanced",
        groupKey: GROUP,
        keywords: [...WORDS, ...more, key],
    });
    return { kind, id, key, defaultLevel, entry };
}

/** Model routes, then the harnesses and CLI sign-ins, each with the level it has until the person sets one. */
export const PRIVACY_SUBJECTS: readonly PrivacySubject[] = [
    subject("route", "openrouter", "limited", "settings.advanced.privacy.openrouter.label", ["openrouter"]),
    subject("route", "anthropic", "trusted", "settings.advanced.privacy.anthropic.label", ["anthropic", "api key"]),
    subject("route", "bedrock", "private", "settings.advanced.privacy.bedrock.label", ["bedrock", "aws"]),
    subject("route", "own", "private", "settings.advanced.privacy.own.label", ["own endpoint", "local model", "model server"]),
    subject("provider", "claude", "trusted", "settings.advanced.privacy.claude.label", ["claude", "anthropic"]),
    subject("provider", "codex", "trusted", "settings.advanced.privacy.codex.label", ["codex", "openai"]),
    subject("provider", "gemini", "limited", "settings.advanced.privacy.gemini.label", ["gemini", "google"]),
    subject("provider", "agy", "limited", "settings.advanced.privacy.agy.label", ["antigravity", "google"]),
    subject("provider", "grok", "limited", "settings.advanced.privacy.grok.label", ["grok", "xai"]),
    subject("provider", "muse", "limited", "settings.advanced.privacy.muse.label", ["muse", "meta"]),
    subject("provider", "dsh", "limited", "settings.advanced.privacy.dsh.label", ["deepseek"]),
    subject("provider", "copilot", "limited", "settings.advanced.privacy.copilot.label", ["copilot", "github"]),
    subject("provider", "pi", "limited", "settings.advanced.privacy.pi.label", ["pi"]),
    subject("provider", "opencode", "limited", "settings.advanced.privacy.opencode.label", ["opencode"]),
    subject("provider", "hermes", "limited", "settings.advanced.privacy.hermes.label", ["hermes"]),
];

/** The search entries for the rows, keyed by row id, for the Advanced index. */
export const PRIVACY_SETTINGS: Record<string, SettingsIndexEntry> = Object.fromEntries(
    PRIVACY_SUBJECTS.map((s) => [`privacy_${s.id}`, s.entry]),
);

/** The level a row shows: the stored one when it is one of the three names, else the default. */
export function privacyShown(stored: unknown, fallback: PrivacyLevel): PrivacyLevel {
    const name = typeof stored === "string" ? stored.trim().toLowerCase() : "";
    return PRIVACY_LEVELS.find((l) => l === name) ?? fallback;
}
