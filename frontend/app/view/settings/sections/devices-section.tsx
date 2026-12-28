// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Paired devices: every device paired with this computer's viewer (the host
// popover's "Pair a mobile device"), when it paired and was last seen, whether it may
// send messages to agents as you (off until turned on here; agentmux-mobile's
// SPEC_SEND_FROM_THE_PHONE_2026_10_13 §4), and Revoke, which stops its token
// working and closes what it is watching. Another computer pairs the same way, as a computer, while "Allow computers
// paired by link to watch agents here" is on; its grant is Can drive (devices-section-parts.tsx). "Block every
// computer" refuses them all, and the computers ticked in the network panel. Below it,
// MuxBus sign-in (muxbus-sign-in.tsx) and Cloud presence (cloud-presence.tsx).
// agentmux-mobile's SPEC_AGENT_STATUS_AND_LIVE_PANE_FEED_2026_10_07 §4.1.

import { Show, type JSX } from "solid-js";

import { pairingAvailable } from "@/app/lan-pairing/lan-pairing-state";

import { DiskEncryptionNotice } from "@/app/element/disk-encryption-notice";
import { LanFirewallNotice } from "@/app/statusbar/LanFirewallNotice";
import { LanLocalNetworkNotice } from "@/app/statusbar/LanLocalNetworkNotice";
import { lanDiscoverabilityAtom, settingsAtom } from "@/app/store/global";
import { serverCapIs } from "@/app/store/server-caps";
import { Notice } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { settingEntry, type SettingsIndexEntry } from "../settings-model";
import { SectionHeader, set, SettingRow, ToggleControl } from "../settings-controls";
import { CLOUD_GATEWAY_SETTING, CloudGateway } from "./cloud-gateway";
import { CLOUD_PRESENCE_SETTING, CloudPresence } from "./cloud-presence";
import { createDevices } from "./devices-section-state";
import { PairedDevices } from "./devices-section-parts";
import { HIDDEN_AGENTS_SETTING, HiddenAgents } from "./hidden-agents";
import { JEKT_CARD_SETTING, JektInstallCard } from "./jekt-install-card";
import { MUXBUS_SIGN_IN_SETTING, MuxBusSignIn } from "./muxbus-sign-in";
import { PINNED_SENDERS_SETTING, PinnedSenders } from "./pinned-senders";
import { PAIRED_MACHINES_SETTING, PairedMachines } from "./paired-machines";
import { WatchedComputersList } from "./watched-computers";

export { ago } from "./devices-section-state";

// ── Search index — see appearance-section.tsx's header comment for the pattern. ──

export const DEVICES_SETTINGS = {
    thisComputer: settingEntry({
        id: "devices.this_computer",
        labelKey: "settings.devices.thisComputer.label",
        descriptionKey: "settings.devices.thisComputer.description",
        section: "devices",
        keywords: ["this computer", "disk encryption", "bitlocker", "filevault", "luks", "encrypted disk", "sign-ins"],
    }),
    pairedDevices: settingEntry({
        id: "devices.paired",
        labelKey: "settings.devices.pairedDevices.label",
        descriptionKey: "settings.devices.pairedDevices.description",
        section: "devices",
        keywords: ["mobile", "device", "tablet", "pair", "revoke", "viewer", "live feed", "qr code", "send", "message"],
    }),
    watchedComputers: settingEntry({
        id: "devices.watched_computers",
        labelKey: "settings.devices.watchedComputers.label",
        descriptionKey: "settings.devices.watchedComputers.description",
        section: "devices",
        keywords: ["computer", "remote", "remote pane", "watch", "forget", "unpair", "pair", "swarm"],
    }),
    allowComputers: settingEntry({
        id: "devices.allow_computers",
        labelKey: "settings.devices.allowComputers.label",
        descriptionKey: "settings.devices.allowComputers.description",
        section: "devices",
        groupKey: "settings.devices.group.pairedDevices",
        keywords: ["computer", "remote", "remote pane", "watch", "drive", "pair", "link", "viewer", "viewer:allowcomputers"],
    }),
    blockComputers: settingEntry({
        id: "devices.block_computers",
        labelKey: "settings.devices.blockComputers.label",
        descriptionKey: "settings.devices.blockComputers.description",
        section: "devices",
        groupKey: "settings.devices.group.pairedDevices",
        keywords: ["computer", "block", "stop", "watch", "drive", "viewer", "viewer:blockcomputers"],
    }),
    shareTerminals: settingEntry({
        id: "devices.share_terminals",
        labelKey: "settings.devices.shareTerminals.label",
        descriptionKey: "settings.devices.shareTerminals.description",
        section: "devices",
        groupKey: "settings.devices.group.pairedDevices",
        keywords: ["terminal", "shell", "mobile", "device", "share", "watch", "viewer", "viewer:shareterminals"],
    }),
    tokenlessJekts: settingEntry({
        id: "devices.tokenless_jekts",
        labelKey: "settings.devices.tokenlessJekts.label",
        descriptionKey: "settings.devices.tokenlessJekts.description",
        section: "devices",
        groupKey: "settings.devices.group.pairedDevices",
        keywords: ["jekt", "message", "token", "local program", "unproven", "agentmux jekt", "tmux", "command line", "jekt:tokenless_sends"],
    }),
    hiddenAgents: HIDDEN_AGENTS_SETTING,
    muxbus: MUXBUS_SIGN_IN_SETTING,
    cloudPresence: CLOUD_PRESENCE_SETTING,
    cloudGateway: CLOUD_GATEWAY_SETTING,
    pinnedSenders: PINNED_SENDERS_SETTING,
    jektCard: JEKT_CARD_SETTING,
    pairedMachines: PAIRED_MACHINES_SETTING,
    publishPresence: settingEntry({
        id: "devices.publish_presence",
        labelKey: "settings.devices.publishPresence.label",
        descriptionKey: "settings.devices.publishPresence.description",
        section: "devices",
        keywords: ["cloud", "presence", "publish", "offline", "mobile", "devices", "cloud:publishpresence"],
    }),
    shareSummaries: settingEntry({
        id: "devices.share_summaries",
        labelKey: "settings.devices.shareSummaries.label",
        descriptionKey: "settings.devices.shareSummaries.description",
        section: "devices",
        keywords: ["swarm", "summary", "share", "lan", "network", "channel", "status", "swarm:sharesummaries"],
    }),
    statusbarMuxbusCloud: settingEntry({
        id: "devices.statusbar_muxbus_cloud",
        labelKey: "settings.devices.statusbarMuxbusCloud.label",
        descriptionKey: "settings.devices.statusbarMuxbusCloud.description",
        section: "devices",
        keywords: ["muxbus", "cloud", "dot", "status bar", "statusbar", "hide", "sign in", "statusbar:showmuxbuscloud"],
    }),
} satisfies Record<string, SettingsIndexEntry>;

/** "Share what my agents are working on": off when turned off under today's name or the Fleet one.
 *  srv reads it the same way (`agent_line::sharing_on`). */
function sharesSummaries(settings: object | null | undefined): boolean {
    const held = (settings ?? {}) as Record<string, unknown>;
    return held["swarm:sharesummaries"] !== false && held["fleet:sharesummaries"] !== false;
}

/** The person's choice, under today's name. Turning it on also removes an "off" held under the Fleet
 *  name, which would otherwise keep the switch off. */
function setSharesSummaries(on: boolean): void {
    set("swarm:sharesummaries", on);
    const held = (settingsAtom() ?? {}) as Record<string, unknown>;
    if (on && held["fleet:sharesummaries"] === false) set("fleet:sharesummaries", null);
}

/** Paired machines, with its header, only where there is a host to pair through. */
function PairedMachinesBlock(): JSX.Element {
    return (
        <Show when={pairingAvailable()}>
            <SectionHeader label={DEVICES_SETTINGS.pairedMachines.label} />
            <PairedMachines />
        </Show>
    );
}

/** Whether a program on this machine may message an agent without a token. */
function TokenlessJektsRow(): JSX.Element {
    return (
        <SettingRow
            settingKey="jekt:tokenless_sends"
            id={DEVICES_SETTINGS.tokenlessJekts.id}
            label={DEVICES_SETTINGS.tokenlessJekts.label}
            description={DEVICES_SETTINGS.tokenlessJekts.description}
            control={
                <ToggleControl
                    checked={settingsAtom()?.["jekt:tokenless_sends"] !== false}
                    // On is the absent key, not true: on by default (the tmux tool's use is why it exists).
                    onChange={(v) => set("jekt:tokenless_sends", v ? null : false)}
                />
            }
        />
    );
}

/** Refuses every other computer, however it was let in, and keeps what was ticked and paired. */
function BlockComputersRow(): JSX.Element {
    return (
        <SettingRow
            settingKey="viewer:blockcomputers"
            id={DEVICES_SETTINGS.blockComputers.id}
            label={DEVICES_SETTINGS.blockComputers.label}
            description={DEVICES_SETTINGS.blockComputers.description}
            control={
                <ToggleControl
                    checked={!!settingsAtom()?.["viewer:blockcomputers"]}
                    // Off is the absent key, not false: off by default.
                    onChange={(v) => set("viewer:blockcomputers", v ? true : null)}
                />
            }
        />
    );
}

/** Whether the status bar shows AgentMux Cloud. */
function StatusbarCloudRow(): JSX.Element {
    return (
        <SettingRow
            settingKey="statusbar:showmuxbuscloud"
            id={DEVICES_SETTINGS.statusbarMuxbusCloud.id}
            label={DEVICES_SETTINGS.statusbarMuxbusCloud.label}
            description={DEVICES_SETTINGS.statusbarMuxbusCloud.description}
            control={
                <ToggleControl
                    checked={settingsAtom()?.["statusbar:showmuxbuscloud"] !== false}
                    onChange={(v) => set("statusbar:showmuxbuscloud", v)}
                />
            }
        />
    );
}

/** What this machine tells the cloud and the status bar, each on by default. */
function CloudToggles(): JSX.Element {
    return (
        <>
            <SettingRow
                settingKey="cloud:publishpresence"
                id={DEVICES_SETTINGS.publishPresence.id}
                label={DEVICES_SETTINGS.publishPresence.label}
                description={DEVICES_SETTINGS.publishPresence.description}
                control={
                    <ToggleControl
                        checked={settingsAtom()?.["cloud:publishpresence"] !== false}
                        onChange={(v) => set("cloud:publishpresence", v)}
                    />
                }
            />
            <SettingRow
                settingKey="swarm:sharesummaries"
                id={DEVICES_SETTINGS.shareSummaries.id}
                label={DEVICES_SETTINGS.shareSummaries.label}
                description={DEVICES_SETTINGS.shareSummaries.description}
                control={
                    <ToggleControl
                        checked={sharesSummaries(settingsAtom())}
                        onChange={setSharesSummaries}
                    />
                }
            />
            <StatusbarCloudRow />
        </>
    );
}

/** Every setting of a machine that phones and other computers can reach. */
function ReachableDevices(): JSX.Element {
    const s = createDevices();

    return (
        <div class="settings-section-body settings-section-body--single">
            <SettingRow
                id={DEVICES_SETTINGS.thisComputer.id}
                label={DEVICES_SETTINGS.thisComputer.label}
                description={DEVICES_SETTINGS.thisComputer.description}
                stacked
                control={<DiskEncryptionNotice />}
            />
            <SectionHeader label={DEVICES_SETTINGS.pairedDevices.label} />
            <LanFirewallNotice />
            <LanLocalNetworkNotice lanOn={!!settingsAtom()?.["network:lan_discovery"]} health={lanDiscoverabilityAtom()} />
            <PairedDevices
                s={s}
                id={DEVICES_SETTINGS.pairedDevices.id}
                description={DEVICES_SETTINGS.pairedDevices.description}
            />
            <SettingRow
                settingKey="viewer:allowcomputers"
                id={DEVICES_SETTINGS.allowComputers.id}
                label={DEVICES_SETTINGS.allowComputers.label}
                description={DEVICES_SETTINGS.allowComputers.description}
                control={
                    <ToggleControl
                        checked={!!settingsAtom()?.["viewer:allowcomputers"]}
                        // Off is the absent key, not false: off by default.
                        onChange={(v) => set("viewer:allowcomputers", v ? true : null)}
                    />
                }
            />
            <BlockComputersRow />
            <SectionHeader label={DEVICES_SETTINGS.watchedComputers.label} />
            <WatchedComputersList id={DEVICES_SETTINGS.watchedComputers.id} description={DEVICES_SETTINGS.watchedComputers.description} />
            <SettingRow
                settingKey="viewer:shareterminals"
                id={DEVICES_SETTINGS.shareTerminals.id}
                label={DEVICES_SETTINGS.shareTerminals.label}
                description={DEVICES_SETTINGS.shareTerminals.description}
                control={
                    <ToggleControl
                        checked={!!settingsAtom()?.["viewer:shareterminals"]}
                        // Off is the absent key, not false: off by default.
                        onChange={(v) => set("viewer:shareterminals", v ? true : null)}
                    />
                }
            />
            <TokenlessJektsRow />
            <SectionHeader label={DEVICES_SETTINGS.hiddenAgents.label} />
            <HiddenAgents />
            <SectionHeader label={DEVICES_SETTINGS.muxbus.label} />
            <MuxBusSignIn />
            <SectionHeader label={DEVICES_SETTINGS.cloudGateway.label} />
            <CloudGateway />
            <SectionHeader label={DEVICES_SETTINGS.cloudPresence.label} />
            <CloudPresence />
            <PairedMachinesBlock />
            <SectionHeader label={DEVICES_SETTINGS.pinnedSenders.label} />
            <PinnedSenders />
            <SectionHeader label={DEVICES_SETTINGS.jektCard.label} />
            <JektInstallCard />
            <CloudToggles />
        </div>
    );
}

/** A cloud workspace: nothing can connect to it, so it says that once and shows only the settings that do something there. */
function WorkspaceDevices(): JSX.Element {
    return (
        <div class="settings-section-body settings-section-body--single">
            <Notice tone="accent">{t("settings.devices.workspaceUnreachable")}</Notice>
            <TokenlessJektsRow />
            <SectionHeader label={DEVICES_SETTINGS.muxbus.label} />
            <MuxBusSignIn />
            <StatusbarCloudRow />
        </div>
    );
}

export function DevicesSection(): JSX.Element {
    return (
        <Show when={!serverCapIs("lan.discovery", "never")} fallback={<WorkspaceDevices />}>
            <ReachableDevices />
        </Show>
    );
}
