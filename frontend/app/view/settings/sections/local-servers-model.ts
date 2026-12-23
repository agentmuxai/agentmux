// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The person's own model servers (`model:local_servers`): the list as saved, and what a new entry is checked for before it is
// written. srv judges every address again when it calls it (crates/srv-core/src/backend/model_gateway/local_server.rs); this
// is the early, plain answer, not the guard.

import { t } from "@/app/i18n/i18n";

export const LOCAL_SERVERS_KEY = "model:local_servers";
export const MAX_LOCAL_SERVERS = 8;
const NAME = /^[a-z0-9]+(-[a-z0-9]+)*$/;

export interface LocalServer {
    name: string;
    url: string;
}

/** The servers a saved value holds: the entries that have a name and an address. */
export function serversOf(value: unknown): LocalServer[] {
    if (!Array.isArray(value)) return [];
    return value.flatMap((entry) => {
        const { name, url } = (entry ?? {}) as Record<string, unknown>;
        return typeof name === "string" && typeof url === "string" ? [{ name, url }] : [];
    });
}

/** Why `name` is not a server name, or null. */
export function nameProblem(name: string, existing: ReadonlyArray<LocalServer>): string | null {
    if (name.length === 0 || name.length > 32 || !NAME.test(name)) return t("settings.agents.localServers.nameBad");
    return existing.some((s) => s.name === name) ? t("settings.agents.localServers.nameTaken") : null;
}

const isPrivateV4 = (a: number, b: number) => a === 10 || a === 127 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168);

/** Why `address` is not one AgentMux will call, judged on what is typed, or null. A name is judged when it is called. */
export function addressProblem(address: string): string | null {
    let url: URL;
    try {
        url = new URL(address.trim());
    } catch {
        return t("settings.agents.localServers.addressBad");
    }
    if (url.protocol !== "http:" && url.protocol !== "https:") return t("settings.agents.localServers.addressBad");
    if (url.username || url.password || url.search || url.hash) return t("settings.agents.localServers.addressExtras");
    const host = url.hostname.replace(/^\[|\]$/g, "");
    const v4 = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(host);
    if (v4) {
        const [a, b] = [Number(v4[1]), Number(v4[2])];
        if (a === 169 && b === 254) return t("settings.agents.localServers.addressLinkLocal");
        if (a === 100 && b >= 64 && b <= 127) return t("settings.agents.localServers.addressTailscale");
        return isPrivateV4(a, b) ? null : t("settings.agents.localServers.addressPublic");
    }
    if (host.includes(":")) {
        const first = host.toLowerCase().split(":")[0];
        if (first.startsWith("fe8") || first.startsWith("fe9") || first.startsWith("fea") || first.startsWith("feb")) return t("settings.agents.localServers.addressLinkLocal");
        return host === "::1" || first.startsWith("fc") || first.startsWith("fd") ? null : t("settings.agents.localServers.addressPublic");
    }
    return null;
}

/** Whether `address` is plain http to somewhere other than this computer: what an agent says there travels unencrypted. */
export function sendsUnencrypted(address: string): boolean {
    let url: URL;
    try {
        url = new URL(address.trim());
    } catch {
        return false;
    }
    const host = url.hostname.replace(/^\[|\]$/g, "").toLowerCase();
    const here = host === "localhost" || host === "::1" || /^127\./.test(host);
    return url.protocol === "http:" && !here;
}

/** Why the draft cannot be added, or null. An empty draft has no problem to show yet. */
export function draftProblem(name: string, address: string, existing: ReadonlyArray<LocalServer>): string | null {
    if (existing.length >= MAX_LOCAL_SERVERS) return t("settings.agents.localServers.tooMany");
    if (name.trim() === "" && address.trim() === "") return null;
    return nameProblem(name.trim(), existing) ?? addressProblem(address);
}
