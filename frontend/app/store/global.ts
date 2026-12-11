// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Global app state — migrated from Jotai atoms to SolidJS signals.

import { t } from "@/app/i18n/i18n";
import { placeMessage } from "@/app/deeplinks/place-markup";
import { hostHas } from "@/util/host-caps";
import { loadWindowSystem } from "@/app/host/window-system";
import { loadWindowButtonLayout } from "@/app/window/window-button-layout";
import { initMotion, setAnimationSettings } from "@/app/motion/motion";
import { initTitleTooltips } from "@/app/element/title-tooltip";
import { WpsEvent } from "@/app/store/mps-events";
import { setPlatform } from "@/util/platformutil";
import { createEffect, createRoot, createSignal } from "solid-js";
import { getApi } from "@/util/app-api";
import {
    backendDeathInfoAtom,
    backendStatusAtom,
    initBackendStatusListeners,
    setBackendStatusAtom,
} from "./backendStatus";
import { applyFullConfig, fullConfigAtom, hasCustomAIPresetsAtom, setFullConfigAtom, settingsAtom } from "./config-signals";
import { allConnStatus } from "./conn-status";
import { flashErrors, notificationPopoverMode, notifications, pushNotification } from "./flash-notifications";
import * as MOS from "./mos";
import { getFileSubject, onMuxEvent } from "./mps";
import { enqueueMuxUpdate } from "./mos-update-queue";
import { acceptMuxbusDelivery, MUXBUS_STATUS_EVENT } from "./muxbus-delivery";
import {
    activeTabId,
    client,
    clientId,
    muxWindow,
    setClientId,
    setStaticTabId,
    setWindowId,
    staticTabId,
    tabAtom,
    uiContext,
    workspace,
} from "./window-identity";
import { reconnectWS } from "./ws";
import type { MuxObjUpdate } from "@/types/rpc/MuxObjUpdate";
import type { LanInstance } from "@/types/rpc/LanInstance";
import type { LanDiscoverability } from "@/types/rpc/LanDiscoverability";
import type { LanFirewall } from "@/types/rpc/LanFirewall";

// ---------------------------------------------------------------------------
// Global signals (replace Jotai atoms)
// ---------------------------------------------------------------------------

// Window identity — moved to window-identity.ts (see below for re-export);
// imported above for use in the `atoms` back-compat object and initGlobalSignals.

export { fullConfigAtom, setFullConfigAtom, settingsAtom };

const [isFullScreen, setIsFullScreen] = createSignal(false);
export { isFullScreen };
export const [controlShiftDelayAtom, setControlShiftDelayAtom] = createSignal(false);
export const [updaterStatusAtom, setUpdaterStatusAtom] = createSignal<UpdaterStatus>("up-to-date");
export const [updaterVersionAtom, setUpdaterVersionAtom] = createSignal<string | null>(null);

/** Read the updater's state from the host. A host without an updater leaves
 *  the status at "up-to-date", so every update row and badge stays hidden. */
export function syncUpdaterStatus(): void {
    if (!hostHas("updater")) return;
    setUpdaterStatusAtom(getApi().getUpdaterStatus());
    setUpdaterVersionAtom(getApi().getUpdaterVersion());
}

// Which renderer the most recently-mounted terminal actually loaded: "webgl"
// (GPU-accelerated, xterm WebglAddon) or "dom" (software fallback when WebGL is
// unavailable). Set by TermWrap.loadRendererAddon; read by the status-bar GPU
// indicator. null until the first terminal mounts.
export const [termRendererAtom, setTermRendererAtom] = createSignal<"webgl" | "dom" | null>(null);

export { backendDeathInfoAtom, backendStatusAtom, setBackendStatusAtom };

const [typeAheadModalAtom] = createSignal<Record<string, unknown>>({});
export const [modalOpen, setModalOpen] = createSignal(false);

const [reinitVersion, setReinitVersion] = createSignal(0);
export { setReinitVersion };
export const [isTermMultiInput, setIsTermMultiInput] = createSignal(false);

export const [, setWindowInstanceNumAtom] = createSignal(0);
export const [windowCountAtom, setWindowCountAtom] = createSignal(1);
const [lanInstancesAtom, setLanInstancesAtom] = createSignal<LanInstance[]>([]);
export { lanInstancesAtom };
// Last error message from the LAN discovery daemon (e.g. firewall block).
// Cleared on successful enable. See docs/specs/lan-discovery-toggle.md.
export const [lanDiscoveryErrorAtom, setLanDiscoveryErrorAtom] = createSignal<string | null>(null);
// Whether other machines can actually find THIS one. A host can see peers and
// still be invisible to them (its mDNS service never announced on an IPv4
// interface: Area54, 2026-10-01), so this is separate from the peer list and
// from the start-up error above. `null` means "no news / fine". Set by the
// `laninstances:health` event; see docs/specs/SPEC_LAN_FIREWALL_SETUP_2026_10_01.md 4.7.
export type { LanDiscoverability };
export const [lanDiscoverabilityAtom, setLanDiscoverabilityAtom] = createSignal<LanDiscoverability | null>(null);
// What the OS firewall would do to LAN peers trying to reach this machine
// (Windows only for now; elsewhere srv sends nothing and this stays `null`).
// Set by `laninstances:firewall`. See SPEC_LAN_FIREWALL_SETUP_2026_10_01.md 4.3.
export type { LanFirewall };
export type LanFirewallStatus = LanFirewall["status"];
export const [lanFirewallAtom, setLanFirewallAtom] = createSignal<LanFirewall | null>(null);
// The device that paired most recently while this window was open, from srv's
// `viewer:paired` (crates/srv/src/server/http_viewer.rs). The host popover's
// pairing QR closes when it changes.
export interface ViewerPaired {
    deviceId: string;
    deviceName: string;
}
export const [viewerPairedAtom, setViewerPairedAtom] = createSignal<ViewerPaired | null>(null);

// List of all open AgentMux window labels in this process. Updated by
// app-init's window-instances-changed listener whenever a window opens
// or closes. Consumed by the version-click instance panel.
// See SPEC_VERSION_INSTANCE_PANEL_2026_04_25.md.
export const [, setOpenWindowLabelsAtom] = createSignal<string[]>([]);

// Same list, but each entry carries the backend window id alongside the
// host label so the InstancePanel can resolve per-window Window records
// (display name in meta, workspace name fallback) without an extra RPC.
// `windowId` may be null for windows whose `registerBackendWindow`
// round-trip hasn't fired yet (typical during the first ~100ms of a
// new window). See SPEC_WINDOW_RENAME_2026_04_27.md.
export type WindowEntry = { label: string; windowId: string | null };
export const [openWindowEntriesAtom, setOpenWindowEntriesAtom] = createSignal<WindowEntry[]>([]);

// Open floating panes in this process. Floating panes are process-scoped
// (shared across all windows) so they live in a separate atom from the
// per-window `openWindowEntriesAtom`. Updated by the launcher event reducer
// and seeded from `listWindowInstances()` at boot.
// See docs/specs/SPEC_INSTANCE_PANEL_FLOATING_PANES_SECTION_2026_06_24.md.
export type FloatingPaneEntry = { label: string; windowId: string | null };
export const [openFloatingPaneEntriesAtom, setOpenFloatingPaneEntriesAtom] = createSignal<FloatingPaneEntry[]>([]);

// ---------------------------------------------------------------------------
// GlobalAtomsType-compatible export (used in mos.ts callBackendService)
// ---------------------------------------------------------------------------

export const atoms = {
    clientId: clientId,
    uiContext: uiContext,
    client: client,
    muxWindow: muxWindow,
    workspace: workspace,
    fullConfigAtom: fullConfigAtom,
    settingsAtom: settingsAtom,
    hasCustomAIPresetsAtom: hasCustomAIPresetsAtom,
    tabAtom: tabAtom,
    staticTabId: staticTabId,
    activeTabId: activeTabId,
    isFullScreen: isFullScreen,
    controlShiftDelayAtom: controlShiftDelayAtom,
    updaterStatusAtom: updaterStatusAtom,
    updaterVersionAtom: updaterVersionAtom,
    typeAheadModalAtom: typeAheadModalAtom,
    modalOpen: modalOpen,
    allConnStatus: allConnStatus,
    flashErrors: flashErrors,
    notifications: notifications,
    notificationPopoverMode: notificationPopoverMode,
    reinitVersion: reinitVersion,
    isTermMultiInput: isTermMultiInput,
    backendStatusAtom: backendStatusAtom,
    lanInstancesAtom: lanInstancesAtom,
};

// ---------------------------------------------------------------------------
// globalPrimaryTabStartup
// ---------------------------------------------------------------------------

let globalPrimaryTabStartup = false;

// ---------------------------------------------------------------------------
// Init
// ---------------------------------------------------------------------------

type GlobalInitOptions = {
    tabId: string;
    platform: NodeJS.Platform;
    windowId: string;
    clientId: string;
    primaryTabStartup?: boolean;
};

export function initGlobal(initOpts: GlobalInitOptions) {
    globalPrimaryTabStartup = initOpts.primaryTabStartup ?? false;
    setPlatform(initOpts.platform);
    // Native Wayland vs X11 decides how floaters move and how drags look
    // (window-system.ts); only Linux has the choice.
    if (initOpts.platform === "linux") {
        void loadWindowSystem();
        void loadWindowButtonLayout();
    }
    // Add platform CSS class to body for platform-specific styling
    document.body.classList.add(`platform-${initOpts.platform}`);
    initGlobalSignals(initOpts);
}

function initGlobalSignals(initOpts: GlobalInitOptions) {
    setWindowId(initOpts.windowId);
    setClientId(initOpts.clientId);
    setStaticTabId(initOpts.tabId);

    try {
        getApi().onFullScreenChange((isFS) => setIsFullScreen(isFS));
    } catch (_) {}

    try {
        syncUpdaterStatus();
        if (hostHas("updater")) {
            getApi().onUpdaterStatusChange((status) => {
                setUpdaterStatusAtom(status);
                setUpdaterVersionAtom(getApi().getUpdaterVersion());
            });
        }
    } catch (_) {}

    // This window's motion: the OS tier and the Animations setting, on <html> and for shouldReduceMotion
    // (motion/motion.ts). The setting follows the config, so a change applies in every window at once.
    if (globalThis.window != null) {
        initMotion();
        createRoot(() => createEffect(() => setAnimationSettings(settingsAtom())));
    }

    // Native `title=` labels show the shared near-instant tooltip (element/title-tooltip.ts).
    if (globalThis.document != null) initTitleTooltips();

    try {
        initBackendStatusListeners(getApi(), reconnectWS);
    } catch (_) {}

    // Expose atoms on window for mos.ts callBackendService
    window.globalAtoms = atoms;
}

export function initGlobalEventSubs(initOpts: AgentMuxInitOpts) {
    // Applied at the next frame with the other updates pending then (mos-update-queue.ts), not one by one in this task.
    onMuxEvent(WpsEvent.MuxObjUpdate, (update) => enqueueMuxUpdate(update));
    onMuxEvent(WpsEvent.BlockFile, (fileData) => {
        const fileSubject = getFileSubject(fileData.zoneid, fileData.filename);
        if (fileSubject != null) fileSubject.next(fileData);
    });
    // The whole config arrives each time; only the parts that differ are published (config-signals.ts).
    onMuxEvent(WpsEvent.Config, (update) => applyFullConfig(update.fullconfig));
    // Server-initiated floating pane (e.g. OpenEditor(floating:true)).
    // srv creates the block + tears it into a fresh floating workspace,
    // then broadcasts this directive scoped to the source window — srv
    // can't open OS windows, so the window's frontend calls the host
    // `open_floating_pane_window` command (same as a drag tear-off).
    // See docs/specs/SPEC_OPENEDITOR_FLOATING_AND_COLLAPSED_TREE_2026_06_16.md.
    onMuxEvent(
        WpsEvent.OpenFloatingPane,
        (data) => {
            void (async () => {
                try {
                    // Placement, the host call and the answer to srv: open-floating-pane.ts. Imported
                    // here, not at the top: it reaches srv through the RPC client, which imports this module.
                    const { handleOpenFloatingPaneEvent } = await import("@/app/store/open-floating-pane-live");
                    await handleOpenFloatingPaneEvent(data);
                } catch (e) {
                    console.error("[openfloatingpane] failed to open floating window", e);
                }
            })();
        },
        initOpts.windowId
    );
    // An agent's resize, move or place of a floating pane it opened, or `Pane layout`'s question where the
    // window is: sent to the floating window itself, which sets its own rect and answers srv.
    onMuxEvent(
        WpsEvent.PlaceFloatingPane,
        (data) => {
            void (async () => {
                try {
                    const { handlePlaceFloatingPaneEvent } = await import("@/app/store/open-floating-pane-live");
                    await handlePlaceFloatingPaneEvent(data);
                } catch (e) {
                    console.error("[placefloatingpane] failed to place floating window", e);
                }
            })();
        },
        initOpts.windowId
    );
    // `Pane layout`'s question how big this window draws some of its panes.
    onMuxEvent(
        WpsEvent.MeasurePanes,
        (data) => {
            void import("@/app/store/open-floating-pane-live")
                .then(({ handleMeasurePanesEvent }) => handleMeasurePanesEvent(data))
                .catch((e) => console.error("[measurepanes] failed to measure panes", e));
        },
        initOpts.windowId
    );
    onMuxEvent(WpsEvent.MuxObjBatchedUpdates, (updates) => {
        // All updates from one atomic backend transition, applied in
        // one batch() flush (updateMuxObjects) so the UI can't paint
        // a half-applied state — e.g. CloseTab's tab delete blanking
        // the still-mounted tab before the workspace update unmounts
        // it. See SPEC_TAB_CLOSE_BUTTON_SELECT_FLASH_2026_08_25.md §7.
        MOS.updateMuxObjects(updates);
    });
    // Cloud delivery's state changed (srv `muxbus::delivery_status`).
    onMuxEvent(MUXBUS_STATUS_EVENT, (status) => acceptMuxbusDelivery(status));
    onMuxEvent(WpsEvent.ViewerPaired, (d) => {
        const deviceName = String(d.device_name || t("devices.paired.unnamed"));
        setViewerPairedAtom({ deviceId: d.device_id, deviceName });
        pushNotification({
            icon: "fa-mobile-screen",
            title: t("devices.paired.title"),
            ...placeMessage("devices.paired.toast", { device: deviceName }),
            timestamp: new Date().toISOString(),
            type: "info",
            expiration: Date.now() + 8000,
        });
    });
    onMuxEvent(WpsEvent.LanInstances, (instances) => {
        setLanInstancesAtom(instances);
        // A successful broadcast clears any prior error state.
        setLanDiscoveryErrorAtom(null);
    });
    onMuxEvent(WpsEvent.LanInstancesError, ({ error }) => setLanDiscoveryErrorAtom(error));
    onMuxEvent(WpsEvent.LanInstancesFirewall, (firewall) => setLanFirewallAtom(firewall));
    onMuxEvent(WpsEvent.LanInstancesHealth, (health) => setLanDiscoverabilityAtom(health));
}

// Block / tab atom caches — moved to block-atom-cache.ts; re-exported below for
// backward-compat (97 files import from this module).
export {
    getBlockMetaKeyAtom,
    getOverrideConfigAtom,
    getSettingsKeyAtom,
    getSettingsPrefixAtom,
    useBlockAtom,
} from "./block-atom-cache";

// Window identity — moved to window-identity.ts; re-exported below for
// backward-compat (97 files import from this module). Also imported above
// (see top of file) for use in the `atoms` object and initGlobalSignals.
export { staticTabId, workspace };

// AgentMux file fetching — moved to mux-file.ts; re-exported below for
// backward-compat (97 files import from this module).
export { fetchMuxFile } from "./mux-file";

// Connection status — moved to conn-status.ts; re-exported below for
// backward-compat (97 files import from this module). Also imported above
// (see top of file) for use in the `atoms` object.
export { getConnStatusAtom, loadConnStatus, subscribeToConnEvents } from "./conn-status";

// Flash errors / notifications — moved to flash-notifications.ts;
// re-exported below for backward-compat (97 files import from this module).
// Also imported above (see top of file) for use in the `atoms` object.
export {
    flashErrors,
    pushFlashError,
    pushNotification,
    removeFlashError,
    removeNotificationById,
    setNotifications,
} from "./flash-notifications";

// Counters (dev tooling) — moved to dev-counters.ts; re-exported below for
// backward-compat (97 files import from this module).
export { counterInc, countersClear, countersPrint } from "./dev-counters";

// Misc utilities — moved to misc-utils.ts; re-exported below for
// backward-compat (97 files import from this module).
export { getHostName, getUserName, isDev, openLink } from "./misc-utils";

// Re-export MOS and getApi for call-sites that import them from here
export { getApi, MOS };
