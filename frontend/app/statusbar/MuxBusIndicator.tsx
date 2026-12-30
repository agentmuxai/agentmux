// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The status bar's cloud indicator: quiet while cloud messages arrive, amber
 * "MuxBus reconnecting…" once the relay has been unreachable a while (unless
 * the Offline indicator already says so), red
 * "MuxBus: sign in" when the sign-in stopped working (click to sign in), and
 * "MuxBus: keyring locked" while the keyring holding the sign-in is (click to
 * unlock it).
 * Nothing for a channel that isn't signed in. State: `@/store/muxbus-delivery`.
 * A gateway other than production is always named ("Cloud: staging"), and so is a change of gateway that waits for a
 * restart (`@/app/view/accounts/muxbus-gateway`).
 */

import { createEffect, createSignal, on, onCleanup, onMount, Show, type JSX } from "solid-js";

import { settingsAtom } from "@/app/store/global";
import { accountSignInOffered } from "@/app/store/server-caps";
import { useMuxBusStatus } from "@/app/view/accounts/AgentMuxConnectPanel";
import { openConnectors } from "@/app/store/section-panes";
import { signsInThroughThePage } from "@/app/view/accounts/muxbus-page-sign-in";
import { unlockMuxBusKeyring } from "@/app/view/accounts/muxbus-keyring-unlock";
import { gatewayNotice, isOffProduction, OTHER_GATEWAY_STATE } from "@/app/view/accounts/muxbus-gateway";
import { connectivity, connectivityCoversMuxbus } from "@/store/connectivity";
import { muxbusDelivery, muxbusIndicator } from "@/store/muxbus-delivery";
import { t } from "@/app/i18n/i18n";

/** How often the indicator re-reads the clock, for the reconnecting delay. */
const INDICATOR_CLOCK_MS = 15_000;
/** How often it asks srv which gateway is in use and whether a change waits for a restart. */
const GATEWAY_POLL_MS = 60_000;
/** After a change of the gateway setting, how long srv gets to note it before the item asks. */
const GATEWAY_SETTLE_MS = 600;

export function MuxBusIndicator(): JSX.Element {
    const muxbus = useMuxBusStatus();
    const [now, setNow] = createSignal(Date.now());
    onMount(() => {
        // Always: the gateway (`muxbus.status().gateway`) is read here, whatever the delivery state already says.
        void muxbus.refresh();
        const timer = window.setInterval(() => setNow(Date.now()), INDICATOR_CLOCK_MS);
        const poll = window.setInterval(() => void muxbus.refresh(), GATEWAY_POLL_MS);
        onCleanup(() => {
            window.clearInterval(timer);
            window.clearInterval(poll);
        });
    });
    // A change of the gateway setting, from Settings or from an agent: the item says so without waiting for the poll.
    createEffect(
        on(
            () => settingsAtom()?.["cloud:gateway"],
            () => {
                const settle = window.setTimeout(() => void muxbus.refresh(), GATEWAY_SETTLE_MS);
                onCleanup(() => window.clearTimeout(settle));
            },
            { defer: true }
        )
    );
    const indicator = () =>
        accountSignInOffered() ? muxbusIndicator(muxbusDelivery(), now(), connectivityCoversMuxbus(connectivity(), now())) : null;
    // What the item says: the delivery state's words when it has some, and always the gateway when it is not production.
    const item = () => {
        const ind = indicator();
        const status = muxbus.status();
        const signedOut = status?.loginState === OTHER_GATEWAY_STATE ? { reason: status.loginError } : undefined;
        const gateway = gatewayNotice(status?.gateway, signedOut);
        if (!ind && !gateway) return null;
        return {
            label: ind?.label ?? gateway?.label ?? "",
            tip: [ind?.tip, gateway?.tip].filter(Boolean).join(" "),
            tone: ind?.tone ?? (gateway?.warn ? "warn" : undefined),
            signIn: ind?.signIn ?? false,
            unlock: ind?.unlock ?? false,
            staging: isOffProduction(status?.gateway),
        };
    };
    const clickable = () => !!(item()?.signIn || item()?.unlock);
    const act = () => {
        if (item()?.unlock) {
            void unlockMuxBusKeyring().catch((e) => console.warn("muxbus: unlock was not asked", e));
            return;
        }
        if (!item()?.signIn || muxbus.loading()) return;
        // A browser signed in to a Headless server pastes a code back, so the sign-in runs where there is a field for it.
        if (signsInThroughThePage()) return void openConnectors("accounts", "agentmux");
        void muxbus.connect();
    };

    return (
        <Show when={item()}>
            {(ind) => (
                <div
                    class="status-bar-item status-muxbus"
                    classList={{
                        clickable: clickable(),
                        "status-muxbus--warn": ind().tone === "warn",
                        "status-muxbus--error": ind().tone === "error",
                        "status-muxbus--staging": ind().staging,
                    }}
                    role={clickable() ? "button" : "status"}
                    tabIndex={clickable() ? 0 : undefined}
                    data-operator-only={ind().unlock ? "Only the person at this computer unlocks the keyring." : undefined}
                    data-tip={ind().tip}
                    aria-label={ind().tip}
                    onClick={act}
                    onKeyDown={(e) => {
                        if (e.key === "Enter" || e.key === " ") {
                            e.preventDefault();
                            act();
                        }
                    }}
                >
                    <span class="status-icon" aria-hidden="true">
                        <i class="fa fa-cloud" />
                    </span>
                    <span>{muxbus.loading() ? t("muxBusIndicator.signingIn") : ind().label}</span>
                </div>
            )}
        </Show>
    );
}

MuxBusIndicator.displayName = "MuxBusIndicator";
