// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Paired devices, the views: the table of devices over a state from devices-section-state.ts. A phone's grant is
// Can send; another computer's is Can drive, turned on only after the confirm in its row says what it lets that
// computer do (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §5.1).

import { Button, ConfirmPanel, Switch } from "@/app/element/ui";
import { For, Show, type JSX } from "solid-js";

import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import type { ViewerDeviceInfo } from "@/app/store/rpc-api";
import { ago, isComputer, type DevicesState } from "./devices-section-state";

/** The name, and under it what the device is and whether its viewing is stopped for now. */
function DeviceName(props: { s: DevicesState; device: ViewerDeviceInfo }): JSX.Element {
    const { s, device } = props;
    return (
        <td class="setting-devices-name">
            {device.device_name}
            <span class="setting-devices-kind">
                {isComputer(device) ? t("settings.devices.kind.computer") : t("settings.devices.kind.phone")}
            </span>
            <Show when={device.viewing_stopped}>
                <span class="setting-devices-stopped">
                    {t("settings.devices.viewingStopped")}
                    <Button variant="link" onClick={() => s.allowViewing(device)}>
                        {t("settings.devices.allowViewing")}
                    </Button>
                </span>
            </Show>
        </td>
    );
}

/** Before a computer's Can drive is on: what it lets that computer do (the spec's §5.1 sentences, for every agent
 * here, since the grant is the device's, not one agent's). */
function DriveConfirm(props: { s: DevicesState; device: ViewerDeviceInfo }): JSX.Element {
    const name = { name: props.device.device_name };
    return (
        <tr class="setting-devices-confirm">
            <td colSpan={5}>
                <ConfirmPanel
                    title={t("settings.devices.driveConfirm.title", name)}
                    confirmLabel={t("settings.devices.driveConfirm.confirm")}
                    cancelLabel={t("settings.devices.driveConfirm.cancel")}
                    onConfirm={() => props.s.confirmDrive(props.device)}
                    onCancel={props.s.cancelDrive}
                >
                    {t("settings.devices.driveConfirm.body", name)}
                </ConfirmPanel>
            </td>
        </tr>
    );
}

function DeviceRow(props: { s: DevicesState; device: ViewerDeviceInfo }): JSX.Element {
    const { s, device } = props;
    const computer = isComputer(device);
    return (
        <>
            <tr>
                <DeviceName s={s} device={device} />
                <td data-label={t("settings.devices.watched.paired")}>{ago(device.created_ms, s.now())}</td>
                <td data-label={t("settingsDevices.lastSeen")}>{device.last_seen_ms > 0 ? ago(device.last_seen_ms, s.now()) : t("settingsDevices.never")}</td>
                <td data-label={computer ? t("settings.devices.canDrive") : t("settingsDevices.canSend")}>
                    <Show
                        when={device.has_key}
                        fallback={
                            <span
                                class="setting-devices-muted"
                                {...tip(t("settingsDevices.pairAgainTip"))}
                            >
                                {t("settingsDevices.pairAgain")}
                            </span>
                        }
                    >
                        <Switch
                            checked={device.can_send || s.confirmingDrive() === device.device_id}
                            disabled={s.granting() === device.device_id}
                            ariaLabel={
                                computer
                                    ? t("settings.devices.canDriveAria", { name: device.device_name })
                                    : t("settingsDevices.canSendAria", { name: device.device_name })
                            }
                            onChange={(v) => s.askCanSend(device, v)}
                        />
                        <Show when={computer}>
                            <span class="setting-devices-drive-label">{t("settings.devices.canDrive")}</span>
                        </Show>
                    </Show>
                </td>
                <td>
                    <Button
                        tone="danger"
                        disabled={s.revoking() === device.device_id}
                        onClick={() => s.revoke(device)}
                    >
                        {s.revoking() === device.device_id ? t("settingsDevices.revoking") : t("settingsDevices.revoke")}
                    </Button>
                </td>
            </tr>
            <Show when={s.confirmingDrive() === device.device_id}>
                <DriveConfirm s={s} device={device} />
            </Show>
        </>
    );
}

function DevicesTable(props: { s: DevicesState; list: () => ViewerDeviceInfo[] }): JSX.Element {
    return (
        <Show
            when={props.list().length > 0}
            fallback={
                <div class="setting-devices-empty">{t("settingsDevices.empty")}</div>
            }
        >
            <table class="setting-devices">
                <thead>
                    <tr>
                        <th>{t("settings.devices.watched.name")}</th>
                        <th>{t("settings.devices.watched.paired")}</th>
                        <th>{t("settingsDevices.lastSeen")}</th>
                        <th>{t("settingsDevices.canSend")}</th>
                        <th />
                    </tr>
                </thead>
                <tbody>
                    <For each={props.list()}>{(device) => <DeviceRow s={props.s} device={device} />}</For>
                </tbody>
            </table>
        </Show>
    );
}

/** The Paired devices row: its description, what went wrong, and the table of devices (or that they are loading). */
export function PairedDevices(props: { s: DevicesState; description: string; id: string }): JSX.Element {
    const s = props.s;
    return (
        <div id={`setting-${props.id}`} class="setting-row">
            <div class="setting-devices-description">{props.description}</div>
            <Show when={s.error()}>
                <div class="settings-config-error" role="alert">
                    {s.error()}
                </div>
            </Show>
            <Show when={s.devices()} fallback={<div class="setting-devices-empty">{t("settings.devices.watched.loading")}</div>}>
                {(list) => <DevicesTable s={s} list={list} />}
            </Show>
        </div>
    );
}
