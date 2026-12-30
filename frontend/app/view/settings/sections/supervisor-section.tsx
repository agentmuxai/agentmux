// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Supervisor: the master switch first, with what it allows in a line, then every limit and notice the Swarm
// Supervisor has (docs/specs/SPEC_SWARM_SUPERVISOR_2026_10_16.md). They were the Swarm's Supervise panel; they live
// here now, and the Swarm's mode menu opens this section. The keys, defaults and bounds are srv's
// (`supervisor/settings.rs`; settings-defaults.test.ts holds them to it).

import { For, type JSX } from "solid-js";

import { Select, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { settingsAtom } from "@/app/store/global";
import { supervisorEnabled } from "@/app/store/supervisor";

import { NumberControl, SectionHeader, set, SettingRow, ToggleControl } from "../settings-controls";
import { settingEntry, type SettingsIndexEntry } from "../settings-model";

interface LimitSetting {
    /** The setting's key, and the row's id with its colons undone. */
    key: string;
    textKey: string;
    min: number;
    max: number;
    fallback: number;
    keywords: string[];
    /** The group it is shown under; the limits when absent. */
    group?: "limits" | "stuck" | "initiatives";
}

/** The limits, with srv's defaults and bounds. */
export const SUPERVISOR_LIMITS: LimitSetting[] = [
    { key: "supervisor:steady:continuations", textKey: "steadyContinuations", min: 1, max: 100, fallback: 5, keywords: ["steady", "continuations in a row"] },
    { key: "supervisor:steady:minutes", textKey: "steadyMinutes", min: 0, max: 1440, fallback: 0, keywords: ["steady", "time cap", "minutes"] },
    { key: "supervisor:drive:continuations", textKey: "driveContinuations", min: 1, max: 100, fallback: 15, keywords: ["drive", "continuations in a row"] },
    { key: "supervisor:drive:minutes", textKey: "driveMinutes", min: 0, max: 1440, fallback: 120, keywords: ["drive", "time cap", "minutes"] },
    { key: "supervisor:noprogress", textKey: "noprogress", min: 1, max: 10, fallback: 2, keywords: ["no progress", "no tool", "stuck"] },
    { key: "supervisor:quiet", textKey: "quiet", min: 0, max: 1440, fallback: 10, keywords: ["quiet", "idle", "judge after", "look", "minutes"] },
    { key: "supervisor:cooldown", textKey: "cooldown", min: 0, max: 600, fallback: 30, keywords: ["cooldown", "wait", "delay", "seconds"] },
    { key: "supervisor:hourly", textKey: "hourly", min: 0, max: 1000, fallback: 60, keywords: ["fleet budget", "judge calls per hour", "continuations per hour", "budget"] },
    { key: "supervisor:daily", textKey: "daily", min: 0, max: 100000, fallback: 2000, keywords: ["daily cap", "judge calls per day", "fleet", "budget"] },
    { key: "supervisor:daily:agent", textKey: "dailyAgent", min: 0, max: 100000, fallback: 200, keywords: ["daily cap", "judge calls per day", "per agent", "budget"] },
    { key: "supervisor:stuck:minutes", textKey: "stuckMinutes", min: 0, max: 1440, fallback: 20, keywords: ["stuck", "silent", "no output", "minutes"], group: "stuck" },
    { key: "supervisor:stuck:toolminutes", textKey: "stuckToolMinutes", min: 1, max: 1440, fallback: 60, keywords: ["stuck", "tool", "running tool", "minutes"], group: "stuck" },
    { key: "supervisor:stuck:overlong", textKey: "stuckOverlong", min: 1, max: 1440, fallback: 45, keywords: ["stuck", "overlong", "too long", "turn length", "minutes"], group: "stuck" },
    { key: "supervisor:initiatives:quiet", textKey: "initiativeQuiet", min: 0, max: 1440, fallback: 60, keywords: ["initiative", "aim", "remind", "idle", "minutes"], group: "initiatives" },
    { key: "supervisor:initiatives:busy", textKey: "initiativeBusy", min: 0, max: 1440, fallback: 180, keywords: ["initiative", "aim", "remind", "busy", "minutes"], group: "initiatives" },
];

/** The judge's choices (`supervisor:judge`, srv's `JudgeChoice`): the first that is there, or one runner only. */
const JUDGE_CHOICES = ["auto", "claude", "route", "local"] as const;

/** The judge's text settings: the route and model it asks, and the address of a model server. */
const JUDGE_TEXTS = [
    { key: "supervisor:judge:route", textKey: "judgeRoute", placeholder: "openrouter", keywords: ["route", "openrouter", "model route"] },
    { key: "supervisor:judge:model", textKey: "judgeModel", get placeholder() { return t("settings.supervisor.judgeModel.placeholder"); }, keywords: ["model"] },
    { key: "supervisor:judge:local", textKey: "judgeLocal", placeholder: "http://127.0.0.1:11434", keywords: ["local", "ollama", "lm studio", "model server", "address"] },
] as const;

const judgeChoice = (settings: Record<string, unknown> | null | undefined): string => {
    const v = settings?.["supervisor:judge"];
    return typeof v === "string" && (JUDGE_CHOICES as readonly string[]).includes(v) ? v : "auto";
};
const textValue = (settings: Record<string, unknown> | null | undefined, key: string): string => {
    const v = settings?.[key];
    return typeof v === "string" ? v : "";
};

interface NoticeSetting {
    key: string;
    textKey: string;
}

/** Which stops send an OS notice; the rows and the history show every stop whatever these say. */
export const SUPERVISOR_NOTICES: NoticeSetting[] = [
    { key: "supervisor:notify:needsyou", textKey: "notifyNeedsyou" },
    { key: "supervisor:notify:limit", textKey: "notifyLimit" },
    { key: "supervisor:notify:failed", textKey: "notifyFailed" },
    { key: "supervisor:notify:done", textKey: "notifyDone" },
];

/** A notice setting's value; every notice is on until turned off. */
function noticeOn(settings: Record<string, unknown> | null | undefined, item: NoticeSetting): boolean {
    return settings?.[item.key] !== false;
}

/** A setting's value, or its default when unset. */
function limitValue(settings: Record<string, unknown> | null | undefined, item: LimitSetting): number {
    const v = settings?.[item.key];
    return typeof v === "number" ? v : item.fallback;
}

const rowId = (key: string) => `supervisor.${key.slice("supervisor:".length).replaceAll(":", "_")}`;

// ── Search index — see appearance-section.tsx's header comment for the pattern. ──

const ENABLED = settingEntry({
    id: "supervisor.enabled",
    labelKey: "settings.supervisor.enabled.label",
    descriptionKey: "settings.supervisor.enabled.description",
    section: "supervisor",
    keywords: ["supervisor", "master switch", "autopilot", "keep going", "continue", "continuation", "steady", "drive", "swarm", "supervisor:enabled"],
});

const entryOf = (item: { key: string; textKey: string }, group: "limits" | "notices" | "stuck" | "judge" | "initiatives", more: string[]): SettingsIndexEntry =>
    settingEntry({
        id: rowId(item.key),
        labelKey: `settings.supervisor.${item.textKey}.label`,
        descriptionKey: `settings.supervisor.${item.textKey}.description`,
        groupKey: `settings.supervisor.group.${group}`,
        section: "supervisor",
        keywords: ["supervisor", "swarm", item.key, ...more],
    });

const AUTOWORKERS = settingEntry({
    id: "supervisor.autoworkers",
    labelKey: "settings.supervisor.autoworkers.label",
    descriptionKey: "settings.supervisor.autoworkers.description",
    section: "supervisor",
    keywords: ["supervisor", "workers", "kanban", "task", "automatic", "steady", "supervisor:autoworkers"],
});
const JUDGE = entryOf({ key: "supervisor:judge", textKey: "judge" }, "judge", ["judge runner", "who runs the judge", "claude", "route", "local", "model"]);
const JUDGE_OTHERS = entryOf({ key: "supervisor:judge:othervendors", textKey: "judgeOthers" }, "judge", ["claude", "vendor", "provider", "privacy", "allow"]);
const LIMIT_ENTRIES = SUPERVISOR_LIMITS.map((item) => entryOf(item, item.group ?? "limits", item.keywords));
const JUDGE_TEXT_ENTRIES = JUDGE_TEXTS.map((item) => entryOf(item, "judge", [...item.keywords]));
const NOTICE_ENTRIES = SUPERVISOR_NOTICES.map((item) => entryOf(item, "notices", ["notify", "notification", "tray"]));

export const SUPERVISOR_SETTINGS: Record<string, SettingsIndexEntry> = Object.fromEntries(
    [ENABLED, AUTOWORKERS, ...LIMIT_ENTRIES, JUDGE, JUDGE_OTHERS, ...JUDGE_TEXT_ENTRIES, ...NOTICE_ENTRIES].map((entry) => [entry.id, entry])
);

/** A row of numbers for each limit of `group`, with srv's bounds. */
function LimitRows(props: { group: "limits" | "stuck" | "initiatives" }): JSX.Element {
    const settings = () => (settingsAtom() ?? {}) as Record<string, unknown>;
    return (
        <For each={SUPERVISOR_LIMITS.filter((item) => (item.group ?? "limits") === props.group)}>
            {(item) => (
                <SettingRow
                    id={rowId(item.key)}
                    settingKey={item.key}
                    label={SUPERVISOR_SETTINGS[rowId(item.key)].label}
                    description={SUPERVISOR_SETTINGS[rowId(item.key)].description}
                    control={
                        <NumberControl
                            class="setting-number"
                            min={item.min}
                            max={item.max}
                            step={1}
                            parse="int"
                            value={limitValue(settings(), item)}
                            onChange={(v) => set(item.key, v)}
                        />
                    }
                />
            )}
        </For>
    );
}

/** Who runs the judge, and the route, model and address it needs; empty text is unset. */
function JudgeRows(): JSX.Element {
    const settings = () => (settingsAtom() ?? {}) as Record<string, unknown>;
    return (
        <>
            <SettingRow
                id={JUDGE.id}
                settingKey="supervisor:judge"
                label={JUDGE.label}
                description={JUDGE.description}
                control={
                    <Select
                        class="setting-select"
                        ariaLabel={JUDGE.label}
                        value={judgeChoice(settings())}
                        onChange={(v) => set("supervisor:judge", v)}
                        options={JUDGE_CHOICES.map((c) => ({ value: c, label: t(`settings.supervisor.judge.${c}`) }))}
                    />
                }
            />
            <SettingRow
                id={JUDGE_OTHERS.id}
                settingKey="supervisor:judge:othervendors"
                label={JUDGE_OTHERS.label}
                description={JUDGE_OTHERS.description}
                control={<ToggleControl checked={settings()["supervisor:judge:othervendors"] === true} onChange={(v) => set("supervisor:judge:othervendors", v)} />}
            />
            <For each={JUDGE_TEXTS}>
                {(item) => {
                    const entry = SUPERVISOR_SETTINGS[rowId(item.key)];
                    return (
                        <SettingRow
                            id={entry.id}
                            settingKey={item.key}
                            label={entry.label}
                            description={entry.description}
                            control={
                                <TextInput
                                    // The usual text field of Settings (left-aligned, full width in a narrow row); a model server's address is the long one.
                                    class={item.key === "supervisor:judge:local" ? "setting-text setting-text--address" : "setting-text"}
                                    aria-label={entry.label}
                                    // A placeholder of its own keeps the row's label on the left (without one the field shows the label as its ghost text).
                                    placeholder={item.placeholder}
                                    value={textValue(settings(), item.key)}
                                    onBlur={(e) => set(item.key, e.currentTarget.value.trim() || null)}
                                />
                            }
                        />
                    );
                }}
            </For>
        </>
    );
}

export function SupervisorSection(): JSX.Element {
    const settings = () => (settingsAtom() ?? {}) as Record<string, unknown>;
    const entry = (item: NoticeSetting) => SUPERVISOR_SETTINGS[rowId(item.key)];
    return (
        <div class="settings-section-body">
            {/* The master switch first, its explanation always visible: what it allows, and that each agent needs its own mode. */}
            <SettingRow
                id={ENABLED.id}
                settingKey="supervisor:enabled"
                label={ENABLED.label}
                description={ENABLED.description}
                control={<ToggleControl checked={supervisorEnabled(settings())} onChange={(v) => set("supervisor:enabled", v)} />}
            />
            <SettingRow
                id={AUTOWORKERS.id}
                settingKey="supervisor:autoworkers"
                label={AUTOWORKERS.label}
                description={AUTOWORKERS.description}
                control={<ToggleControl checked={settings()["supervisor:autoworkers"] !== false} onChange={(v) => set("supervisor:autoworkers", v)} />}
            />
            <SectionHeader label={t("settings.supervisor.group.judge")} />
            <JudgeRows />
            <SectionHeader label={t("settings.supervisor.group.limits")} />
            <LimitRows group="limits" />
            <SectionHeader label={t("settings.supervisor.group.stuck")} />
            <LimitRows group="stuck" />
            <SectionHeader label={t("settings.supervisor.group.initiatives")} />
            <LimitRows group="initiatives" />
            <SectionHeader label={t("settings.supervisor.group.notices")} />
            <For each={SUPERVISOR_NOTICES}>
                {(item) => (
                    <SettingRow
                        id={rowId(item.key)}
                        settingKey={item.key}
                        label={entry(item).label}
                        description={entry(item).description}
                        control={<ToggleControl checked={noticeOn(settings(), item)} onChange={(v) => set(item.key, v)} />}
                    />
                )}
            </For>
            <p class="settings-section-note">{t("settings.supervisor.note")}</p>
        </div>
    );
}
