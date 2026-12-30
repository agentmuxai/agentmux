// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The groups of Settings → Advanced (advanced-section.tsx lays them out): Terminal, Agent panes in three runs,
// Sysinfo widget, Drag & drop, Environment and Developer. Each group is its header and its rows.

import { t } from "@/app/i18n/i18n";
import { Button, SegmentedControl, TextInput } from "@/app/element/ui";
import { For, Show, type JSX } from "solid-js";

import { DEV_MODE_KEY, devModeOn, setDevMode } from "@/app/store/dev-mode";
import { settingsAtom } from "@/app/store/global";
import { KANBAN_REMINDERS_SETTING, kanbanRemindersOn } from "@/app/view/kanban/kanban-reminders";
import { resolveSkidNotches, SKID_NOTCHES_MAX, SKID_NOTCHES_SETTING } from "@/app/view/agent/components/scroll-handoff";
import {
    resolveToolRowLineHeight,
    TOOL_ROW_LINE_HEIGHT_MAX,
    TOOL_ROW_LINE_HEIGHT_MIN,
    TOOL_ROW_LINE_HEIGHT_SETTING,
    TOOL_ROW_LINE_HEIGHT_STEP,
} from "@/app/view/agent/tool-row-line-height";
import { KeyValueEditor, NumberControl, SectionHeader, set, setMany, SettingRow, ToggleControl } from "../settings-controls";
import { trackSave } from "../settings-saved";
import { ADVANCED_SETTINGS, openHistoryStorage, openMoveIn } from "./advanced-settings-index";
import { SentFiles } from "./sent-files";

const s = () => settingsAtom() ?? ({} as any);

/** The setting a gateway route's daily spend cap is kept under (the gateway reads it at each request). */
const routeCapSetting = (route: string) => `model:spend_cap_usd:${route}`;
const DEFAULT_ROUTE_CAP_USD = 500;

/**
 * The gateway's routes, each with its own cap: OpenRouter, Bedrock, and the Anthropic key route that agents bound to an API-key
 * account use (catalog::ROUTES and KEY_ROUTE_ID in model_gateway/catalog.rs). One cap field for the first was why a raised
 * cap left a key account's agents stopped at the default.
 */
const ROUTE_CAPS = [
    { route: "openrouter", entry: ADVANCED_SETTINGS.routeSpendCapOpenrouter },
    { route: "bedrock", entry: ADVANCED_SETTINGS.routeSpendCapBedrock },
    { route: "anthropic", entry: ADVANCED_SETTINGS.routeSpendCapAnthropic },
] as const;

/** The settings that say where Bedrock requests go (`model_gateway/bedrock.rs` reads them at each request). */
const BEDROCK_REGION = "model:bedrock_region";
const BEDROCK_PROFILE = "model:bedrock_profile";
const DEFAULT_BEDROCK_REGION = "us-east-1";
const AGY_VERTEX_CAP = "agy:vertex:monthly_cap_usd";
const AGY_VERTEX_CONFIRMED = "agy:vertex:owner_confirmed";
const AGY_VERTEX_CONFIRMED_PROJECT = "agy:vertex:confirmed_project";
const AGY_VERTEX_PROJECT = "agy:vertex:project";
const AGY_VERTEX_SERVICE_ACCOUNT = "agy:vertex:service_account";
const DEFAULT_AGY_VERTEX_CAP_USD = 150;
/** A region as AWS names it: lower-case words and a number (`us-east-1`, `ap-southeast-2`). srv reads anything else as the default. */
const REGION_NAME = /^[a-z]{2,}(-[a-z]{2,})+-\d{1,2}$/;

/** The profile the setting holds: `us`, or `global` for anything else, as srv reads it. */
const bedrockProfileShown = (stored: unknown): "global" | "us" => (typeof stored === "string" && stored.trim().toLowerCase() === "us" ? "us" : "global");

/** The cap in dollars as the field shows it: unset is the default, `none` or 0 is shown as 0 (no cap). */
function routeCapShown(stored: unknown): number {
    if (stored == null) return DEFAULT_ROUTE_CAP_USD;
    if (typeof stored === "string" && /^(none|unlimited|off)$/i.test(stored.trim())) return 0;
    const n = Number(typeof stored === "string" ? stored.trim().replace(/^\$/, "") : stored);
    return Number.isFinite(n) && n >= 0 ? n : DEFAULT_ROUTE_CAP_USD;
}

/** A limit setting: "auto" (shown as it is, stored as unset), 0 for no limit, or a positive number. */
function LimitInput(props: { settingKey: "agent:container_memory" | "agent:container_cpus"; value: unknown }): JSX.Element {
    return (
        <TextInput
            class="setting-number setting-number--wide"
            placeholder="auto"
            value={props.value == null ? "auto" : String(props.value)}
            onBlur={(e) => {
                const raw = e.currentTarget.value.trim().toLowerCase();
                if (raw === "" || raw === "auto") {
                    set(props.settingKey, null);
                    return;
                }
                const n = Number(raw);
                if (Number.isFinite(n) && n >= 0) set(props.settingKey, n);
                else e.currentTarget.value = props.value == null ? "auto" : String(props.value);
            }}
        />
    );
}

/** Conversation history: where it is kept and for how long is the Audit pane's Storage section, and
 *  bringing another tool's history in is the Move in pane; two rows open them. Between them, the files sent to agents. */
export function HistoryGroup(): JSX.Element {
    return (
        <>
            <SectionHeader label={t("settings.advanced.group.history")} />
            <SettingRow
                id={ADVANCED_SETTINGS.historyStorage.id}
                label={ADVANCED_SETTINGS.historyStorage.label}
                description={ADVANCED_SETTINGS.historyStorage.description}
                control={<Button onClick={openHistoryStorage}>{t("settings.advanced.historyStorage.open")}</Button>}
            />
            <SentFiles />
            <SettingRow
                id={ADVANCED_SETTINGS.moveIn.id}
                label={ADVANCED_SETTINGS.moveIn.label}
                description={ADVANCED_SETTINGS.moveIn.description}
                control={<Button onClick={openMoveIn}>{t("settings.advanced.moveIn.open")}</Button>}
            />
        </>
    );
}

/** Terminal (power user). */
export function TerminalGroup(): JSX.Element {
    return (
        <>
            <SectionHeader label={t("settings.advanced.group.terminalPowerUser")} />
            <SettingRow
                id={ADVANCED_SETTINGS.disableWebgl.id}
                settingKey="term:disablewebgl"
                label={ADVANCED_SETTINGS.disableWebgl.label}
                description={ADVANCED_SETTINGS.disableWebgl.description}
                control={
                    <ToggleControl
                        checked={!!(s()["term:disablewebgl"] as boolean)}
                        onChange={(v) => set("term:disablewebgl", v)}
                    />
                }
            />
        </>
    );
}

/** The Bedrock route's two settings that say where its requests go: the AWS region and the cross-region profile. */
function BedrockRouteSettings(): JSX.Element {
    return (
        <>
            <SettingRow
                id={ADVANCED_SETTINGS.bedrockRegion.id}
                settingKey={BEDROCK_REGION}
                label={ADVANCED_SETTINGS.bedrockRegion.label}
                description={ADVANCED_SETTINGS.bedrockRegion.description}
                control={
                    <TextInput
                        class="setting-number setting-number--wide"
                        placeholder={DEFAULT_BEDROCK_REGION}
                        value={(s()[BEDROCK_REGION] as string) ?? DEFAULT_BEDROCK_REGION}
                        onBlur={(e) => {
                            const raw = e.currentTarget.value.trim();
                            if (raw === "" || raw === DEFAULT_BEDROCK_REGION) set(BEDROCK_REGION, null);
                            else if (REGION_NAME.test(raw)) set(BEDROCK_REGION, raw);
                            else e.currentTarget.value = (s()[BEDROCK_REGION] as string) ?? DEFAULT_BEDROCK_REGION;
                        }}
                    />
                }
            />
            <SettingRow
                id={ADVANCED_SETTINGS.bedrockProfile.id}
                settingKey={BEDROCK_PROFILE}
                label={ADVANCED_SETTINGS.bedrockProfile.label}
                description={ADVANCED_SETTINGS.bedrockProfile.description}
                control={
                    <SegmentedControl
                        ariaLabel={ADVANCED_SETTINGS.bedrockProfile.label}
                        value={bedrockProfileShown(s()[BEDROCK_PROFILE])}
                        options={[
                            { value: "global", label: t("settings.advanced.bedrockProfile.global") },
                            { value: "us", label: t("settings.advanced.bedrockProfile.us") },
                        ]}
                        onChange={(v) => set(BEDROCK_PROFILE, v === "us" ? "us" : null)}
                    />
                }
            />
        </>
    );
}

/** Local guardrails for the agy Vertex route. The server enforces the cap; this panel records the owner's acknowledgement. */
function AgyVertexSpendSettings(): JSX.Element {
    const cap = () => {
        const value = Number(s()[AGY_VERTEX_CAP]);
        return Number.isFinite(value) && value >= 0 ? value : DEFAULT_AGY_VERTEX_CAP_USD;
    };
    const project = () => {
        const value = s()[AGY_VERTEX_PROJECT];
        return typeof value === "string" && value.trim() ? value.trim() : undefined;
    };
    const serviceAccount = () => {
        const value = s()[AGY_VERTEX_SERVICE_ACCOUNT];
        return typeof value === "string" && value.trim() ? value.trim() : t("settings.advanced.agyVertexSpend.ownerUnknown");
    };
    // The projects confirmed for billing; an earlier build stored the one name alone.
    const confirmedProjects = (): string[] => {
        const value = s()[AGY_VERTEX_CONFIRMED_PROJECT];
        const all = Array.isArray(value) ? value : [value];
        return s()[AGY_VERTEX_CONFIRMED] === true ? all.filter((p): p is string => typeof p === "string" && p !== "") : [];
    };
    const confirmed = () => confirmedProjects().includes(project() ?? "");
    return (
        <>
            <SectionHeader label={t("settings.advanced.agyVertexSpend.group")} />
            <SettingRow
                id={ADVANCED_SETTINGS.agyVertexSpend.id}
                settingKey={AGY_VERTEX_CAP}
                label={ADVANCED_SETTINGS.agyVertexSpend.label}
                description={ADVANCED_SETTINGS.agyVertexSpend.description}
                control={
                    <div>
                        <div>
                            <strong>{t("settings.advanced.agyVertexSpend.project")}</strong>{" "}
                            <span>{project() ?? t("settings.advanced.agyVertexSpend.notConnected")}</span>
                        </div>
                        <div>
                            <strong>{t("settings.advanced.agyVertexSpend.owner")}</strong>{" "}
                            <span>{serviceAccount()}</span>
                        </div>
                        <div>
                            <strong>{t("settings.advanced.agyVertexSpend.cap")}</strong>
                        </div>
                        <NumberControl
                            class="setting-number setting-number--wide"
                            min={0}
                            step={1}
                            value={cap()}
                            onChange={(value) => {
                                // The cap and the lost acknowledgement are one write: the new cap cannot take effect
                                // while the old owner_confirmed=true still stands before reconfirmation.
                                setMany({ [AGY_VERTEX_CAP]: Math.max(0, value), [AGY_VERTEX_CONFIRMED]: false, [AGY_VERTEX_CONFIRMED_PROJECT]: [] });
                            }}
                        />
                        <div>{t("settings.advanced.agyVertexSpend.monthReset")}</div>
                        <Show when={project() && !confirmed()}>
                            <div role="status">{t("settings.advanced.agyVertexSpend.notConfirmed")}</div>
                        </Show>
                        <Show
                            when={confirmed()}
                            fallback={
                                <Button
                                    disabled={!project()}
                                    onClick={() => {
                                        const connectedProject = project();
                                        if (!connectedProject) return;
                                        // One write: confirmed=true on its own would confirm whatever name is stored
                                        // from before a cap change.
                                        const all = [...confirmedProjects(), connectedProject];
                                        setMany({ [AGY_VERTEX_CONFIRMED]: true, [AGY_VERTEX_CONFIRMED_PROJECT]: all });
                                    }}
                                >
                                    {t("settings.advanced.agyVertexSpend.confirm")}
                                </Button>
                            }
                        >
                            <span class="setting-saved-flag" role="status">
                                {t("settings.advanced.agyVertexSpend.confirmed")}
                            </span>
                        </Show>
                    </div>
                }
            />
        </>
    );
}

/** The line height of the tool-call rows of an agent pane (a multiple of the font size; tool-row-line-height.ts). */
function ToolRowLineHeightSetting(): JSX.Element {
    return (
        <SettingRow
            id={ADVANCED_SETTINGS.toolRowLineHeight.id}
            settingKey={TOOL_ROW_LINE_HEIGHT_SETTING}
            label={ADVANCED_SETTINGS.toolRowLineHeight.label}
            description={ADVANCED_SETTINGS.toolRowLineHeight.description}
            control={
                <NumberControl
                    class="setting-number"
                    min={TOOL_ROW_LINE_HEIGHT_MIN}
                    max={TOOL_ROW_LINE_HEIGHT_MAX}
                    step={TOOL_ROW_LINE_HEIGHT_STEP}
                    value={resolveToolRowLineHeight(s()[TOOL_ROW_LINE_HEIGHT_SETTING])}
                    onChange={(v) => set(TOOL_ROW_LINE_HEIGHT_SETTING, resolveToolRowLineHeight(Math.round(v * 100) / 100))}
                />
            }
        />
    );
}

/** Agent panes: how long a question waits, when to compact, the scroll skid, and the container limits. */
export function AgentPaneLimits(): JSX.Element {
    return (
        <>
            <SectionHeader label={t("settings.advanced.group.agentPanes")} />
            <SettingRow
                id={ADVANCED_SETTINGS.autoAnswerTimeout.id}
                settingKey="agent:askquestiontimeoutms"
                label={ADVANCED_SETTINGS.autoAnswerTimeout.label}
                description={ADVANCED_SETTINGS.autoAnswerTimeout.description}
                control={
                    <NumberControl
                        class="setting-number setting-number--wide"
                        min={1} step={1}
                        value={((s()["agent:askquestiontimeoutms"] as number) ?? 30000) / 1000}
                        onChange={(v) => set("agent:askquestiontimeoutms", Math.round(v * 1000))}
                    />
                }
            />
            <SettingRow
                id={ADVANCED_SETTINGS.compactAt.id}
                settingKey="agent:compactat"
                label={ADVANCED_SETTINGS.compactAt.label}
                description={ADVANCED_SETTINGS.compactAt.description}
                control={
                    <NumberControl
                        class="setting-number setting-number--wide"
                        min={0} step={50}
                        value={((s()["agent:compactat"] as number) ?? 600000) / 1000}
                        onChange={(v) => set("agent:compactat", Math.max(0, Math.round(v)) * 1000)}
                    />
                }
            />
            <For each={ROUTE_CAPS}>
                {(cap) => (
                    <SettingRow
                        id={cap.entry.id}
                        settingKey={routeCapSetting(cap.route)}
                        label={cap.entry.label}
                        description={cap.entry.description}
                        control={
                            <NumberControl
                                class="setting-number setting-number--wide"
                                min={0} step={1}
                                value={routeCapShown(s()[routeCapSetting(cap.route)])}
                                onChange={(v) => set(routeCapSetting(cap.route), Math.max(0, v))}
                            />
                        }
                    />
                )}
            </For>
            <BedrockRouteSettings />
            <AgyVertexSpendSettings />
            <SettingRow
                id={ADVANCED_SETTINGS.previewSkidNotches.id}
                settingKey={SKID_NOTCHES_SETTING}
                label={ADVANCED_SETTINGS.previewSkidNotches.label}
                description={ADVANCED_SETTINGS.previewSkidNotches.description}
                control={
                    <NumberControl
                        class="setting-number"
                        min={0}
                        max={SKID_NOTCHES_MAX}
                        step={1}
                        parse="int"
                        value={resolveSkidNotches(s()[SKID_NOTCHES_SETTING])}
                        onChange={(v) => set(SKID_NOTCHES_SETTING, Math.max(0, Math.min(SKID_NOTCHES_MAX, Math.round(v))))}
                    />
                }
            />
            <ToolRowLineHeightSetting />
            <SettingRow
                id={ADVANCED_SETTINGS.containerMemory.id}
                settingKey="agent:container_memory"
                label={ADVANCED_SETTINGS.containerMemory.label}
                description={ADVANCED_SETTINGS.containerMemory.description}
                control={<LimitInput settingKey="agent:container_memory" value={s()["agent:container_memory"]} />}
            />
            <SettingRow
                id={ADVANCED_SETTINGS.containerCpus.id}
                settingKey="agent:container_cpus"
                label={ADVANCED_SETTINGS.containerCpus.label}
                description={ADVANCED_SETTINGS.containerCpus.description}
                control={<LimitInput settingKey="agent:container_cpus" value={s()["agent:container_cpus"]} />}
            />
        </>
    );
}

/** Agent panes: the sub-agent and Explore models. */
export function AgentPaneModels(): JSX.Element {
    return (
        <>
            <SettingRow
                id={ADVANCED_SETTINGS.subagentModel.id}
                settingKey="agent:subagentmodel"
                label={ADVANCED_SETTINGS.subagentModel.label}
                description={ADVANCED_SETTINGS.subagentModel.description}
                control={
                    <TextInput
                        class="setting-number setting-number--wide"
                        placeholder="sonnet"
                        value={(s()["agent:subagentmodel"] as string) ?? "sonnet"}
                        onBlur={(e) => {
                            const raw = e.currentTarget.value.trim();
                            set("agent:subagentmodel", raw === "" ? null : raw);
                        }}
                    />
                }
            />
            <SettingRow
                id={ADVANCED_SETTINGS.exploreModel.id}
                settingKey="agent:exploremodel"
                label={ADVANCED_SETTINGS.exploreModel.label}
                description={ADVANCED_SETTINGS.exploreModel.description}
                control={
                    <TextInput
                        class="setting-number setting-number--wide"
                        placeholder="haiku"
                        value={(s()["agent:exploremodel"] as string) ?? "haiku"}
                        onBlur={(e) => {
                            const raw = e.currentTarget.value.trim();
                            set("agent:exploremodel", raw === "" ? null : raw);
                        }}
                    />
                }
            />
        </>
    );
}

/** Agent panes: compact hints, overlap notes, retry after reconnect, and backlog reminders. */
export function AgentPaneToggles(): JSX.Element {
    return (
        <>
            <SettingRow
                id={ADVANCED_SETTINGS.compactHints.id}
                settingKey="agent:compacthints"
                label={ADVANCED_SETTINGS.compactHints.label}
                description={ADVANCED_SETTINGS.compactHints.description}
                control={
                    <ToggleControl
                        checked={(s()["agent:compacthints"] as boolean) ?? true}
                        onChange={(v) => set("agent:compacthints", v)}
                    />
                }
            />
            <SettingRow
                id={ADVANCED_SETTINGS.overlapNotes.id}
                settingKey="agent:overlapnotes"
                label={ADVANCED_SETTINGS.overlapNotes.label}
                description={ADVANCED_SETTINGS.overlapNotes.description}
                control={
                    <ToggleControl
                        checked={(s()["agent:overlapnotes"] as boolean) ?? true}
                        onChange={(v) => set("agent:overlapnotes", v)}
                    />
                }
            />
            <SettingRow
                id={ADVANCED_SETTINGS.retryOnReconnect.id}
                settingKey="agent:retryonreconnect"
                label={ADVANCED_SETTINGS.retryOnReconnect.label}
                description={ADVANCED_SETTINGS.retryOnReconnect.description}
                control={
                    <ToggleControl
                        checked={(s()["agent:retryonreconnect"] as boolean) ?? true}
                        onChange={(v) => set("agent:retryonreconnect", v)}
                    />
                }
            />
            <SettingRow
                id={ADVANCED_SETTINGS.kanbanReminders.id}
                settingKey={KANBAN_REMINDERS_SETTING}
                label={ADVANCED_SETTINGS.kanbanReminders.label}
                description={ADVANCED_SETTINGS.kanbanReminders.description}
                control={
                    <ToggleControl
                        checked={kanbanRemindersOn(s())}
                        onChange={(v) => set(KANBAN_REMINDERS_SETTING, v)}
                    />
                }
            />
        </>
    );
}

/** The sysinfo widget. */
export function SysinfoGroup(): JSX.Element {
    return (
        <>
            <SectionHeader label={t("settings.advanced.group.sysinfoWidget")} />
            <SettingRow
                id={ADVANCED_SETTINGS.sampleInterval.id}
                settingKey="telemetry:interval"
                label={ADVANCED_SETTINGS.sampleInterval.label}
                description={ADVANCED_SETTINGS.sampleInterval.description}
                control={
                    <NumberControl
                        class="setting-number setting-number--wide"
                        min={1} step={1}
                        value={(s()["telemetry:interval"] as number) ?? 1}
                        onChange={(v) => set("telemetry:interval", v)}
                    />
                }
            />
            <SettingRow
                id={ADVANCED_SETTINGS.historyLength.id}
                settingKey="telemetry:numpoints"
                label={ADVANCED_SETTINGS.historyLength.label}
                description={ADVANCED_SETTINGS.historyLength.description}
                control={
                    <NumberControl
                        class="setting-number setting-number--wide"
                        min={30} max={1024} step={1} parse="int"
                        value={(s()["telemetry:numpoints"] as number) ?? 120}
                        onChange={(v) => set("telemetry:numpoints", v)}
                    />
                }
            />
        </>
    );
}

/** Drag & drop. */
export function DragDropGroup(): JSX.Element {
    return (
        <>
            <SectionHeader label={t("settings.advanced.group.dragDrop")} />
            <SettingRow
                id={ADVANCED_SETTINGS.enableFileDrop.id}
                settingKey="dnd:enabled"
                label={ADVANCED_SETTINGS.enableFileDrop.label}
                description={ADVANCED_SETTINGS.enableFileDrop.description}
                control={
                    <ToggleControl
                        checked={(s()["dnd:enabled"] as boolean) ?? true}
                        onChange={(v) => set("dnd:enabled", v)}
                    />
                }
            />
            <SettingRow
                id={ADVANCED_SETTINGS.insertReferenceToken.id}
                settingKey="dnd:agentinserttoken"
                label={ADVANCED_SETTINGS.insertReferenceToken.label}
                description={ADVANCED_SETTINGS.insertReferenceToken.description}
                control={
                    <ToggleControl
                        checked={(s()["dnd:agentinserttoken"] as boolean) ?? true}
                        onChange={(v) => set("dnd:agentinserttoken", v)}
                    />
                }
            />
            <SettingRow
                id={ADVANCED_SETTINGS.maxConcurrentUploads.id}
                settingKey="dnd:concurrency"
                label={ADVANCED_SETTINGS.maxConcurrentUploads.label}
                description={ADVANCED_SETTINGS.maxConcurrentUploads.description}
                control={
                    <TextInput
                        class="setting-number setting-number--wide"
                        type="number" min={1}
                        placeholder={t("settings.advanced.dndConcurrency.placeholder")}
                        value={(s()["dnd:concurrency"] as number) ?? ""}
                        onBlur={(e) => {
                            const raw = e.currentTarget.value.trim();
                            if (raw === "") { set("dnd:concurrency", null); return; }
                            const v = parseInt(raw, 10);
                            if (!isNaN(v) && v >= 1) set("dnd:concurrency", v);
                        }}
                    />
                }
            />
        </>
    );
}

/** Environment. */
export function EnvironmentGroup(): JSX.Element {
    return (
        <>
            <SectionHeader label={t("settings.advanced.group.environment")} />
            <SettingRow
                id={ADVANCED_SETTINGS.globalEnvVars.id}
                settingKey="cmd:env"
                stacked
                label={ADVANCED_SETTINGS.globalEnvVars.label}
                description={ADVANCED_SETTINGS.globalEnvVars.description}
                control={
                    <KeyValueEditor
                        value={(s()["cmd:env"] as Record<string, string>) ?? {}}
                        onChange={(v) => set("cmd:env", v)}
                    />
                }
            />
        </>
    );
}

/** Developer. */
export function DeveloperGroup(): JSX.Element {
    return (
        <>
            <SectionHeader label={t("settings.advanced.group.developer")} />
            <SettingRow
                settingKey={DEV_MODE_KEY}
                id={ADVANCED_SETTINGS.devMode.id}
                label={ADVANCED_SETTINGS.devMode.label}
                description={ADVANCED_SETTINGS.devMode.description}
                control={<ToggleControl checked={devModeOn()} onChange={(on) => trackSave([DEV_MODE_KEY], setDevMode(on))} />}
            />
        </>
    );
}
