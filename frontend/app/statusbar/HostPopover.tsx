// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import {
    getApi,
    getHostName,
    lanDiscoverabilityAtom,
    lanFirewallAtom,
    lanInstancesAtom,
    lanDiscoveryErrorAtom,
    settingsAtom,
} from "@/store/global";
import { createEffect, createSignal, onCleanup, Show, untrack, type JSX } from "solid-js";
import { onHostPopoverRequest } from "./host-popover-request";
import { currentLanIndicator } from "./lan-indicator-current";
import { AnchoredPopover } from "@/app/element/anchored-popover";
import { useMuxBusStatus } from "@/app/view/accounts/AgentMuxConnectPanel";
import { LanDiamond, MuxBusDot } from "./ConnectIndicators";
import { PairChooser } from "./PairChooser";
import { PairingBadge, PairingRows, usePillPairing } from "./host-popover-pairing";
import { sameMachine } from "./same-machine";
import { StatusChip } from "./StatusChip";
import { HostFacts, HostIdentity, LanRows, MuxBusCloud, PortRows, ProcessRows } from "./host-popover-parts";
import { NetworkSettingsLink, PublishPresenceRow, ThisComputerRows } from "./host-popover-network";
import { AwayRows } from "./host-popover-away";
import { serverCapIs } from "@/app/store/server-caps";
import { createHostPanel, setNetworkSetting, type HostInfo, type HostPopoverPanelProps } from "./host-popover-state";
import { t as tr } from "@/app/i18n/i18n";

export { sameMachine };

/**
 * The actual popover content, split out from `HostPopover` so it mounts
 * (and unmounts) only while open: AnchoredPopover's positioning, dismiss
 * and airspace cut run for the panel's own lifetime, not the always-mounted
 * trigger's. Spec: SPEC_STATUS_BAR_POPOVER_AIRSPACE_CLIP_2026_08_17.md
 */
const HostPopoverPanel = (props: HostPopoverPanelProps): JSX.Element => {
    const t = createHostPanel(props);

    // Opens upward, right-aligned to the hostname chip. Positioning, chrome zoom, dismiss
    // and the airspace cut are AnchoredPopover's.
    const POPOVER_WIDTH = 320;

    return (
        <AnchoredPopover
            anchor={props.anchor}
            placement="top-end"
            onDismiss={props.onClose}
            class="status-bar-popover host-popover"
            fitHeight
            role="dialog"
            aria-label={tr("hostInfo.aria")}
            style={{ width: `${POPOVER_WIDTH}px` }}
        >
            <HostIdentity p={props} />
            <Show when={props.hostInfo()}>
                <HostFacts p={props} />
                <ProcessRows p={props} t={t} />
            </Show>

            {/* The network block does not wait for the host's own facts: on the Headless page in a browser they
                never come, and the LAN switch is the one thing that page needs here. */}
            <div class="status-bar-popover-divider" />
            <ThisComputerRows p={props} />
            <Show when={!serverCapIs("lan.discovery", "never")}>
                <LanRows p={props} />
                <PairingRows p={props} />
            </Show>

            {/* Pairing: a computer running AgentMux (six-digit code) or a mobile device with the app (a QR code with a
                one-time code and the certificate's fingerprint, never the instance key: agentmux-mobile's
                SPEC_AGENT_STATUS_AND_LIVE_PANE_FEED_2026_10_07 §13.2). Two choices, so one is not taken for the other. */}
            <PairChooser
                pairing={serverCapIs("lan.discovery", "never") ? undefined : props.pairing}
                lanInstances={props.lanInstances}
                canPairMobile={() => !!props.hostInfo()}
                lanDiscoveryEnabled={props.lanDiscoveryEnabled}
            />

            <Show when={!serverCapIs("relay.connect", "no")}>
                <PublishPresenceRow p={props} />
            </Show>
            <AwayRows />
            <MuxBusCloud p={props} t={t} />
            <NetworkSettingsLink p={props} />

            <Show when={props.hostInfo()}>
                <div class="status-bar-popover-divider" />
                <PortRows p={props} />
            </Show>
        </AnchoredPopover>
    );
};

HostPopoverPanel.displayName = "HostPopoverPanel";

/** Whether the pill is shown: it has a host name to show. A request to open the panel is ignored while it is not. */
const hostKnown = (): boolean => !!getHostName() && getHostName() !== "unknown";

const HostPopover = (): JSX.Element => {
    const [popoverOpen, setPopoverOpen] = createSignal(false);
    const [hostInfo, setHostInfo] = createSignal<HostInfo | null>(null);
    let triggerRef: HTMLButtonElement | undefined;
    const muxbus = useMuxBusStatus();
    // Read here, not in the panel: a pairing request that arrives while the panel is closed shows on the pill.
    const { state: pairing, waiting: pairingWaiting } = usePillPairing(hostKnown, () => { if (!popoverOpen()) void handleClick(); });

    // `statusbar:showmuxbuscloud`: only an explicit false hides MuxBus Cloud (the
    // dot and the popover's sign-in block). LAN is separate and never hidden.
    // SPEC_STATUSBAR_HIDE_MUXBUS_SETTING_2026_10_08.md.
    const showMuxbusCloud = () => settingsAtom()?.["statusbar:showmuxbuscloud"] !== false;

    // Keep the trigger's muxbus dot current without requiring the popover
    // to ever be opened — a dead session must be visible at a glance (the
    // popover-only Sign in state let the 0.55.8 rollout sit with WAN jekt
    // delivery silently dead for hours). Not polled while the user has hidden
    // MuxBus Cloud; turning it back on refreshes straight away.
    createEffect(() => {
        if (!showMuxbusCloud()) return;
        // untrack: refresh() reads its own signals, which must not re-run this.
        untrack(() => void muxbus.refresh());
        const timer = window.setInterval(() => void muxbus.refresh(), 60_000);
        onCleanup(() => window.clearInterval(timer));
    });


    const lanInstances = lanInstancesAtom;
    const lanCount = () => lanInstances().length;
    const lanDiscoveryEnabled = () => !!settingsAtom()?.["network:lan_discovery"];
    const lanDiscoveryError = lanDiscoveryErrorAtom;
    const lanIndicator = () => currentLanIndicator(lanDiscoveryEnabled(), lanCount(), lanDiscoveryError());

    // `cloud:publishpresence` (default on): whether this computer's presence reaches the person's other devices.
    const publishPresence = () => settingsAtom()?.["cloud:publishpresence"] !== false;

    const handleClick = async () => {
        if (popoverOpen()) {
            setPopoverOpen(false);
            return;
        }
        try {
            const info = (await getApi().getHostInfo()) as unknown as HostInfo;
            // The chip names srv's machine. The host's own details (its OS, IP,
            // PID, data folder) describe that machine only when the host runs
            // on it; for a host elsewhere they'd silently describe another one.
            setHostInfo(sameMachine(info?.hostname, getHostName()) ? info : null);
        } catch {
            // Fallback for a host build without get_host_info
            setHostInfo(null);
        }
        if (showMuxbusCloud()) void muxbus.refresh();
        setPopoverOpen(true);
    };
    onHostPopoverRequest(() => { if (hostKnown() && !popoverOpen()) void handleClick(); });

    return (
        <Show when={hostKnown()}>
            <StatusChip
                ref={(el) => { triggerRef = el; }}
                data-tip={tr("hostInfo.tip")}
                aria-label={tr("hostInfo.aria")}
                aria-haspopup="dialog"
                aria-expanded={popoverOpen()}
                onClick={handleClick}
            >
                <span class="status-hostname sb" data-field="host">
                    <span class="sb-l">{getHostName()}</span>
                </span>
                {/* Always one of several states (ConnectIndicators.tsx). */}
                <LanDiamond indicator={lanIndicator()} />
                <PairingBadge count={pairingWaiting} />
                <Show when={showMuxbusCloud() && muxbus.isConfigured() && muxbus.status() !== null}>
                    <MuxBusDot muxbus={muxbus} />
                </Show>
            </StatusChip>
            <Show when={popoverOpen()}>
                <HostPopoverPanel
                    anchor={triggerRef}
                    onClose={() => setPopoverOpen(false)}
                    hostname={getHostName()}
                    hostInfo={hostInfo}
                    lanInstances={lanInstances}
                    lanCount={lanCount}
                    lanDiscoveryEnabled={lanDiscoveryEnabled}
                    lanDiscoveryError={lanDiscoveryError}
                    lanDiscoverability={lanDiscoverabilityAtom}
                    lanFirewall={lanFirewallAtom}
                    onLanToggle={(enabled) => void setNetworkSetting("network:lan_discovery", enabled)}
                    publishPresence={publishPresence}
                    onPublishToggle={(enabled) => void setNetworkSetting("cloud:publishpresence", enabled)}
                    muxbus={muxbus}
                    pairing={pairing}
                    showMuxbusCloud={showMuxbusCloud}
                />
            </Show>
        </Show>
    );
};

HostPopover.displayName = "HostPopover";

export { HostPopover, HostPopoverPanel };
