// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The spike's host: the web host, with no sign-in and with fetch and WebSocket
// replaced by a log. `?mode=empty` answers every read with an empty value.
// `?tour=1` opens each view after boot. The count is the `<pre id="demo-spike-report">`.

import type { HostModule } from "@/app/host/host-module";
import { buildWebApi } from "@/web-host/web-api";
import { endpointsFor } from "@/web-host/web-host-module";
import { DEMO_EXTERNAL_LINK_NOTE, installDemoBanner, showDemoNotice } from "./banner";
import { installDemoGuards } from "./guards";
import { registerDemoUnavailableView } from "./unavailable";
import { installDemoTransport } from "./transport/fake-transport";
import { scheduleTour, watchBoot } from "./tour";

const DEMO_UPDATES_OFF = "Updates are off in the demo.";

function spikeMode(): "empty" | "seed" {
    return new URLSearchParams(window.location.search).get("mode") === "empty" ? "empty" : "seed";
}

export const hostModule: HostModule = {
    early() {
        registerDemoUnavailableView();
        installDemoBanner();
        const mode = spikeMode();
        const log = installDemoTransport(mode);
        installDemoGuards(log);
        const tour = new URLSearchParams(window.location.search).get("tour") === "1";
        if (tour) scheduleTour(log, mode);
        else watchBoot(log, mode);
    },
    firstPaint() {
        // No native window.
    },
    async setup() {
        const { web, ws } = endpointsFor(window.location.origin);
        window.__WAVE_SERVER_WEB_ENDPOINT__ = web;
        window.__WAVE_SERVER_WS_ENDPOINT__ = ws;
        const api = buildWebApi({ streamedBrowserPane: false });
        // The demo host vouches for the operator proof at once, so operator-only RPCs and the
        // config read never wait on a proof a browser tab cannot give.
        (api.approvals as { attestOperator?: (nonce: string) => Promise<void> }).attestOperator = async () => {};
        // Nothing in the demo leaves the page: external links show a host note, and updates are off.
        api.openExternal = () => showDemoNotice(DEMO_EXTERNAL_LINK_NOTE);
        api.openExternalChecked = async () => showDemoNotice(DEMO_EXTERNAL_LINK_NOTE);
        api.reserveExternalWindow = () => null;
        api.approvals.appUpdate = async () => {
            showDemoNotice(DEMO_UPDATES_OFF);
            throw new Error(DEMO_UPDATES_OFF);
        };
        api.approvals.decideUpgrade = async () => {
            showDemoNotice(DEMO_UPDATES_OFF);
            throw new Error(DEMO_UPDATES_OFF);
        };
        window.api = api;
    },
};
