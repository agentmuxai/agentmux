// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * FreeStartGuide: for a provider with a free sign-in route, the one link to its
 * sign-up page and then what to do after it, with the limits and catches the
 * Free tag's tooltip carries and the day they were checked
 * (docs/specs/SPEC_PROVIDER_CARD_TAGS_FREE_LOCAL_2026_10_29.md §7, route A).
 * It opens the page in the system browser, never a pane here: Google and others
 * refuse a sign-in inside an embedded browser. The sign-in itself is the
 * existing launch login, so nothing here asks for a key or a password.
 *
 * A guide whose usual path is an account the person already has (`titleKey`
 * "account") stays closed. A small disclosure opens the explanation inline.
 * The free-plan guides stay open, because that box is the path.
 */

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { getApi } from "@/app/store/global";
import { For, Show, type JSX } from "solid-js";
import { freeGuideFor, type FreeGuide } from "../defaults/provider-access-model";

export interface FreeStartGuideProps {
    provider: string;
    /** The provider's display name, for the heading. */
    name: string;
    /** Replaceable in tests; the date the freshness rules read. */
    now?: () => Date;
}

function openLink(url: string): void {
    try {
        getApi().openExternal(url);
    } catch {
        /* the address stays visible as text */
    }
}

/** The explanation: heading, limits, the page to open, the steps and the day it was checked. */
function GuideBody(props: { guide: FreeGuide; name: string }): JSX.Element {
    const account = () => props.guide.titleKey === "account";
    const title = () =>
        account() ? t("freeGuide.titleAccount", { name: props.name }) : t("freeGuide.title", { name: props.name });
    return (
        <section class="agent-free-guide" data-testid="agent-free-guide" aria-label={title()}>
            <h4 class="agent-free-guide-title">{title()}</h4>
            <p class="agent-free-guide-lead">
                {props.guide.lead}. {props.guide.limits}
            </p>
            <div class="agent-free-guide-open">
                <Button
                    tone={account() ? "quiet" : "accent"}
                    density={account() ? "compact" : undefined}
                    onClick={() => openLink(props.guide.signupUrl)}
                    data-testid="agent-free-guide-open"
                >
                    {account() ? t("freeGuide.plans") : t("freeGuide.open")}
                    <span aria-hidden="true"> ↗</span>
                </Button>
            </div>
            <ol class="agent-free-guide-steps">
                <For each={props.guide.steps}>{(s) => <li>{s}</li>}</For>
            </ol>
            <Show when={props.guide.catches.length > 0}>
                <ul class="agent-free-guide-catches">
                    <For each={props.guide.catches}>{(c) => <li>{c}</li>}</For>
                </ul>
            </Show>
            <Show when={props.guide.successor}>{(s) => <p class="agent-free-guide-note">{s()}</p>}</Show>
            <p
                class="agent-free-guide-checked"
                classList={{ "agent-free-guide-checked--stale": props.guide.stale }}
                data-testid="agent-free-guide-checked"
            >
                {props.guide.checked.text}
            </p>
        </section>
    );
}

export const FreeStartGuide = (props: FreeStartGuideProps): JSX.Element => {
    const guide = () => freeGuideFor(props.provider, (props.now ?? (() => new Date()))());
    return (
        <Show when={guide()}>
            {(g) => (
                <Show when={g().titleKey === "account"} fallback={<GuideBody guide={g()} name={props.name} />}>
                    <details class="agent-free-guide-disclosure" data-testid="agent-free-guide-disclosure">
                        <summary class="agent-free-guide-disclosure-summary" data-testid="agent-free-guide-get-account">
                            {t("freeGuide.getAccount")}
                        </summary>
                        <GuideBody guide={g()} name={props.name} />
                    </details>
                </Show>
            )}
        </Show>
    );
};

FreeStartGuide.displayName = "FreeStartGuide";
