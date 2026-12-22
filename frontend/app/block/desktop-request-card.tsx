// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent's request to drive a native app, as a card in its own pane, docked above the composer
 * (docs/specs/SPEC_PANE_MODALS_NOT_WINDOW_MODALS_2026_11_02.md row 4, D4). Drawn from srv's own record of
 * the request (the agent, the app and its window), never from the agent's words, and operator-only: the
 * dock marks it so an agent's UI query, click and keys never reach it. Closing the pane with it open is a No
 * (the caller's `onGone`). The tone, badges and notification come from srv's attention event for the same
 * pane, so the card adds no wait of its own.
 */

import { createSignal, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { promptClassOf, promptTone } from "@/app/element/ui/prompt-class";
import { PromptHeader } from "@/app/element/ui/PromptFrame";
import { t } from "@/app/i18n/i18n";
import type { PaneRequestProps } from "@/app/store/pane-requests";
import type { DesktopRequest } from "@/types/rpc/DesktopRequest";
import "./desktop-request-card.scss";

export type DesktopChoice = "timed" | "session" | "deny";

/** Desktop control lets an agent act as the person on their machine: a Confirm. */
const CLASS = promptClassOf("desktop.request");

export function DesktopRequestCard(
    props: { request: DesktopRequest; decide: (choice: DesktopChoice) => Promise<void> } & PaneRequestProps
): JSX.Element {
    const r = props.request;
    const [error, setError] = createSignal<string | null>(null);
    const answer = async (choice: DesktopChoice) => {
        try {
            await props.decide(choice);
            props.close();
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        }
    };
    return (
        <section class="desktop-request-card" data-prompt-class={CLASS} aria-label={t("desktopRequest.title", { agent: r.agent, app: r.app })}>
            <PromptHeader class={CLASS} />
            <h3 class="desktop-request-card-title">
                {t("desktopRequest.title", { agent: r.agent, app: r.app })}
            </h3>
            <div class="desktop-request-card-body">
                {r.title ? <p class="desktop-request-window">{t("desktopRequest.window", { title: r.title })}</p> : null}
                <p class="desktop-request-note">
                    {t("desktopRequest.note")}
                </p>
                {error() && (
                    <div class="settings-config-error" role="alert">
                        {error()}
                    </div>
                )}
            </div>
            <div class="desktop-request-card-actions">
                <Button onClick={() => answer("deny")}>{t("desktopRequest.deny")}</Button>
                <Button onClick={() => answer("session")}>{t("desktopRequest.session")}</Button>
                <Button tone={promptTone(CLASS)} onClick={() => answer("timed")}>
                    {t("desktopRequest.timed", { minutes: r.grant_minutes })}
                </Button>
            </div>
        </section>
    );
}
