// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The status bar's cloud indicator: quiet while cloud messages arrive, amber
 * "MuxBus reconnecting…" once the relay has been unreachable a while (unless
 * the Offline indicator already says so), red
 * "MuxBus: sign in" when the sign-in stopped working (click to sign in).
 * Nothing for a channel that isn't signed in. State: `@/store/muxbus-delivery`.
 * A gateway other than production is always named ("Cloud: staging"), and so is a change of gateway that waits for a
 * restart (`@/app/view/accounts/muxbus-gateway`).
 */

import { createSignal, onCleanup, onMount, Show, type JSX } from "solid-js";

import { useMuxBusStatus } from "@/app/view/accounts/AgentMuxConnectPanel";
import { gatewayNotice } from "@/app/view/accounts/muxbus-gateway";
import { connectivity, connectivityCoversMuxbus } from "@/store/connectivity";
import { muxbusDelivery, muxbusIndicator } from "@/store/muxbus-delivery";

/** How often the indicator re-reads the clock, for the reconnecting delay. */
const INDICATOR_CLOCK_MS = 15_000;

export function MuxBusIndicator(): JSX.Element {
    const muxbus = useMuxBusStatus();
    const [now, setNow] = createSignal(Date.now());
    onMount(() => {
        if (muxbusDelivery() === null) void muxbus.refresh();
        const timer = window.setInterval(() => setNow(Date.now()), INDICATOR_CLOCK_MS);
        onCleanup(() => window.clearInterval(timer));
    });
    const indicator = () => muxbusIndicator(muxbusDelivery(), now(), connectivityCoversMuxbus(connectivity(), now()));
    // What the item says: the delivery state's words when it has some, and always the gateway when it is not production.
    const item = () => {
        const ind = indicator();
        const gateway = gatewayNotice(muxbus.status()?.gateway);
        if (!ind && !gateway) return null;
        return {
            label: ind?.label ?? gateway?.label ?? "",
            tip: [ind?.tip, gateway?.tip].filter(Boolean).join(" "),
            tone: ind?.tone ?? (gateway?.warn ? "warn" : undefined),
            signIn: ind?.signIn ?? false,
        };
    };
    const signIn = () => {
        if (!item()?.signIn || muxbus.loading()) return;
        void muxbus.connect();
    };

    return (
        <Show when={item()}>
            {(ind) => (
                <div
                    class="status-bar-item status-muxbus"
                    classList={{
                        clickable: ind().signIn,
                        "status-muxbus--warn": ind().tone === "warn",
                        "status-muxbus--error": ind().tone === "error",
                    }}
                    role={ind().signIn ? "button" : "status"}
                    tabIndex={ind().signIn ? 0 : undefined}
                    data-tip={ind().tip}
                    aria-label={ind().tip}
                    onClick={signIn}
                    onKeyDown={(e) => {
                        if (e.key === "Enter" || e.key === " ") {
                            e.preventDefault();
                            signIn();
                        }
                    }}
                >
                    <span class="status-icon" aria-hidden="true">
                        <i class="fa fa-cloud" />
                    </span>
                    <span>{muxbus.loading() ? "Signing in…" : ind().label}</span>
                </div>
            )}
        </Show>
    );
}

MuxBusIndicator.displayName = "MuxBusIndicator";
