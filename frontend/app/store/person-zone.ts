// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Tells srv which time zone the person is in, where srv can't know it from its own computer (the server capability `time.zone`
// is `page`): quiet hours, the day a daily limit counts and a schedule that names no zone go by it
// (crates/srv-core/src/backend/person_zone.rs). Said on every connect, and again each time the person comes back to the page: the
// computer's zone may have changed (a laptop that travelled), or the server may have kept another open page's zone, and nothing
// tells this page when that one has gone.

import { serverCapIs } from "@/app/store/server-caps";
import { freshSrvInfo } from "@/app/store/srv-info";
import { createEffect, createRoot, on } from "solid-js";
import { RpcApi } from "./rpc-api";
import { TabRpcClient } from "./rpc-util";

/** The browser's zone as an IANA name, or undefined when it doesn't say. */
function browserZone(): string | undefined {
    try {
        return Intl.DateTimeFormat().resolvedOptions().timeZone || undefined;
    } catch {
        return undefined;
    }
}

/** The zone this connection was told; undefined until it was. */
let told: string | undefined;

function sayZone(): void {
    const zone = browserZone();
    if (!zone || zone === told || !serverCapIs("time.zone", "page")) return;
    told = zone;
    RpcApi.PersonTimeZoneCommand(TabRpcClient, { zone }).catch((e) => {
        console.warn("the server did not take this browser's time zone", e);
        // Said again on the next connect or the next return to the page.
        if (told === zone) told = undefined;
    });
}

let stop: (() => void) | null = null;

/** Starts it for this window; returns what stops it. Calling it again returns the same stop. */
export function startPersonZone(): () => void {
    if (stop) return stop;
    const onVisible = () => {
        if (document.visibilityState !== "visible") return;
        told = undefined;
        sayZone();
    };
    document.addEventListener("visibilitychange", onVisible);
    const dispose = createRoot((disposeRoot) => {
        createEffect(
            on(freshSrvInfo, (info) => {
                if (info) sayZone();
                else told = undefined; // a new connection has not been told
            }),
        );
        return disposeRoot;
    });
    stop = () => {
        dispose();
        document.removeEventListener("visibilitychange", onVisible);
        told = undefined;
        stop = null;
    };
    return stop;
}
