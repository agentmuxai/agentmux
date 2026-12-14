// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The host popover panel's state (HostPopover.tsx): opening the data folder and the error it can leave, the
 * file manager's name on this platform, and how the MuxBus Cloud session reads.
 */

import { getApi, setLanDiscoveryErrorAtom, type LanDiscoverability, type LanFirewall } from "@/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { createSignal, type Accessor } from "solid-js";
import { revealInFileManagerLabel } from "@/app/util/file-manager-label";
import { type PopoverAnchor } from "@/app/element/anchored-popover";
import { type MuxBusController } from "@/app/view/accounts/AgentMuxConnectPanel";
import { isMuxBusSessionOk, muxbusNeedsSignInAgain } from "@/app/view/accounts/muxbus-session";
import type { LanInstance } from "@/types/rpc/LanInstance";
import type { PairingState } from "@/app/lan-pairing/lan-pairing-state";

export type HostInfo = {
    hostname: string;
    os: string;
    localIp: string;
    version: string;
    dataDir: string;
    pid: number;
    ports: {
        ipc: string;
        web: string;
        ws: string;
        devtools: string;
    };
};

export interface HostPopoverPanelProps {
    /** The status bar trigger. */
    anchor: PopoverAnchor;
    onClose: () => void;
    hostname: string;
    hostInfo: Accessor<HostInfo | null>;
    lanInstances: Accessor<LanInstance[]>;
    lanCount: Accessor<number>;
    lanDiscoveryEnabled: Accessor<boolean>;
    lanDiscoveryError: Accessor<string | null>;
    lanDiscoverability: Accessor<LanDiscoverability | null>;
    lanFirewall: Accessor<LanFirewall | null>;
    onLanToggle: (enabled: boolean) => void;
    /** `cloud:publishpresence`: whether this computer's presence goes to the person's other devices. Absent means on. */
    publishPresence?: Accessor<boolean>;
    /** The switch's change. Absent: the panel shows no such switch. */
    onPublishToggle?: (enabled: boolean) => void;
    muxbus: MuxBusController;
    /** The pairing list the pill reads; absent where this window cannot pair, and then the panel shows no pairing. */
    pairing?: PairingState;
    /** `statusbar:showmuxbuscloud`: false hides the MuxBus Cloud block. Absent means shown. */
    showMuxbusCloud?: Accessor<boolean>;
}

/** The host popover panel's state: everything its markup reads beyond its props, and what its controls do. */
export function createHostPanel(props: HostPopoverPanelProps) {
    setPublishError(null);
    // Data-path link → OS file manager. Errors surface inline (a headless
    // Linux box with no handler would otherwise look like a dead link).
    const fileManagerLabel = () => revealInFileManagerLabel("folder");
    const [openDirError, setOpenDirError] = createSignal<string | null>(null);
    const openDataDir = async () => {
        setOpenDirError(null);
        try {
            await getApi().openDataDirInFileManager();
        } catch (e) {
            setOpenDirError(`Couldn't open folder: ${e}`);
        }
    };

    const muxbus = props.muxbus;
    const showMuxbusCloud = () => props.showMuxbusCloud?.() ?? true;
    const muxbusOk = () => isMuxBusSessionOk(muxbus.status());
    const signInAgain = () => muxbusNeedsSignInAgain(muxbus.status());
    return { fileManagerLabel, openDirError, openDataDir, muxbus, showMuxbusCloud, muxbusOk, signInAgain };
}

/** What the host popover panel's markup reads beyond its props. */
export type HostPanelState = ReturnType<typeof createHostPanel>;

/** Why the last change of the publish switch failed; the LAN switch's failures go to the LAN error row. */
export const [publishError, setPublishError] = createSignal<string | null>(null);

/**
 * Sets one of the panel's two network switches. The backend's setconfig handler applies `network:lan_discovery` live
 * (it starts or stops the mDNS daemon, no restart; on Windows the first enable can raise the firewall prompt, and a
 * Block comes back as a `laninstances:error` event the panel shows). A failure shows under its own switch: the LAN
 * one in the LAN error row (which only the LAN switch clears), the publish one under itself.
 * Spec: docs/specs/lan-discovery-toggle.md
 */
export async function setNetworkSetting(key: "network:lan_discovery" | "cloud:publishpresence", enabled: boolean): Promise<void> {
    const setError = key === "network:lan_discovery" ? setLanDiscoveryErrorAtom : setPublishError;
    // Optimistic clear of any prior error; the backend resends the LAN one if it still can't start.
    setError(null);
    try {
        await RpcApi.SetConfigCommand(TabRpcClient, { [key]: enabled } as any);
    } catch (e) {
        setError(`Failed to update setting: ${e}`);
    }
}
