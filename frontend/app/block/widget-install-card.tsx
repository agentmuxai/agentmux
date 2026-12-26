// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent's request to install a widget, as a card in its own pane, docked above the composer
 * (docs/specs/SPEC_PANE_MODALS_NOT_WINDOW_MODALS_2026_11_02.md row 5, D4). Drawn from srv's own record of the
 * request (the widget's manifest and signer), never from the agent's words, and operator-only: the dock
 * marks it so an agent's UI query, click and keys never reach it. The tone, badges and notification come
 * from srv's attention event for the same pane, so the card adds no wait of its own.
 */

import { createSignal, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { promptClassOf, promptTone } from "@/app/element/ui/prompt-class";
import { PromptHeader } from "@/app/element/ui/PromptFrame";
import type { PaneRequestProps } from "@/app/store/pane-requests";
import type { WidgetInstallRequest } from "@/app/store/rpc-api/widgets";
import { installLabel, WidgetApprovalDetails } from "@/app/view/settings/sections/widget-approval-details";
import "./widget-install-card.scss";
import { t } from "@/app/i18n/i18n";

/** Both versions of an update; one number with "new files" when only the files changed. */
function versionsOf(r: WidgetInstallRequest): string {
    return r.installed_version === r.version
        ? t("widgetInstall.sameVersion", { version: r.version })
        : t("widgetInstall.versions", { from: r.installed_version ?? "", to: r.version });
}

/**
 * The prompt's sentence: who wants to install or update what, or where a request no agent made comes from.
 * A request that would replace an approved version says so and names both, however it came.
 */
export function installTitle(r: WidgetInstallRequest): string {
    const { agent, name } = r;
    if (r.source) {
        const title = r.source === "catalog" ? t("widgetInstall.titleCatalog", { name }) : t("widgetInstall.titleWaiting", { name });
        return r.installed_version ? t("widgetInstall.withVersions", { title, versions: versionsOf(r) }) : title;
    }
    return r.installed_version
        ? t("widgetInstall.titleUpdate", { agent, name, versions: versionsOf(r) })
        : t("widgetInstall.title", { agent, name });
}

export function approveLabel(r: WidgetInstallRequest): string {
    return r.installed_version ? installLabel(r, t("settingsWidgetApproval.update")) : installLabel(r);
}

export function denyLabel(r: WidgetInstallRequest): string {
    return r.installed_version ? t("widgetInstall.denyUpdate") : t("widgetInstall.deny");
}

/** What the title doesn't say: whoever offered an update before a restart, an agent included, isn't known any more. */
export function InstallNote(props: { request: WidgetInstallRequest }): JSX.Element {
    return props.request.source === "waiting" ? <p>{t("widgetInstall.waitingNote")}</p> : null;
}

export function WidgetInstallCard(props: { request: WidgetInstallRequest; decide: (approve: boolean) => Promise<void> } & PaneRequestProps): JSX.Element {
    const r = props.request;
    // A widget signed by a different key than the publisher's usual one widens what the person trusts: a Confirm; otherwise an Allow.
    const cls = promptClassOf(r.signature?.state === "key_changed" ? "widget.install.key-changed" : "widget.install");
    const [error, setError] = createSignal<string | null>(null);
    const answer = async (approve: boolean) => {
        try {
            await props.decide(approve);
            props.close();
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        }
    };
    return (
        <section class="widget-install-card" data-prompt-class={cls} aria-label={installTitle(r)}>
            <PromptHeader class={cls} />
            <h3 class="widget-install-card-title">
                {installTitle(r)}
            </h3>
            <div class="widget-install-card-body">
                <InstallNote request={r} />
                <WidgetApprovalDetails pkg={r} />
                {error() && (
                    <div class="settings-config-error" role="alert">
                        {error()}
                    </div>
                )}
            </div>
            <div class="widget-install-card-actions">
                <Button onClick={() => answer(false)}>{denyLabel(r)}</Button>
                <Button tone={promptTone(cls)} onClick={() => answer(true)}>
                    {approveLabel(r)}
                </Button>
            </div>
        </section>
    );
}
