// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Which AgentMux Cloud gateway this install uses (`cloud:gateway`), as the status bar and Settings say it. The gateway is
 * what srv started with; a change in the setting applies the next time AgentMux starts. Production says nothing (the
 * ordinary case); any other gateway is always named, so a person sees where their sign-in and messages go.
 */

import type { MuxBusGatewayStatus } from "@/types/rpc/MuxBusGatewayStatus";

/** What the status bar shows for the gateway, or null when there is nothing to say (production, nothing pending). */
export interface GatewayNotice {
    label: string;
    tip: string;
    /** The setting is not a gateway, or names another one than the one in use: worth a look. */
    warn: boolean;
}

/** The text of a gateway's source in a sentence: "set in Settings", "the environment variable", "the default". */
export function gatewaySourceText(source: string): string {
    if (source === "setting") return "set in Settings";
    if (source === "environment variable") return "set by an environment variable, which wins over Settings";
    return "the default";
}

export function gatewayNotice(gateway: MuxBusGatewayStatus | undefined): GatewayNotice | null {
    if (!gateway) return null;
    const pending = gateway.pendingRestart ? " Settings names another gateway: it applies when AgentMux starts again." : "";
    if (gateway.refused) {
        return {
            label: "Cloud gateway setting refused",
            tip: `The cloud:gateway setting is not used (${gateway.refused}). AgentMux Cloud is ${gateway.label}.`,
            warn: true,
        };
    }
    if (gateway.label !== "production") {
        return {
            label: `Cloud: ${gateway.label}`,
            tip: `AgentMux Cloud gateway: ${gateway.label} (${gatewaySourceText(gateway.source)}). Sign-in and messages go to ${gateway.base}.${pending}`,
            warn: gateway.pendingRestart,
        };
    }
    if (gateway.pendingRestart) {
        return {
            label: "Cloud gateway changes on restart",
            tip: `AgentMux Cloud is production now.${pending}`,
            warn: true,
        };
    }
    return null;
}

/** The line under the setting: the gateway in use, where it came from, and what is waiting for a restart. */
export function gatewayLine(gateway: MuxBusGatewayStatus | undefined): string {
    if (!gateway) return "Loading…";
    const base = `In use: ${gateway.label} (${gatewaySourceText(gateway.source)}).`;
    if (gateway.refused) return `${base} The setting is not used: ${gateway.refused}.`;
    if (gateway.pendingRestart) return `${base} The setting names another gateway: it applies when AgentMux starts again.`;
    return base;
}

/** What the person typed, as the setting's value: production is the absent key, so it clears the setting. */
export function gatewaySettingValue(text: string): string | null {
    const value = text.trim();
    return value === "" || value.toLowerCase() === "production" ? null : value;
}

/** Whether the typed text can be a gateway at all: production, staging, or an https address with no port or path. */
export function gatewayTextProblem(text: string): string | null {
    const value = text.trim();
    if (value === "" || ["production", "staging"].includes(value.toLowerCase())) return null;
    let url: URL;
    try {
        url = new URL(value);
    } catch {
        return "Use production, staging or an https address such as https://gateway.example.org.";
    }
    if (url.protocol !== "https:") return "A gateway of your own must be an https address.";
    if (url.username !== "" || url.password !== "") return "The address has no user name or password in it.";
    if (url.port !== "") return "The address is a host name without a port.";
    if (url.hostname.startsWith("[") || /^\d+\.\d+\.\d+\.\d+$/.test(url.hostname)) return "The address names a host, not an IP address.";
    if (url.search !== "" || url.hash !== "" || !["", "/"].includes(url.pathname)) return "The address is only the host: no path, query or fragment.";
    return null;
}
