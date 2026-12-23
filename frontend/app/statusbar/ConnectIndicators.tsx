// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The two indicators next to the hostname in the status bar: the LAN diamond (see docs/retro/retro-lan-diamond-vanished-after-self-peer-fix-2026-09-06.md for why it
 * is always one of several states) and the AgentMux Cloud (MuxBus) dot. Each runs a highlight along its border
 * while it is still connecting (ConnectingRing): the diamond while LAN is on with no peer found yet, the dot while
 * the cloud session signs in or reconnects.
 */

import { t } from "@/app/i18n/i18n";
import { serverCapIs } from "@/app/store/server-caps";
import { muxbusDelivery } from "@/app/store/muxbus-delivery";
import type { MuxBusController } from "@/app/view/accounts/AgentMuxConnectPanel";
import { isMuxBusConnecting, isMuxBusSessionOk, muxbusNeedsSignInAgain } from "@/app/view/accounts/muxbus-session";
import { Show, type JSX } from "solid-js";
import { ConnectingRing } from "./ConnectingRing";
import type { LanIndicator } from "./lan-indicator";

/** The LAN mark, except on a server that is never on a LAN (a cloud workspace). */
export function LanDiamond(props: { indicator: LanIndicator }): JSX.Element {
    return (
        <Show when={!serverCapIs("lan.discovery", "never")}>
            <span
                class="status-lan-diamond"
                classList={{
                    [`status-lan-diamond--${props.indicator.state}`]: true,
                    "status-lan-diamond--searching": props.indicator.searching,
                }}
                data-tip={props.indicator.label}
                aria-label={props.indicator.label}
            >
                {props.indicator.glyph}
                <Show when={props.indicator.searching}>
                    <ConnectingRing shape="diamond" />
                </Show>
            </span>
        </Show>
    );
}

export function MuxBusDot(props: { muxbus: MuxBusController }): JSX.Element {
    const ok = () => isMuxBusSessionOk(props.muxbus.status());
    // Signing in, reconnecting, or signed in with the link not up yet: the dot, green or red, gets the highlight.
    const connecting = () => isMuxBusConnecting(props.muxbus.status(), props.muxbus.signingIn(), muxbusDelivery()?.state);
    const tip = () =>
        connecting()
            ? t("statusBar.cloudConnecting")
            : ok()
              ? t("statusBar.cloudConnected")
              : muxbusNeedsSignInAgain(props.muxbus.status())
                ? t("statusBar.cloudSignInAgain")
                : t("statusBar.cloudNotConnected");
    return (
        <span
            class="status-muxbus-dot"
            classList={{ "status-muxbus-dot--ok": ok(), "status-muxbus-dot--connecting": connecting() }}
            data-tip={tip()}
            aria-label={connecting() ? t("statusBar.cloudConnecting") : ok() ? t("statusBar.cloudConnected") : t("statusBar.cloudNotConnectedLabel")}
        >
            <Show when={connecting()}>
                <ConnectingRing shape="dot" />
            </Show>
        </span>
    );
}
