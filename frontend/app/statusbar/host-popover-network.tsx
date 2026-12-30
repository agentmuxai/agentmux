// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The network block of the host popover (HostPopover.tsx) that needs nothing from the host's own facts, so it shows on
 * every page, the Headless one in a browser included: what this computer is on the LAN as and whether it is
 * listening, the switch that sends its presence to the person's other devices, and the link to the full settings.
 * The LAN switch itself is `LanRows` (host-popover-parts.tsx).
 */

import { Show, type JSX } from "solid-js";
import { Button, Switch } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { serverCapIs } from "@/app/store/server-caps";
import { openSettingsAt } from "@/app/view/settings/open-settings";
import { useHostFacts } from "./host-facts";
import { resolveLanIndicator, type LanIndicatorState } from "./lan-indicator";
import { publishError, type HostPopoverPanelProps } from "./host-popover-state";

type Props = { p: HostPopoverPanelProps };

/** What each LAN state means for this computer, in a few words (the rows under the switch say what to do about it). */
function stateWords(state: LanIndicatorState): string {
    switch (state) {
        case "off":
            return t("statusBar.hostPanel.state.off");
        case "idle":
            return t("statusBar.hostPanel.state.idle");
        case "peers":
            return t("statusBar.hostPanel.state.peers");
        case "error":
            return t("statusBar.hostPanel.state.error");
        case "undiscoverable":
            return t("statusBar.hostPanel.state.undiscoverable");
        case "managed":
            return t("statusBar.hostPanel.state.managed");
        default:
            return t("statusBar.hostPanel.state.firewall");
    }
}

/** The one line that says what this computer is on the LAN as and whether it is listening. */
function lanStateLine(p: HostPopoverPanelProps): string {
    const { state } = resolveLanIndicator({
        enabled: p.lanDiscoveryEnabled(),
        peerCount: p.lanCount(),
        error: p.lanDiscoveryError(),
        discoverability: p.lanDiscoverability()?.state,
        firewall: p.lanFirewall()?.status,
    });
    return stateWords(state);
}

/** This computer's name on the LAN (its address is the host facts' IP row), and whether it is listening. */
export function ThisComputerRows(props: Props): JSX.Element {
    const p = props.p;
    // Asked again when the switch or the daemon's verdict changes: the addresses come a moment after LAN is turned on.
    const facts = useHostFacts(() => [p.lanDiscoveryEnabled(), p.lanDiscoverability()?.state]);
    const announced = () => {
        const lan = facts()?.lan;
        return lan?.running && lan.addresses.length > 0 ? `${lan.addresses.join(", ")}${lan.port != null ? ` · port ${lan.port}` : ""}` : null;
    };
    return (
        <>
            <div class="status-bar-popover-row" data-testid="lan-this-computer">
                <span class="status-bar-popover-label">{t("statusBar.hostPanel.thisComputer")}</span>
                <span class="status-bar-popover-mono">{p.hostInfo()?.hostname ?? p.hostname}</span>
            </div>
            <Show when={announced()}>
                {(line) => (
                    <div class="status-bar-popover-row" data-testid="lan-announced">
                        <span class="status-bar-popover-label">{t("statusBar.hostPanel.announcesOn")}</span>
                        <span class="status-bar-popover-mono">{line()}</span>
                    </div>
                )}
            </Show>
            <Show
                when={!serverCapIs("lan.discovery", "never")}
                fallback={
                    <div class="status-bar-popover-row" data-testid="workspace-unreachable">
                        {t("settings.devices.workspaceUnreachable")}
                    </div>
                }
            >
                <div class="status-bar-popover-row" data-testid="lan-state">
                    <span class="status-bar-popover-label">{t("statusBar.hostPanel.lan")}</span>
                    <span style={{ "text-align": "right" }}>{lanStateLine(p)}</span>
                </div>
            </Show>
        </>
    );
}

/** The switch for sending this computer's presence to the person's other devices through the cloud relay. */
export function PublishPresenceRow(props: Props): JSX.Element {
    const p = props.p;
    return (
        <Show when={p.onPublishToggle}>
            {(toggle) => (
                <>
                    <div class="status-bar-popover-row" data-testid="publish-presence">
                        <span class="status-bar-popover-label">{t("statusBar.hostPanel.publish")}</span>
                        <span
                            class="status-bar-toggle"
                            data-tip={t("statusBar.hostPanel.publishTip")}
                            style={{ "margin-left": "auto" }}
                        >
                            <Switch
                                density="compact"
                                ariaLabel={t("statusBar.hostPanel.publish")}
                                checked={p.publishPresence?.() ?? true}
                                onChange={(on) => toggle()(on)}
                            />
                        </span>
                    </div>
                    <Show when={publishError()}>
                        <div
                            class="status-bar-popover-row"
                            data-testid="publish-error"
                            style={{ "padding-left": "12px", "font-size": "0.85em", color: "var(--warning-text-color)" }}
                        >
                            <span>⚠ {publishError()}</span>
                        </div>
                    </Show>
                </>
            )}
        </Show>
    );
}

/** The link to the rest of the network settings. */
export function NetworkSettingsLink(props: Props): JSX.Element {
    return (
        <div class="status-bar-popover-row" style={{ "justify-content": "flex-end" }}>
            <Button
                variant="link"
                data-testid="network-settings-link"
                onClick={() => {
                    props.p.onClose();
                    void openSettingsAt("devices");
                }}
            >
                {t("statusBar.hostPanel.networkSettings")}
            </Button>
        </div>
    );
}
