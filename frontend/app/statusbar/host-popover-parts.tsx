// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The host popover panel's markup in parts (HostPopover.tsx): the host's identity and process, the LAN block (the
 * switch, its warnings and the peers), the MuxBus Cloud block, and the ports. Each reads the panel's props and its
 * state (host-popover-state.ts).
 */

import { t as tr } from "@/app/i18n/i18n";
import { getHostName } from "@/store/global";
import { accountSignInOffered } from "@/app/store/server-caps";
import { devModeOn } from "@/app/store/dev-mode";
import { Show, type JSX } from "solid-js";
import { firewallMessage } from "./lan-indicator";
import { createLanFirewallSetup, LanFirewallSetupAnswer, LanFirewallSetupButton } from "./LanFirewallNotice";
import { LanLocalNetworkNotice } from "./LanLocalNetworkNotice";
import { LanPeerList } from "./LanPeerRow";
import { MuxBusSignOutButton } from "@/app/view/accounts/muxbus-sign-out";
import { MuxBusCodeEntry } from "@/app/view/accounts/muxbus-code-entry";
import { unlockMuxBusKeyring } from "@/app/view/accounts/muxbus-keyring-unlock";
import { muxbusDelivery, muxbusOnlyLocked } from "@/store/muxbus-delivery";
import { knownSrvPlatform } from "@/app/store/srv-info";
import { keyForSystem } from "@/app/store/system-words";
import { Button, Switch } from "@/app/element/ui";
import { CopyButton } from "@/app/element/copybutton";
import { getApi } from "@/util/app-api";
import type { HostInfo, HostPanelState, HostPopoverPanelProps } from "./host-popover-state";

type Props = { p: HostPopoverPanelProps };
type StateProps = Props & { t: HostPanelState };
/** Turning LAN on can raise the server system's own prompt. */
const lanEnableKey = () =>
    keyForSystem(knownSrvPlatform(), "hostPopover.lanEnable", {
        win32: "hostPopover.lanEnable.win32",
        darwin: "hostPopover.lanEnable.darwin",
    });

/** The host's details; only rendered while there are some. */
const info = (p: HostPopoverPanelProps): HostInfo => p.hostInfo()!;

/** The host's name. */
export function HostIdentity(props: Props): JSX.Element {
    const p = props.p;
    return (
        <div class="status-bar-popover-row">
            <span style={{ "font-weight": "bold", "font-size": "1.05em" }}>{p.hostInfo()?.hostname ?? p.hostname}</span>
        </div>
    );
}

/** OS and IP. */
export function HostFacts(props: Props): JSX.Element {
    const p = props.p;
    return (
        <>
            <div class="status-bar-popover-row">
                <span class="status-bar-popover-label">{tr("hostPopover.os")}</span>
                <span>{info(p).os}</span>
            </div>
            <div class="status-bar-popover-row">
                <span class="status-bar-popover-label">{tr("hostPopover.ip")}</span>
                <span class="status-bar-popover-mono">{info(p).localIp}</span>
            </div>
        </>
    );
}

/** The process id, and the data folder (the path is the link that opens it, with why it could not). */
export function ProcessRows(props: StateProps): JSX.Element {
    const { p, t } = props;
    return (
        <>
            <div class="status-bar-popover-divider" />
            <div class="status-bar-popover-row">
                <span class="status-bar-popover-label">{tr("hostPopover.pid")}</span>
                <span class="status-bar-popover-mono">{info(p).pid}</span>
            </div>
            <div class="status-bar-popover-row">
                <span class="status-bar-popover-label">{tr("hostPopover.data")}</span>
                {/* The path itself is the link: click opens it in the OS file
                    manager. The host resolves the directory from a closed
                    target, never from this path string.
                    Spec: SPEC_STATUSBAR_HOST_POPOVER_INSTANCE_AND_OPEN_DATA_DIR_2026_09_25.md §4 */}
                <Button
                    variant="link"
                    opens
                    class="status-bar-popover-mono status-bar-popover-link"
                    style={{ "font-size": "0.85em" }}
                    data-tip={t.fileManagerLabel()}
                    onClick={() => void t.openDataDir()}
                >
                    {info(p).dataDir}
                </Button>
            </div>
            <Show when={t.openDirError()}>
                <div
                    class="status-bar-popover-row"
                    style={{
                        "padding-left": "12px",
                        "font-size": "0.85em",
                        color: "var(--warning-text-color)",
                    }}
                >
                    <span>⚠ {t.openDirError()}</span>
                </div>
            </Show>
        </>
    );
}

/** The LAN discovery switch, then what is wrong (the error, the firewall, being undiscoverable), then the peers. */
export function LanRows(props: Props): JSX.Element {
    const p = props.p;
    const setup = createLanFirewallSetup(() => p.lanFirewall()?.status);
    return (
        <>
            {/* Network — LAN discovery toggle.
                Spec: docs/specs/lan-discovery-toggle.md */}
            <div class="status-bar-popover-divider" />
            <div class="status-bar-popover-row">
                <span style={{ display: "inline-flex", "align-items": "center", gap: "var(--space-2)" }}>
                    {/* The LAN state glyph reads on the discovery line it is about, not on a line of its own. */}
                    <Show when={p.lanDiscoveryEnabled() && p.lanCount() > 0}>
                        <span style={{ color: "var(--accent-color)" }} data-testid="lan-state-diamond">
                            ◆
                        </span>
                    </Show>
                    <span class="status-bar-popover-label">{tr("hostPopover.lanDiscovery")}</span>
                </span>
                <span
                    class="status-bar-toggle"
                    data-tip={p.lanDiscoveryEnabled() ? tr("hostPopover.lanDisable") : tr(lanEnableKey())}
                    style={{ "margin-left": "auto" }}
                >
                    <Switch
                        density="compact"
                        ariaLabel={tr("hostPopover.lanDiscovery")}
                        checked={p.lanDiscoveryEnabled()}
                        onChange={(on) => p.onLanToggle(on)}
                    />
                </span>
            </div>
            <Show when={p.lanDiscoveryError()}>
                <div
                    class="status-bar-popover-row"
                    style={{
                        "padding-left": "12px",
                        "font-size": "0.85em",
                        color: "var(--warning-text-color)",
                    }}
                >
                    <span>⚠ {p.lanDiscoveryError()}</span>
                </div>
            </Show>
            <Show when={p.lanDiscoveryEnabled() && firewallMessage(p.lanFirewall()?.status)}>
                {(message) => (
                    <div
                        class="status-bar-popover-row"
                        data-testid="lan-firewall"
                        style={{
                            "padding-left": "12px",
                            "font-size": "0.85em",
                            color: "var(--warning-text-color)",
                        }}
                    >
                        <span>⚠ {message()}</span>
                        <LanFirewallSetupButton status={p.lanFirewall()?.status} setup={setup} />
                        <LanFirewallSetupAnswer setup={setup} />
                    </div>
                )}
            </Show>
            <LanLocalNetworkNotice lanOn={p.lanDiscoveryEnabled()} health={p.lanDiscoverability()} />
            {/* The Local Network notice names the cause; the general line below would name the wrong one. */}
            <Show when={p.lanDiscoveryEnabled() && p.lanDiscoverability()?.state === "undiscoverable" && !p.lanDiscoverability()?.blocked_by}>
                <div
                    class="status-bar-popover-row"
                    data-testid="lan-undiscoverable"
                    style={{
                        "padding-left": "12px",
                        "font-size": "0.85em",
                        color: "var(--warning-text-color)",
                    }}
                >
                    <span>
                        {tr("hostPopover.lanUndiscoverable", { count: p.lanDiscoverability()?.rebuilds ?? 0 })}
                    </span>
                </div>
            </Show>
            <Show when={p.lanDiscoveryEnabled() && p.lanCount() > 0}>
                <div class="status-bar-popover-row">
                    <span>{tr("hostPopover.lanPeers", { count: p.lanCount() })}</span>
                </div>
                {/* The peer list scrolls inside this cap, so many open peers never push the host header or the
                    MuxBus section off a short window (the popover's own fitHeight is the backstop). */}
                <div class="host-popover-peers" data-testid="lan-peers-scroll">
                    <LanPeerList peers={p.lanInstances()} selfHost={getHostName()} />
                </div>
            </Show>
            <Show when={p.lanDiscoveryEnabled() && p.lanCount() === 0 && !p.lanDiscoveryError()}>
                <div
                    class="status-bar-popover-row"
                    style={{ "padding-left": "12px", opacity: "0.5", "font-size": "0.85em" }}
                >
                    <span>{tr("hostPopover.lanSearching")}</span>
                </div>
            </Show>
        </>
    );
}

/** The sign-in row: the account, Unlock while only the keyring is locked, or Sign in / Sign in again / Cancel. */
function MuxBusRow(props: StateProps): JSX.Element {
    const { t } = props;
    const muxbus = t.muxbus;
    return (
        <div class="status-bar-popover-row">
            <span class="status-bar-popover-label">{tr("hostPopover.muxbusCloud")}</span>
            <Show
                when={t.muxbusOk()}
                fallback={
                    <Show
                        when={!muxbusOnlyLocked(muxbusDelivery())}
                        fallback={
                            <>
                                <span class="status-bar-popover-mono" style={{ "font-size": "0.85em", "margin-left": "auto" }}>
                                    {tr("hostPopover.keyringLocked")}
                                </span>
                                <Button
                                    density="compact"
                                    style={{ "margin-left": "6px" }}
                                    data-operator-only="Only the person at this computer unlocks the keyring."
                                    onClick={() => unlockMuxBusKeyring().catch((e) => console.warn("muxbus: unlock was not asked", e))}
                                >
                                    {tr("muxbusDelivery.unlock")}
                                </Button>
                            </>
                        }
                    >
                        <>
                            {/* A dead sign-in names the account it was for
                                (SPEC_CLOUD_SETTINGS_DISCOVERY_2026_09_27.md §3.5). */}
                            <Show when={t.signInAgain()}>
                                <span
                                    class="status-bar-popover-mono"
                                    style={{ "font-size": "0.85em", "margin-left": "auto" }}
                                >
                                    {muxbus.status()?.email}
                                </span>
                            </Show>
                            <Button
                                tone="danger"
                                density="compact"
                                class="muxbus-login-chip muxbus-login-chip-signin"
                                style={{
                                    "margin-left": t.signInAgain() ? "6px" : "auto",
                                }}
                                title={muxbus.loading() ? tr("signin.cancel") : undefined}
                                onClick={() => void (muxbus.loading() ? muxbus.cancel() : muxbus.connect())}
                            >
                                {muxbus.loading()
                                    ? tr("hostPopover.cancel")
                                    : t.signInAgain()
                                      ? tr("signin.signInAgain")
                                      : muxbus.status()?.connected
                                        ? tr("hostPopover.expiredRelogin")
                                        : tr("signin.signIn")}
                            </Button>
                        </>
                    </Show>
                }
            >
                <span class="status-bar-popover-mono" style={{ "font-size": "0.85em" }}>{muxbus.status()?.email}</span>
            </Show>
        </div>
    );
}

/** The MuxBus Cloud block: the sign-in row, the keychain or keyring notice, Disconnect, and the error. */
export function MuxBusCloud(props: StateProps): JSX.Element {
    const { t } = props;
    const muxbus = t.muxbus;
    return (
        <Show when={t.showMuxbusCloud() && muxbus.isConfigured() && accountSignInOffered()}>
            <div class="status-bar-popover-divider" />
            <MuxBusRow {...props} />
            <Show when={knownSrvPlatform() === "darwin" && !t.muxbusOk()}>
                <div class="status-bar-popover-info-notice" role="status">
                    <span class="status-bar-popover-info-notice-icon" aria-hidden="true">
                        {"🔒"}
                    </span>
                    <span>
                        {tr("hostPopover.keychainNotice")}
                    </span>
                </div>
            </Show>
            <Show when={knownSrvPlatform() === "linux" && !t.muxbusOk() && !muxbusOnlyLocked(muxbusDelivery())}>
                <div class="status-bar-popover-info-notice" role="status">
                    <span class="status-bar-popover-info-notice-icon" aria-hidden="true">
                        {"🔒"}
                    </span>
                    <span>
                        {tr("hostPopover.keyringNotice")}
                    </span>
                </div>
            </Show>
            <Show when={t.muxbusOk()}>
                <div class="status-bar-popover-row" style={{ "justify-content": "flex-end" }}>
                    <MuxBusSignOutButton
                        muxbus={muxbus}
                        class="muxbus-popover-disconnect-btn"
                        label={tr("signin.panel.disconnect")}
                    />
                </div>
            </Show>
            <Show when={muxbus.error()}>
                <div class="status-bar-popover-row" style={{ "font-size": "0.85em", color: "var(--warning-text-color)" }}>
                    <span>⚠ {muxbus.error()}</span>
                </div>
            </Show>
            <MuxBusCodeEntry muxbus={muxbus} />
            {/* The sign-in page's address, while the person is signing in: to open again, or to copy when no browser opened. */}
            <Show when={muxbus.signInUrl()}>
                {(url) => (
                    <div class="status-bar-popover-row" style={{ "font-size": "0.85em" }}>
                        <a href={url()} target="_blank" rel="noopener noreferrer">
                            {tr("signin.openPage")}
                        </a>
                        <CopyButton
                            title={tr("signin.copyLink")}
                            onClick={async () => {
                                await getApi().writeClipboardText(url());
                            }}
                        />
                    </div>
                )}
            </Show>
        </Show>
    );
}

/** The ports (DevTools only in dev mode). */
export function PortRows(props: Props): JSX.Element {
    const p = props.p;
    return (
        <>
            <div class="status-bar-popover-row">
                <span class="status-bar-popover-label">{tr("hostPopover.ipc")}</span>
                <span class="status-bar-popover-mono">{info(p).ports.ipc}</span>
            </div>
            <div class="status-bar-popover-row">
                <span class="status-bar-popover-label">{tr("hostPopover.backend")}</span>
                <span class="status-bar-popover-mono">{info(p).ports.web}</span>
            </div>
            <div class="status-bar-popover-row">
                <span class="status-bar-popover-label">{tr("hostPopover.ws")}</span>
                <span class="status-bar-popover-mono">{info(p).ports.ws}</span>
            </div>
            <Show when={devModeOn()}>
                <div class="status-bar-popover-row">
                    <span class="status-bar-popover-label">{tr("hostPopover.devtools")}</span>
                    <span class="status-bar-popover-mono">{info(p).ports.devtools}</span>
                </div>
            </Show>
        </>
    );
}
