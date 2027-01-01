// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent's request for full control of mouse and keyboard, as a card in its own pane
 * (docs/specs/SPEC_DESKTOP_TAKEOVER_2026_12_31.md §3.1). Operator-only, like the app grant's card,
 * and drawn from srv's record. It is its own yes: there is no "always", "Don't allow" has the focus
 * when nothing else does, and the other button ignores the first second so a click already on its way
 * can't give the computer away.
 */

import { createSignal, onCleanup, onMount, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { promptClassOf, promptTone } from "@/app/element/ui/prompt-class";
import { PromptHeader } from "@/app/element/ui/PromptFrame";
import { t } from "@/app/i18n/i18n";
import type { PaneRequestProps } from "@/app/store/pane-requests";
import type { DesktopRequest } from "@/types/rpc/DesktopRequest";
import type { DesktopChoice } from "./desktop-request-card";
import "./desktop-request-card.scss";

const CLASS = promptClassOf("desktop.request");

/** How long the button that gives control ignores clicks. */
const ARM_MS = 1000;

export function DesktopTakeoverCard(
    props: { request: DesktopRequest; decide: (choice: DesktopChoice) => Promise<void> } & PaneRequestProps
): JSX.Element {
    const r = props.request;
    const ask = r.takeover!;
    const [error, setError] = createSignal<string | null>(null);
    const [armed, setArmed] = createSignal(false);
    let deny: HTMLDivElement | undefined;
    onMount(() => {
        if (document.activeElement === document.body) deny?.querySelector("button")?.focus();
        const timer = setTimeout(() => setArmed(true), ARM_MS);
        onCleanup(() => clearTimeout(timer));
    });
    const answer = async (choice: DesktopChoice) => {
        try {
            await props.decide(choice);
            props.close();
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        }
    };
    return (
        <section class="desktop-request-card" data-prompt-class={CLASS} aria-label={t("takeoverRequest.title", { agent: r.agent })}>
            <PromptHeader class={CLASS} />
            <h3 class="desktop-request-card-title">{t("takeoverRequest.title", { agent: r.agent })}</h3>
            <div class="desktop-request-card-body">
                {/* What the person gives up, and Esc, come first: a long reason must not push them out of view. */}
                <p class="desktop-request-note">{t("takeoverRequest.note", { minutes: ask.minutes })}</p>
                <p>{t("takeoverRequest.apps", { apps: ask.apps.join(", ") })}</p>
                <p class="desktop-request-window">{t("takeoverRequest.reason", { agent: r.agent, reason: ask.reason })}</p>
                <p class="desktop-request-note">{t("takeoverRequest.limits")}</p>
                {error() && (
                    <div class="settings-config-error" role="alert">
                        {error()}
                    </div>
                )}
            </div>
            <div class="desktop-request-card-actions" ref={deny}>
                <Button onClick={() => answer("deny")}>{t("desktopRequest.deny")}</Button>
                <Button tone={promptTone(CLASS)} disabled={!armed()} onClick={() => armed() && answer("timed")}>
                    {t("takeoverRequest.give", { minutes: ask.minutes })}
                </Button>
            </div>
        </section>
    );
}
