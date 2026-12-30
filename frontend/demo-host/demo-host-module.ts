// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The spike's host: the web host, with no sign-in and with fetch and WebSocket
// replaced by a log. `?mode=empty` answers every read with an empty value.
// `?tour=1` opens each view after boot and `?report=1` dumps the boot log; both write the
// hidden `<pre id="demo-spike-report">`. A plain load writes no report.

import type { HostModule } from "@/app/host/host-module";
import { buildWebApi } from "@/web-host/web-api";
import { endpointsFor } from "@/web-host/web-host-module";
import { DEMO_EXTERNAL_LINK_NOTE, installDemoBanner, offerDemoReset, showDemoNotice } from "./banner";
import { installDemoGuards } from "./guards";
import { installScrollLock } from "./scroll-lock";
import { registerDemoUnavailableView } from "./unavailable";
import { installDemoTransport } from "./transport/fake-transport";
import { openMemory } from "./transport/persist";
import { startFromQuery } from "./tour";

const DEMO_UPDATES_OFF = "Updates are off in the demo.";

function spikeMode(): "empty" | "seed" {
    return new URLSearchParams(window.location.search).get("mode") === "empty" ? "empty" : "seed";
}

/** The demo's question never answers itself (its timeout is set far off), so no countdown is drawn for it. */
function hideQuestionCountdown(): void {
    const style = document.createElement("style");
    style.textContent = ".agent-question-panel-countdown, .swarm-status-countdown { display: none !important; }";
    document.head.append(style);
}

export const hostModule: HostModule = {
    early() {
        registerDemoUnavailableView();
        installDemoBanner();
        hideQuestionCountdown();
        const mode = spikeMode();
        const memory = openMemory();
        const log = installDemoTransport(mode, memory);
        memory?.onKept(() =>
            offerDemoReset(() => {
                memory.forget();
                window.location.reload();
            })
        );
        installDemoGuards(log);
        installScrollLock();
        startFromQuery(log, mode, window.location.search);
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
