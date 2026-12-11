// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// macOS refuses every send on the local network, silently, until the person allows this program (System Settings >
// Privacy & Security > Local Network). Said beside the LAN switch, with a button to that settings page where it can
// work: in the desktop app, or in a Mac's browser on the same computer as the server.

import { Show, type JSX } from "solid-js";
import { Button, Notice } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { LanDiscoverability } from "@/types/rpc/LanDiscoverability";
import { getApi } from "@/util/app-api";
import { hostSurface } from "@/util/host-caps";
import { isMacOS } from "@/util/platformutil";

import "./lan-local-network-notice.scss";

export const LOCAL_NETWORK_SETTINGS_URL = "x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork";

/** Whether a click here can open this Mac's settings: a browser elsewhere would open its own computer's. */
export function canOpenLocalNetworkSettings(surface: "desktop" | "web", hostIsMac: boolean, pageHost: string, userAgent: string): boolean {
    if (surface === "desktop") return hostIsMac;
    return /^(localhost|127\.0\.0\.1|\[::1\])$/.test(pageHost) && userAgent.includes("Mac OS X");
}

export function LanLocalNetworkNotice(props: { lanOn: boolean; health: LanDiscoverability | null | undefined }): JSX.Element {
    const open = () => {
        if (hostSurface() === "desktop") return getApi().openExternal(LOCAL_NETWORK_SETTINGS_URL);
        window.location.href = LOCAL_NETWORK_SETTINGS_URL;
    };
    const canOpen = () => canOpenLocalNetworkSettings(hostSurface(), isMacOS(), window.location.hostname, navigator.userAgent);
    return (
        <Show when={props.lanOn && props.health?.blocked_by === "macos-local-network"}>
            {/* The button goes under the words: beside them it would leave a narrow panel a column a few words wide. */}
            <Notice tone="warning" class="lan-local-network-notice">
                <div data-testid="lan-local-network-notice">
                    <strong>{t("lan.localNetwork.title")}</strong>
                </div>
                <div>{hostSurface() === "desktop" ? t("lan.localNetwork.desktop") : t("lan.localNetwork.headless")}</div>
                <Show when={canOpen()}>
                    <Button class="lan-local-network-notice__open" density="compact" onClick={open} data-testid="lan-local-network-open">
                        {t("lan.localNetwork.open")}
                    </Button>
                </Show>
            </Notice>
        </Show>
    );
}
