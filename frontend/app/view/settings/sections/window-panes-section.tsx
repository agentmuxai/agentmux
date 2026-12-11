// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { TextInput } from "@/app/element/ui";
import { Show, type JSX } from "solid-js";

import { devModeOn } from "@/app/store/dev-mode";
import { settingsAtom } from "@/app/store/global";
import { settingEntry, type SettingsIndexEntry } from "../settings-model";
import { SectionHeader, set, SettingRow, ToggleControl } from "../settings-controls";
import { t } from "@/app/i18n/i18n";
import { WORKSPACE_TRANSFER_SETTINGS, WorkspaceTransferRows } from "./workspace-transfer";

// ── Search index — see appearance-section.tsx's header comment for the pattern. ──

export const WINDOW_SETTINGS = {
    showBlockIds: settingEntry({
        id: "window.show_block_ids",
        labelKey: "settings.window.showBlockIds.label",
        descriptionKey: "settings.window.showBlockIds.description",
        section: "window",
        devOnly: true,
        keywords: ["pane id", "block id", "debug pane", "blockheader:showblockids"],
    }),
    defaultNewBlock: settingEntry({
        id: "window.default_new_block",
        labelKey: "settings.window.defaultNewBlock.label",
        descriptionKey: "settings.window.defaultNewBlock.description",
        section: "window",
        keywords: ["new tab default", "new pane default", "default view", "app:defaultnewblock"],
    }),
    showPaneNumberOverlay: settingEntry({
        id: "window.pane_number_overlay",
        labelKey: "settings.window.showPaneNumberOverlay.label",
        descriptionKey: "settings.window.showPaneNumberOverlay.description",
        section: "window",
        keywords: ["pane jump", "pane numbers", "quick switch", "app:showoverlayblocknums"],
    }),
    mouseSideButtons: settingEntry({
        id: "window.mouse_side_buttons",
        labelKey: "settings.window.mouseSideButtons.label",
        descriptionKey: "settings.window.mouseSideButtons.description",
        section: "window",
        keywords: ["mouse", "side button", "back", "forward", "history", "mouse:sidebuttons"],
    }),
    showStatusBar: settingEntry({
        id: "window.show_status_bar",
        labelKey: "settings.window.showStatusBar.label",
        descriptionKey: "settings.window.showStatusBar.description",
        section: "window",
        keywords: ["hide status bar", "footer", "bottom bar", "statusbar", "window:showstatusbar"],
    }),
    confirmTabClose: settingEntry({
        id: "window.confirm_tab_close",
        labelKey: "settings.window.confirmTabClose.label",
        descriptionKey: "settings.window.confirmTabClose.description",
        section: "window",
        keywords: ["close tab prompt", "confirm close", "tab:confirmclose"],
    }),
    lightTabShow: settingEntry({
        id: "window.light_tab_show",
        labelKey: "settings.window.lightTabShow.label",
        descriptionKey: "settings.window.lightTabShow.description",
        section: "window",
        keywords: ["tab switch", "switch tabs", "slow tab", "faster tabs", "lag", "transcript", "window:lighttabshow"],
    }),
    confirmCloseWorking: settingEntry({
        id: "window.confirm_close_working",
        labelKey: "settings.window.confirmCloseWorking.label",
        descriptionKey: "settings.window.confirmCloseWorking.description",
        section: "window",
        keywords: ["close window prompt", "running agents", "quit warning", "window:confirmcloseworking"],
    }),
    ...WORKSPACE_TRANSFER_SETTINGS,
} satisfies Record<string, SettingsIndexEntry>;

/** The toggle for `window:lighttabshow`: on unless set to false. */
function LightTabShowRow(): JSX.Element {
    const s = () => settingsAtom() ?? ({} as any);
    return (
        <SettingRow
            settingKey="window:lighttabshow"
            id={WINDOW_SETTINGS.lightTabShow.id}
            label={WINDOW_SETTINGS.lightTabShow.label}
            description={WINDOW_SETTINGS.lightTabShow.description}
            control={
                <ToggleControl
                    checked={s()["window:lighttabshow"] !== false}
                    onChange={(v) => set("window:lighttabshow", v)}
                />
            }
        />
    );
}

/** The toggle for `window:confirmcloseworking`: on unless set to false. */
function ConfirmCloseWorkingRow(): JSX.Element {
    const s = () => settingsAtom() ?? ({} as any);
    return (
        <SettingRow
            settingKey="window:confirmcloseworking"
            id={WINDOW_SETTINGS.confirmCloseWorking.id}
            label={WINDOW_SETTINGS.confirmCloseWorking.label}
            description={WINDOW_SETTINGS.confirmCloseWorking.description}
            control={
                <ToggleControl
                    checked={s()["window:confirmcloseworking"] !== false}
                    onChange={(v) => set("window:confirmcloseworking", v)}
                />
            }
        />
    );
}

// ── Section: Window & Panes ───────────────────────────────────────────────────

export function WindowPanesSection(): JSX.Element {
    const s = () => settingsAtom() ?? ({} as any);

    return (
        <div class="settings-section-body">
            <Show when={devModeOn()}>
                <SettingRow
                    settingKey="blockheader:showblockids"
                    id={WINDOW_SETTINGS.showBlockIds.id}
                    label={WINDOW_SETTINGS.showBlockIds.label}
                    description={WINDOW_SETTINGS.showBlockIds.description}
                    control={
                        <ToggleControl
                            checked={!!(s()["blockheader:showblockids"] as boolean)}
                            onChange={(v) => set("blockheader:showblockids", v)}
                        />
                    }
                />
            </Show>
            <SettingRow
                settingKey="app:defaultnewblock"
                id={WINDOW_SETTINGS.defaultNewBlock.id}
                label={WINDOW_SETTINGS.defaultNewBlock.label}
                description={WINDOW_SETTINGS.defaultNewBlock.description}
                control={
                    <TextInput
                        class="setting-text"
                        type="text"
                        value={(s()["app:defaultnewblock"] as string) ?? ""}
                        placeholder="term"
                        onBlur={(e) => set("app:defaultnewblock", e.currentTarget.value || null)}
                    />
                }
            />
            <SettingRow
                settingKey="app:showoverlayblocknums"
                id={WINDOW_SETTINGS.showPaneNumberOverlay.id}
                label={WINDOW_SETTINGS.showPaneNumberOverlay.label}
                description={WINDOW_SETTINGS.showPaneNumberOverlay.description}
                control={
                    <ToggleControl
                        checked={(s()["app:showoverlayblocknums"] as boolean | undefined) ?? true}
                        onChange={(v) => set("app:showoverlayblocknums", v)}
                    />
                }
            />
            <SettingRow
                settingKey="mouse:sidebuttons"
                id={WINDOW_SETTINGS.mouseSideButtons.id}
                label={WINDOW_SETTINGS.mouseSideButtons.label}
                description={WINDOW_SETTINGS.mouseSideButtons.description}
                control={
                    <ToggleControl
                        checked={(s()["mouse:sidebuttons"] ?? true) as boolean}
                        onChange={(v) => set("mouse:sidebuttons", v)}
                    />
                }
            />
            <SettingRow
                settingKey="window:showstatusbar"
                id={WINDOW_SETTINGS.showStatusBar.id}
                label={WINDOW_SETTINGS.showStatusBar.label}
                description={WINDOW_SETTINGS.showStatusBar.description}
                control={
                    <ToggleControl
                        checked={s()["window:showstatusbar"] !== false}
                        onChange={(v) => set("window:showstatusbar", v)}
                    />
                }
            />
            <SettingRow
                settingKey="tab:confirmclose"
                id={WINDOW_SETTINGS.confirmTabClose.id}
                label={WINDOW_SETTINGS.confirmTabClose.label}
                description={WINDOW_SETTINGS.confirmTabClose.description}
                control={
                    <ToggleControl
                        checked={(s()["tab:confirmclose"] ?? false) as boolean}
                        onChange={(v) => set("tab:confirmclose", v)}
                    />
                }
            />
            <LightTabShowRow />
            <ConfirmCloseWorkingRow />
            <SectionHeader label={t("settings.window.group.workspaces")} />
            <WorkspaceTransferRows />
        </div>
    );
}
