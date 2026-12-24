// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The groups of Settings → Notifications & tray (notifications-section.tsx lays them out): the desktop notifications
// and what they cover, the test button, the system tray rows and start at login. Each group is its rows, as a fragment.

import { t } from "@/app/i18n/i18n";
import { Button, Select, TextInput } from "@/app/element/ui";
import { createSignal, Match, Show, Switch, type JSX } from "solid-js";

import { hostHas } from "@/util/host-caps";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { SettingsIndexEntry } from "../settings-model";
import { SectionHeader, set, SettingRow, ToggleControl } from "../settings-controls";
import { NOTIFICATIONS_SETTINGS } from "./notifications-settings-index";
import { isValidQuietHours } from "./notifications-quiet-hours";
import { s, type AutostartState, type HostNotifications } from "./notifications-section-state";

const kindRow = (entry: SettingsIndexEntry, key: string, fallback = true) => (
    <SettingRow
        settingKey={key}
        id={entry.id}
        indent
        label={entry.label}
        description={entry.description}
        control={
            <ToggleControl checked={(s()[key] as boolean | undefined) ?? fallback} onChange={(v) => set(key, v)} />
        }
    />
);

/** Quiet hours: validate with srv's HH:MM-HH:MM rule before saving; an invalid value stays unsaved and shows the example. */
function QuietHoursRow(): JSX.Element {
    const [quietError, setQuietError] = createSignal<string>();
    const [edited, setEdited] = createSignal(false);
    const stored = () => ((s()["notify:quiethours"] as string | undefined) ?? "").trim();
    const storedError = () =>
        !edited() && stored() && !isValidQuietHours(stored())
            ? t("settings.notifications.quietHours.storedInvalid")
            : undefined;
    const saveQuietHours = (raw: string) => {
        const value = raw.trim();
        if (!value) {
            setQuietError(undefined);
            set("notify:quiethours", null);
            return;
        }
        if (!isValidQuietHours(value)) {
            setQuietError(t("settings.notifications.quietHours.invalid"));
            return;
        }
        setQuietError(undefined);
        set("notify:quiethours", value);
    };
    return (
        <SettingRow
            settingKey="notify:quiethours"
            id={NOTIFICATIONS_SETTINGS.quietHours.id}
            indent
            label={NOTIFICATIONS_SETTINGS.quietHours.label}
            description={NOTIFICATIONS_SETTINGS.quietHours.description}
            error={quietError() ?? storedError()}
            control={
                <TextInput
                    class="setting-text"
                    type="text"
                    value={(s()["notify:quiethours"] as string) ?? ""}
                    placeholder="22:00-08:00"
                    onInput={() => {
                        setEdited(true);
                        if (quietError()) setQuietError(undefined);
                    }}
                    onBlur={(e) => saveQuietHours(e.currentTarget.value)}
                />
            }
        />
    );
}

const blockedText = () => <span class="setting-devices-muted">{t("settings.notifications.browser.blocked")}</span>;

/** AgentMux Web: whether this browser may notify, and the button that asks it. */
function BrowserPermissionRow({ browser }: { browser: NonNullable<HostNotifications> }): JSX.Element {
    return (
        <SettingRow
            label={t("settings.notifications.browser.label")}
            description={t("settings.notifications.browser.description")}
            control={
                <Switch>
                    <Match when={browser.state() === "default"}>
                        <Button onClick={() => browser.request()}>{t("settings.notifications.browser.allow")}</Button>
                    </Match>
                    <Match when={browser.state() === "granted"}>
                        <span class="setting-devices-muted">{t("settings.notifications.browser.allowed")}</span>
                    </Match>
                    <Match when={browser.state() === "denied"}>{blockedText()}</Match>
                </Switch>
            }
        />
    );
}

/** Quiet hours: validate with srv's HH:MM-HH:MM rule before saving; an invalid value stays unsaved and shows the example. */
function QuietHoursRow(): JSX.Element {
    const [quietError, setQuietError] = createSignal<string>();
    const [edited, setEdited] = createSignal(false);
    const stored = () => ((s()["notify:quiethours"] as string | undefined) ?? "").trim();
    const storedError = () =>
        !edited() && stored() && !isValidQuietHours(stored())
            ? t("settings.notifications.quietHours.storedInvalid")
            : undefined;
    const saveQuietHours = (raw: string) => {
        const value = raw.trim();
        if (!value) {
            setQuietError(undefined);
            set("notify:quiethours", null);
            return;
        }
        if (!isValidQuietHours(value)) {
            setQuietError(t("settings.notifications.quietHours.invalid"));
            return;
        }
        setQuietError(undefined);
        set("notify:quiethours", value);
    };
    return (
        <SettingRow
            settingKey="notify:quiethours"
            id={NOTIFICATIONS_SETTINGS.quietHours.id}
            indent
            label={NOTIFICATIONS_SETTINGS.quietHours.label}
            description={NOTIFICATIONS_SETTINGS.quietHours.description}
            error={quietError() ?? storedError()}
            control={
                <TextInput
                    class="setting-text"
                    type="text"
                    value={(s()["notify:quiethours"] as string) ?? ""}
                    placeholder="22:00-08:00"
                    onInput={() => {
                        setEdited(true);
                        if (quietError()) setQuietError(undefined);
                    }}
                    onBlur={(e) => saveQuietHours(e.currentTarget.value)}
                />
            }
        />
    );
}

/** When notifications stay quiet: the quiet hours, and what still gets through a pause. */
function QuietRows(): JSX.Element {
    return (
        <>
            <QuietHoursRow />
            <SettingRow
                settingKey="notify:pause:allowattention"
                id={NOTIFICATIONS_SETTINGS.pauseAllowAttention.id}
                indent
                label={NOTIFICATIONS_SETTINGS.pauseAllowAttention.label}
                description={NOTIFICATIONS_SETTINGS.pauseAllowAttention.description}
                control={
                    <ToggleControl
                        checked={!!(s()["notify:pause:allowattention"] as boolean)}
                        onChange={(v) => set("notify:pause:allowattention", v)}
                    />
                }
            />
        </>
    );
}

/** The desktop notifications: their switch, and while it is on when to notify, which events, the quiet hours and the
 *  preview. In AgentMux Web (`browser`) they are the browser's, or a line saying it has none. */
export function OsNotificationsGroup({ browser }: { browser: HostNotifications }): JSX.Element {
    if (browser?.state() === "unsupported") {
        return (
            <>
                <SectionHeader label={t("settings.notifications.group.notifications")} />
                <div class="setting-devices-muted">{t("settings.notifications.browser.unsupported")}</div>
            </>
        );
    }
    const osOn = () => (s()["notify:os:enabled"] as boolean | undefined) ?? true;
    return (
        <>
            <SectionHeader label={t("settings.notifications.group.notifications")} />
            {browser && <BrowserPermissionRow browser={browser} />}
            <SettingRow
                settingKey="notify:os:enabled"
                id={NOTIFICATIONS_SETTINGS.osEnabled.id}
                label={NOTIFICATIONS_SETTINGS.osEnabled.label}
                description={NOTIFICATIONS_SETTINGS.osEnabled.description}
                control={<ToggleControl checked={osOn()} onChange={(v) => set("notify:os:enabled", v)} />}
            />
            <Show when={osOn()}>
                <SettingRow
                    settingKey="notify:os:when"
                    id={NOTIFICATIONS_SETTINGS.osWhen.id}
                    indent
                    label={NOTIFICATIONS_SETTINGS.osWhen.label}
                    description={NOTIFICATIONS_SETTINGS.osWhen.description}
                    control={
                        <Select
                            class="setting-select"
                            value={(s()["notify:os:when"] as string) ?? "unfocused"}
                            onChange={(v) => set("notify:os:when", v)}
                        >
                            <option value="unfocused">{t("settings.notifications.when.unfocused")}</option>
                            <option value="always">{t("settings.notifications.when.always")}</option>
                            <option value="never">{t("settings.notifications.when.never")}</option>
                        </Select>
                    }
                />
                {kindRow(NOTIFICATIONS_SETTINGS.osInputWaiting, "notify:os:inputwaiting")}
                {kindRow(NOTIFICATIONS_SETTINGS.osTurnCompleted, "notify:os:turncompleted")}
                {kindRow(NOTIFICATIONS_SETTINGS.osTurnCompletedExternal, "notify:os:turncompleted:external", false)}
                {kindRow(NOTIFICATIONS_SETTINGS.osTurnErrored, "notify:os:turnerrored")}
                {kindRow(NOTIFICATIONS_SETTINGS.osAgentCrashed, "notify:os:agentcrashed")}
                {kindRow(NOTIFICATIONS_SETTINGS.osNeedsReview, "notify:os:messageneedsreview")}
                {kindRow(NOTIFICATIONS_SETTINGS.osCloudSignedOut, "notify:os:cloudsignedout")}
                {kindRow(NOTIFICATIONS_SETTINGS.osAccountUnavailable, "notify:os:accountunavailable")}
                {kindRow(NOTIFICATIONS_SETTINGS.osJobFailed, "notify:os:jobfailed")}
                {kindRow(NOTIFICATIONS_SETTINGS.osVaultExpiring, "notify:os:vaultexpiring")}
                {kindRow(NOTIFICATIONS_SETTINGS.osSummary, "notify:os:summary")}
                {/* A tab has no taskbar button of its own to badge. */}
                {!browser && kindRow(NOTIFICATIONS_SETTINGS.taskbarAttention, "notify:taskbar:attention")}
                <QuietRows />
                <SettingRow
                    settingKey="notify:os:preview"
                    id={NOTIFICATIONS_SETTINGS.osPreview.id}
                    indent
                    label={NOTIFICATIONS_SETTINGS.osPreview.label}
                    description={NOTIFICATIONS_SETTINGS.osPreview.description}
                    control={
                        <Select
                            class="setting-select"
                            value={(s()["notify:os:preview"] as string) ?? "redacted"}
                            onChange={(v) => set("notify:os:preview", v)}
                        >
                            <option value="redacted">{t("settings.notifications.preview.short")}</option>
                            <option value="full">{t("settings.notifications.preview.long")}</option>
                            <option value="none">{t("settings.notifications.preview.titleOnly")}</option>
                        </Select>
                    }
                />
            </Show>
        </>
    );
}

/** The button that sends a test notification. A browser is asked first, and one that can't show it gets no button. */
export function TestNotificationRow({ browser }: { browser: HostNotifications }): JSX.Element {
    if (browser?.state() === "unsupported") return <></>;
    const send = async () => {
        if (browser && browser.state() !== "granted" && (await browser.request()) !== "granted") return;
        await RpcApi.NotifyTestCommand(TabRpcClient);
    };
    return (
        <>
            <SettingRow
                id={NOTIFICATIONS_SETTINGS.osTest.id}
                label={NOTIFICATIONS_SETTINGS.osTest.label}
                description={NOTIFICATIONS_SETTINGS.osTest.description}
                control={
                    <Show when={browser?.state() !== "denied"} fallback={blockedText()}>
                        <Button onClick={() => send().catch(() => {})}>{t("settings.notifications.test.send")}</Button>
                    </Show>
                }
            />
        </>
    );
}

/** The system tray rows, on a host that has a tray. */
export function TrayGroup(): JSX.Element {
    return (
        <>
            {/* Desktop-only: a host without a tray or login entries doesn't show these. */}
            <Show when={hostHas("tray") || hostHas("autostart")}>
                <SectionHeader label={t("settings.notifications.group.systemTray")} />
            </Show>
            <Show when={hostHas("tray")}>
                <SettingRow
                    settingKey="app:showtray"
                    id={NOTIFICATIONS_SETTINGS.showTray.id}
                    label={NOTIFICATIONS_SETTINGS.showTray.label}
                    description={NOTIFICATIONS_SETTINGS.showTray.description}
                    control={
                        <ToggleControl
                            checked={(s()["app:showtray"] as boolean | undefined) ?? true}
                            onChange={(v) => set("app:showtray", v)}
                        />
                    }
                />
                <SettingRow
                    settingKey="app:runinbackground"
                    id={NOTIFICATIONS_SETTINGS.runInBackground.id}
                    label={NOTIFICATIONS_SETTINGS.runInBackground.label}
                    description={NOTIFICATIONS_SETTINGS.runInBackground.description}
                    control={
                        <ToggleControl
                            checked={(s()["app:runinbackground"] as boolean | undefined) ?? false}
                            onChange={(v) => set("app:runinbackground", v)}
                        />
                    }
                />
            </Show>
        </>
    );
}

/** Start at login, on a host that manages login entries. */
export function StartAtLoginRow({ a }: { a: AutostartState }): JSX.Element {
    return (
        <>
            <Show when={hostHas("autostart")}>
                <SettingRow
                    settingKey="app:startatlogin"
                    id={NOTIFICATIONS_SETTINGS.autostart.id}
                    label={NOTIFICATIONS_SETTINGS.autostart.label}
                    description={a.autostartDescription()}
                    control={
                        <Show
                            when={a.autostart()?.available !== false}
                            fallback={<ToggleControl checked={false} onChange={() => {}} />}
                        >
                            {/* The button beside the switch, not above it: a field's control column stacks its children. */}
                            <div class="setting-control-pair">
                                <Show when={a.fix()}>
                                    {(kind) => (
                                        <Button onClick={a.applyFix}>
                                            {kind() === "repair"
                                                ? t("settings.notifications.autostart.repair")
                                                : kind() === "approve"
                                                  ? t("settings.notifications.autostart.openLoginItems")
                                                  : t("settings.notifications.autostart.useThisBuild")}
                                        </Button>
                                    )}
                                </Show>
                                <ToggleControl checked={a.startAtLogin()} onChange={(v) => set("app:startatlogin", v)} />
                            </div>
                        </Show>
                    }
                />
            </Show>
        </>
    );
}

/** The bell's history of toasts, and the notices under To review that are raised at start. */
export function HistoryGroup(): JSX.Element {
    const noticesOn = () => (s()["notify:notices"] as boolean | undefined) ?? true;
    return (
        <>
            <SectionHeader label={t("settings.notifications.group.history")} />
            <SettingRow
                settingKey="notify:history"
                id={NOTIFICATIONS_SETTINGS.history.id}
                label={NOTIFICATIONS_SETTINGS.history.label}
                description={NOTIFICATIONS_SETTINGS.history.description}
                control={<ToggleControl checked={(s()["notify:history"] as boolean | undefined) ?? true} onChange={(v) => set("notify:history", v)} />}
            />
            <SettingRow
                settingKey="notify:notices"
                id={NOTIFICATIONS_SETTINGS.notices.id}
                label={NOTIFICATIONS_SETTINGS.notices.label}
                description={NOTIFICATIONS_SETTINGS.notices.description}
                control={<ToggleControl checked={noticesOn()} onChange={(v) => set("notify:notices", v)} />}
            />
            <Show when={noticesOn()}>{kindRow(NOTIFICATIONS_SETTINGS.noticesToast, "notify:notices:toast")}</Show>
        </>
    );
}
