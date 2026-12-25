// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { keyForSystem } from "@/app/store/system-words";
import { getApi } from "@/util/app-api";
import { getPlatform, isWindows } from "@/util/platformutil";
import { settingEntry, type SettingsIndexEntry } from "../settings-model";

/** macOS has a menu bar where Windows and Linux have a system tray. */
export const trayWords = (base: string) => () => keyForSystem(getPlatform(), base, { darwin: `${base}.darwin` });

// ── Search index — see appearance-section.tsx's header comment for the pattern. ──

export const NOTIFICATIONS_SETTINGS = {
    showTray: settingEntry({
        id: "notifications.show_tray",
        labelKey: trayWords("settings.notifications.showTray.label"),
        descriptionKey: () =>
            keyForSystem(getPlatform(), "settings.notifications.showTray.description", {
                win32: "settings.notifications.showTray.description.win32",
                darwin: "settings.notifications.showTray.description.darwin",
            }),
        section: "notifications",
        groupKey: trayWords("settings.notifications.group.systemTray"),
        keywords: ["system tray", "tray icon", "menu bar", "notification area", "app:showtray"],
    }),
    runInBackground: settingEntry({
        id: "notifications.run_in_background",
        labelKey: "settings.notifications.runInBackground.label",
        descriptionKey: trayWords("settings.notifications.runInBackground.description"),
        section: "notifications",
        groupKey: trayWords("settings.notifications.group.systemTray"),
        keywords: ["background", "minimize to tray", "close to tray", "keep running", "app:runinbackground"],
    }),
    autostart: settingEntry({
        id: "notifications.autostart",
        labelKey: "settings.notifications.autostart.label",
        descriptionKey: trayWords("settings.notifications.autostart.description"),
        section: "notifications",
        groupKey: trayWords("settings.notifications.group.systemTray"),
        keywords: ["auto start", "autostart", "launch at login", "startup", "run at boot", "login items", "app:startatlogin"],
    }),
    osEnabled: settingEntry({
        id: "notifications.os_enabled",
        labelKey: "settings.notifications.osEnabled.label",
        descriptionKey: "settings.notifications.osEnabled.description",
        section: "notifications",
        groupKey: "settings.notifications.group.notifications",
        keywords: ["toast", "os notification", "system notification", "alert", "action center", "notify:os:enabled"],
    }),
    osWhen: settingEntry({
        id: "notifications.os_when",
        labelKey: "settings.notifications.osWhen.label",
        descriptionKey: "settings.notifications.osWhen.description",
        section: "notifications",
        groupKey: "settings.notifications.group.notifications",
        keywords: ["focus", "background only", "always notify", "notify:os:when"],
    }),
    osInputWaiting: settingEntry({
        id: "notifications.os_input_waiting",
        labelKey: "settings.notifications.osInputWaiting.label",
        descriptionKey: "settings.notifications.osInputWaiting.description",
        section: "notifications",
        keywords: ["question", "waiting", "blocked", "notify:os:inputwaiting"],
    }),
    osTurnCompleted: settingEntry({
        id: "notifications.os_turn_completed",
        labelKey: "settings.notifications.osTurnCompleted.label",
        descriptionKey: "settings.notifications.osTurnCompleted.description",
        section: "notifications",
        keywords: ["done", "finished", "complete", "notify:os:turncompleted"],
    }),
    osTurnCompletedExternal: settingEntry({
        id: "notifications.os_turn_completed_external",
        labelKey: "settings.notifications.osTurnCompletedExternal.label",
        descriptionKey: "settings.notifications.osTurnCompletedExternal.description",
        section: "notifications",
        keywords: ["jekt", "external", "background", "cron", "notify:os:turncompleted:external"],
    }),
    osTurnErrored: settingEntry({
        id: "notifications.os_turn_errored",
        labelKey: "settings.notifications.osTurnErrored.label",
        descriptionKey: "settings.notifications.osTurnErrored.description",
        section: "notifications",
        keywords: ["error", "failure", "crash", "notify:os:turnerrored"],
    }),
    osAgentCrashed: settingEntry({
        id: "notifications.os_agent_crashed",
        labelKey: "settings.notifications.osAgentCrashed.label",
        descriptionKey: "settings.notifications.osAgentCrashed.description",
        section: "notifications",
        keywords: ["crash", "auth expired", "usage limit", "notify:os:agentcrashed"],
    }),
    osNeedsReview: settingEntry({
        id: "notifications.os_needs_review",
        labelKey: "settings.notifications.osNeedsReview.label",
        descriptionKey: "settings.notifications.osNeedsReview.description",
        section: "notifications",
        keywords: ["jekt", "sensitive", "escalate", "review", "notify:os:messageneedsreview"],
    }),
    osCloudSignedOut: settingEntry({
        id: "notifications.os_cloud_signed_out",
        labelKey: "settings.notifications.osCloudSignedOut.label",
        descriptionKey: "settings.notifications.osCloudSignedOut.description",
        section: "notifications",
        keywords: ["muxbus", "cloud", "sign in", "notify:os:cloudsignedout"],
    }),
    osAccountUnavailable: settingEntry({
        id: "notifications.os_account_unavailable",
        labelKey: "settings.notifications.osAccountUnavailable.label",
        descriptionKey: "settings.notifications.osAccountUnavailable.description",
        section: "notifications",
        keywords: ["quota", "usage limit", "account", "sign in", "notify:os:accountunavailable"],
    }),
    osJobFailed: settingEntry({
        id: "notifications.os_job_failed",
        labelKey: "settings.notifications.osJobFailed.label",
        descriptionKey: "settings.notifications.osJobFailed.description",
        section: "notifications",
        keywords: ["drone", "job", "cron", "schedule", "failed", "incident", "notify:os:jobfailed"],
    }),
    osVaultExpiring: settingEntry({
        id: "notifications.os_vault_expiring",
        labelKey: "settings.notifications.osVaultExpiring.label",
        descriptionKey: "settings.notifications.osVaultExpiring.description",
        section: "notifications",
        keywords: ["vault", "expiry", "expires", "rotate", "key", "token", "notify:os:vaultexpiring"],
    }),
    pauseAllowAttention: settingEntry({
        id: "notifications.pause_allow_attention",
        labelKey: "settings.notifications.pauseAllowAttention.label",
        descriptionKey: trayWords("settings.notifications.pauseAllowAttention.description"),
        section: "notifications",
        groupKey: "settings.notifications.group.notifications",
        keywords: ["pause", "snooze", "do not disturb", "notify:pause:allowattention"],
    }),
    taskbarAttention: settingEntry({
        id: "notifications.taskbar_attention",
        labelKey: "settings.notifications.taskbarAttention.label",
        descriptionKey: "settings.notifications.taskbarAttention.description",
        section: "notifications",
        keywords: ["taskbar", "badge", "flash", "overlay", "notify:taskbar:attention"],
        // The dot is drawn on the Windows app's taskbar button; a browser tab has no button of its own to badge.
        when: () => isWindows() && typeof getApi()?.systemNotifications?.state !== "function",
    }),
    quietHours: settingEntry({
        id: "notifications.quiet_hours",
        labelKey: "settings.notifications.quietHours.label",
        descriptionKey: "settings.notifications.quietHours.description",
        section: "notifications",
        groupKey: "settings.notifications.group.notifications",
        keywords: ["do not disturb", "night", "schedule", "sleep", "notify:quiethours"],
    }),
    osSummary: settingEntry({
        id: "notifications.os_summary",
        labelKey: "settings.notifications.osSummary.label",
        descriptionKey: "settings.notifications.osSummary.description",
        section: "notifications",
        keywords: ["summary", "subtext", "context", "task", "notify:os:summary"],
    }),
    osPreview: settingEntry({
        id: "notifications.os_preview",
        labelKey: "settings.notifications.osPreview.label",
        descriptionKey: "settings.notifications.osPreview.description",
        section: "notifications",
        groupKey: "settings.notifications.group.notifications",
        keywords: ["privacy", "preview", "lock screen", "notify:os:preview"],
    }),
    history: settingEntry({
        id: "notifications.history",
        labelKey: "settings.notifications.history.label",
        descriptionKey: "settings.notifications.history.description",
        section: "notifications",
        groupKey: "settings.notifications.group.history",
        keywords: ["history", "bell", "kept", "past notifications", "toasts", "notify:history"],
    }),
    notices: settingEntry({
        id: "notifications.notices",
        labelKey: "settings.notifications.notices.label",
        descriptionKey: "settings.notifications.notices.description",
        section: "notifications",
        groupKey: "settings.notifications.group.history",
        keywords: ["to review", "notices", "vault review", "expired", "checks", "notify:notices"],
    }),
    noticesToast: settingEntry({
        id: "notifications.notices_toast",
        labelKey: "settings.notifications.noticesToast.label",
        descriptionKey: "settings.notifications.noticesToast.description",
        section: "notifications",
        groupKey: "settings.notifications.group.history",
        keywords: ["things to look at", "start toast", "notify:notices:toast"],
    }),
    osTest: settingEntry({
        id: "notifications.os_test",
        labelKey: "settings.notifications.osTest.label",
        descriptionKey: () => keyForSystem(getPlatform(), "settings.notifications.osTest.description", { linux: "settings.notifications.osTest.description.linux" }),
        section: "notifications",
        groupKey: "settings.notifications.group.notifications",
        keywords: ["test toast", "try notification"],
    }),
} satisfies Record<string, SettingsIndexEntry>;
