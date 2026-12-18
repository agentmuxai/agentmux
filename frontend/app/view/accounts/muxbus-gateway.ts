// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Which AgentMux Cloud gateway this install uses (`cloud:gateway`), as the status bar and Settings say it. The gateway is
 * what srv started with; a change in the setting applies the next time AgentMux starts. Production says nothing (the
 * ordinary case); any other gateway is always named, so a person sees where their sign-in and messages go.
 */

import type { MuxBusGatewayStatus } from "@/types/rpc/MuxBusGatewayStatus";
import { t } from "@/app/i18n/i18n";

/** What the status bar shows for the gateway, or null when there is nothing to say (production, nothing pending). */
export interface GatewayNotice {
    label: string;
    tip: string;
    /** The setting is not a gateway, or names another one than the one in use: worth a look. */
    warn: boolean;
}

/** The text of a gateway's source in a sentence: "set in Settings", "the environment variable", "the default". */
export function gatewaySourceText(source: string): string {
    if (source === "setting") return t("muxbusGateway.sourceSetting");
    if (source === "environment variable") return t("muxbusGateway.sourceEnv");
    return t("muxbusGateway.sourceDefault");
}

/** Whether the instance's Cloud gateway is not production (staging, or a custom one): its pill is yellow. */
export function isOffProduction(gateway: MuxBusGatewayStatus | undefined): boolean {
    return !!gateway && gateway.label !== "production";
}

/** `muxbus.status().loginState` of a channel signed out because its cloud state belongs to another gateway. */
export const OTHER_GATEWAY_STATE = "other_gateway";

/**
 * `signedOut`: the channel's cloud sign-in belongs to another gateway than `cloud:gateway` names, so it starts signed out of the
 * cloud; `reason` (from `muxbus.status().loginError`) says what to do. That is always worth a look, whatever the gateway is.
 */
export function gatewayNotice(gateway: MuxBusGatewayStatus | undefined, signedOut?: { reason?: string }): GatewayNotice | null {
    if (signedOut && gateway) {
        return { label: t("muxbusGateway.otherGatewayLabel"), tip: signedOut.reason || t("muxbusGateway.otherGatewayTip", { label: gateway.label }), warn: true };
    }
    if (!gateway) return null;
    const pending = gateway.pendingRestart ? ` ${t("muxbusGateway.pending")}` : "";
    if (gateway.refused) {
        return {
            label: t("muxbusGateway.refusedLabel"),
            tip: t("muxbusGateway.refusedTip", { reason: gateway.refused, label: gateway.label }),
            warn: true,
        };
    }
    if (gateway.label !== "production") {
        return {
            label: t("muxbusGateway.otherLabel", { label: gateway.label }),
            tip: t("muxbusGateway.otherTip", { label: gateway.label, source: gatewaySourceText(gateway.source), base: gateway.base, pending }),
            warn: gateway.pendingRestart,
        };
    }
    if (gateway.pendingRestart) {
        return {
            label: t("muxbusGateway.restartLabel"),
            tip: t("muxbusGateway.restartTip", { pending }),
            warn: true,
        };
    }
    return null;
}

/** The line under the setting: the gateway in use, where it came from, and what is waiting for a restart. */
export function gatewayLine(gateway: MuxBusGatewayStatus | undefined): string {
    if (!gateway) return t("kanban.drawer.loading");
    const base = t("muxbusGateway.inUse", { label: gateway.label, source: gatewaySourceText(gateway.source) });
    if (gateway.refused) return `${base} ${t("muxbusGateway.lineRefused", { reason: gateway.refused })}`;
    if (gateway.pendingRestart) return `${base} ${t("muxbusGateway.linePending")}`;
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
        return t("muxbusGateway.badAddress");
    }
    if (url.protocol !== "https:") return t("muxbusGateway.notHttps");
    if (url.username !== "" || url.password !== "") return t("muxbusGateway.hasUser");
    if (url.port !== "") return t("muxbusGateway.hasPort");
    if (url.hostname.startsWith("[") || /^\d+\.\d+\.\d+\.\d+$/.test(url.hostname)) return t("muxbusGateway.isIp");
    if (url.search !== "" || url.hash !== "" || !["", "/"].includes(url.pathname)) return t("muxbusGateway.hasPath");
    return null;
}
