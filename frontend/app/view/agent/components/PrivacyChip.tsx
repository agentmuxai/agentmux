// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * "Limited": the mark on an agent whose provider or route the person trusts less (SPEC_PRIVACY_LEVEL_PER_PROVIDER, section
 * 4). Nothing for any other agent: the common case stays quiet. The hover names the cause, so the person knows which
 * setting to change (Settings › Advanced › Privacy level).
 */
import { Show, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { settingsAtom } from "@/app/store/global";
import { Tag } from "../../../element/ui/Tag";
import { PRIVACY_SUBJECTS } from "../../settings/sections/privacy-settings";
import { agentPrivacy, routeLevel } from "../privacy-level";

export interface PrivacyChipProps {
    /** The agent's provider id (`claude`, `dsh`, ...). */
    provider: string | undefined;
    /** The pane's block meta, whose `agent:route_model` names the route the agent runs on. */
    meta: Record<string, any> | undefined | null;
}

const routeOf = (meta: PrivacyChipProps["meta"]): string | null => {
    const route = meta?.["agent:route_model"]?.route;
    return typeof route === "string" && route !== "" ? route : null;
};

/** The name the Privacy level rows give a route or a harness, so the hover reads as the setting does; the id when it has none. */
function nameOf(kind: "route" | "provider", id: string): string {
    return PRIVACY_SUBJECTS.find((subject) => subject.kind === kind && subject.id === id)?.entry.label ?? id;
}

/** Why the agent is limited: its route when that is what is limited, else its provider. */
function cause(settings: Record<string, unknown>, provider: string, route: string | null): string {
    if (route && routeLevel(settings, route) === "limited") return t("agent.privacy.cause.route", { route: nameOf("route", route) });
    return t("agent.privacy.cause.provider", { provider: nameOf("provider", provider) });
}

export function PrivacyChip(props: PrivacyChipProps): JSX.Element {
    const settings = () => (settingsAtom() ?? {}) as Record<string, unknown>;
    const limited = () => !!props.provider && agentPrivacy(settings(), props.provider, routeOf(props.meta)) === "limited";
    return (
        <Show when={limited()}>
            <div class="privacy-chip-line">
                <Tag tone="neutral" title={`${t("agent.privacy.limited.hint")} ${cause(settings(), props.provider!, routeOf(props.meta))}`}>
                    <span data-testid="privacy-chip">{t("agent.privacy.limited.label")}</span>
                </Tag>
            </div>
        </Show>
    );
}
PrivacyChip.displayName = "PrivacyChip";
