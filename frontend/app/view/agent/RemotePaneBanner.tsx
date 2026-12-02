// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { Show, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";

/** How the pane's feed stands (RemotePaneConnection.state): the four states srv reports. */
export type RemoteConnectionState = "connecting" | "live" | "reconnecting" | "ended";

/**
 * "Remote · <host>", across the top of a pane that shows an agent running on another computer
 * (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §6), with a link glyph first
 * and a state word after it: watching or driving while the feed is live, connecting…, reconnecting… or ended.
 *
 * Never hideable: no prop, setting or menu turns it off, it is not an item of the header's overflow, and the pane
 * only loses it by closing. It follows the chrome zoom like the pane's other controls and wraps before it clips; at
 * the narrowest pane the host's name is cut in the middle, never the word "Remote". Colour is not what carries it: the
 * glyph and the words do, and in forced-colours mode it takes the system's colours and a border.
 *
 * The text is built from fields (the host's name, the agent's name, a state), never from words the other computer
 * sent; `message` is this computer's own wording of why a feed ended.
 */
export function RemotePaneBanner(props: {
    host: () => string;
    agent: () => string;
    state: () => RemoteConnectionState;
    driving: () => boolean;
    message?: () => string | undefined;
}): JSX.Element {
    const stateWord = () => {
        switch (props.state()) {
            case "connecting":
                return t("remoteBanner.connecting");
            case "reconnecting":
                return t("remoteBanner.reconnecting");
            case "ended":
                return t("remoteBanner.ended");
            default:
                return props.driving() ? t("remoteBanner.driving") : t("remoteBanner.watching");
        }
    };
    return (
        <div
            class="agent-remote-banner"
            classList={{ "agent-remote-banner--down": props.state() === "reconnecting" || props.state() === "ended" }}
            data-zoom-scope="chrome"
            data-remote-state={props.state()}
            role="status"
        >
            <span class="agent-remote-banner-sr">
                {t("remoteBanner.screenReader", { agent: props.agent(), host: props.host(), state: stateWord() })}
            </span>
            <div class="agent-remote-banner-line" aria-hidden="true">
                <i class="fa-solid fa-link agent-remote-banner-glyph" />
                <span class="agent-remote-banner-title">{t("remoteBanner.title", { host: props.host() })}</span>
                <span class="agent-remote-banner-state">{stateWord()}</span>
            </div>
            <Show when={props.message?.()}>
                <div class="agent-remote-banner-message" aria-hidden="true">
                    {props.message!()}
                </div>
            </Show>
        </div>
    );
}
