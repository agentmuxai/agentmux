// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What srv says about itself on every WebSocket connect (the `srvinfo` event,
// crates/srv-core/src/srv_info.rs): its version, and the machine it runs on. That
// machine is the one whose names the UI shows and whose paths it builds; it is
// only the same as the UI's own when the UI is the desktop app.
//
// The UI and srv ship together, so a different version means one of them was
// updated under the other, and the status bar offers a reload.

import { createSignal } from "solid-js";
import type { SrvInfo } from "@/types/rpc/SrvInfo";
import { getPlatform } from "@/util/platformutil";

const [srvInfo, setSrvInfo] = createSignal<SrvInfo | null>(null);
const [srvSilent, setSrvSilent] = createSignal(false);

/** What `versionSkew()` returns for a srv that never sent `srvinfo`. */
export const OLDER_SRV = "an older version";

// Per WebSocket connection: whether it has sent `srvinfo`, and whether it has
// answered an RPC yet. A reconnect can reach a different srv (an update, a
// restart through `changeEndpoint`), so each connection reports for itself.
let connSentInfo = false;
let connAnswered = false;

/** Called as each WebSocket connection opens (`initWshrpc`). */
export function noteSrvConnectionOpened(): void {
    connSentInfo = false;
    connAnswered = false;
    setSrvInfoFresh(false);
    setSrvLinkDownAt(null);
    setSrvLinkDown(false);
}

const [srvInfoFresh, setSrvInfoFresh] = createSignal(false);
const [srvLinkDown, setSrvLinkDown] = createSignal(false);
const [srvLinkDownAt, setSrvLinkDownAt] = createSignal<number | null>(null);

/** The connection to srv is closed and not yet opened again. */
export { srvLinkDown };

/** When the current connection went down (epoch ms), or null while it is open; a reconnect grace is judged by it. */
export { srvLinkDownAt };

/**
 * srv's version as the *current* connection reported it: undefined from the moment a connection opens until its `srvinfo`
 * arrives. `srvInfo()` alone still holds the last connection's answer in between, which is the old server's when the
 * restart has only just reached this page.
 */
export function freshSrvVersion(): string | undefined {
    return srvInfoFresh() ? srvInfo()?.version : undefined;
}

/**
 * What srv reported on the *current* connection: null from the moment a connection opens until its `srvinfo` arrives. What the
 * server offers (`server-caps.ts`) is read through this, so a reconnect that reaches a different server never shows the old
 * one's capabilities in between.
 */
export function freshSrvInfo(): SrvInfo | null {
    return srvInfoFresh() ? srvInfo() : null;
}

/** Called when the WebSocket connection closes. */
export function noteSrvConnectionLost(): void {
    setSrvLinkDownAt((at) => at ?? Date.now());
    setSrvLinkDown(true);
}

/**
 * srv sends `srvinfo` before it answers any RPC, so a connection whose first
 * RPC reply came without one is to a srv from before `srvinfo` existed: a
 * version mismatch the version can't name. What an earlier srv reported no
 * longer holds, so it is dropped rather than shown or used for paths.
 */
function noteSrvInfoMissing(): void {
    setSrvInfo(null);
    setSrvPlatformSaid(null);
    setSrvSilent(true);
}

/** What srv last reported, or null before the first connect. */
export { srvInfo };

/** What srv said its system is, kept apart from `srvInfo` so that a reconnect to the same server changes nothing here. */
const [srvPlatformSaid, setSrvPlatformSaid] = createSignal<NodeJS.Platform | null>(null);

function knownPlatform(name: string | undefined): NodeJS.Platform | null {
    return name === "win32" || name === "darwin" || name === "linux" ? name : null;
}

/**
 * The system srv runs on, for whatever runs there: commands, installers, a CLI's sandbox. In a browser it can differ from
 * the page's own (`getPlatform`), which is right for keys and for the browser itself. The page's own until srv has said.
 */
export function srvPlatform(): NodeJS.Platform {
    return srvPlatformSaid() ?? getPlatform();
}

/** The system srv has said it runs on, or null: for text, which names no system until then (`system-words.ts`). */
export function knownSrvPlatform(): NodeJS.Platform | null {
    return srvPlatformSaid();
}

/** Whether what srv runs, runs on Windows (`srvPlatform`). */
export function srvOnWindows(): boolean {
    return srvPlatform() === "win32";
}

/** This UI's own version, stamped at build time. */
export const UI_VERSION: string = __AGENTMUX_VERSION__;

/**
 * Called with every message the WebSocket delivers (`initWshrpc`), before it is
 * routed: records a `srvinfo` event. srv sends it as soon as the socket opens,
 * which can be before anything subscribes to events, so it is caught here
 * rather than through a subscription that could miss it.
 */
export function noteSrvInfoMessage(
    msg: { command?: string; resid?: string; data?: { event?: string; data?: unknown } } | null,
): void {
    if (msg?.command === "eventrecv" && msg.data?.event === "srvinfo") {
        // Only a report srv's info can be taken from counts as one.
        if (onSrvInfo(msg.data.data as Partial<SrvInfo> | null)) connSentInfo = true;
    } else if (msg?.resid && !connAnswered) {
        connAnswered = true;
        if (!connSentInfo) noteSrvInfoMissing();
    }
}

/** Records a `srvinfo` payload; false (and nothing recorded) for one without a version. */
export function onSrvInfo(data: Partial<SrvInfo> | null | undefined): boolean {
    if (typeof data?.version !== "string" || data.version === "") return false;
    setSrvSilent(false);
    setSrvPlatformSaid(knownPlatform(data.platform));
    setSrvInfo({
        version: data.version,
        platform: data.platform ?? "",
        userName: data.userName ?? "",
        hostName: data.hostName ?? "",
        homeDir: data.homeDir ?? null,
        // A srv from before the server kinds says neither: the page then knows nothing of what it offers (`server-caps.ts`).
        serverKind: data.serverKind ?? "",
        caps: data.caps ?? {},
    });
    // After the report itself: the other way round, the last connection's report was the fresh one for a moment.
    setSrvInfoFresh(true);
    return true;
}

/** srv's version when it differs from this UI's (`OLDER_SRV` for one too old
 *  to say), otherwise null. */
export function versionSkew(): string | null {
    const v = srvInfo()?.version;
    if (v == null) return srvSilent() ? OLDER_SRV : null;
    return v !== UI_VERSION ? v : null;
}
