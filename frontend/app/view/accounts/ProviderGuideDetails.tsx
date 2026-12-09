// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The explanation under a brand's ways to connect: for each, the plans it works with, what it costs, the key's name
 * and where to make one, and when to pick it, then the vendor's pricing and limits pages. Every line is a fact from
 * provider-guide.ts and says its source on hover; a fact with no source is not drawn.
 */

import { tip } from "@/app/element/tip";
import { Button } from "@/app/element/ui";
import { openLink } from "@/app/store/global";
import { For, Show, type JSX } from "solid-js";
import { shown, sourceTip, type ConnectOption, type Fact, type ProviderGuide } from "./provider-guide";
import { t } from "@/app/i18n/i18n";
import { Rich } from "@/app/i18n/rich";

function Line(props: { label: string; fact: Fact<string> | undefined }): JSX.Element {
    return (
        <Show when={shown(props.fact)}>
            {(f) => (
                <div class="accounts-guide-line">
                    <span class="accounts-guide-label">{props.label}</span>
                    <span class="accounts-guide-value" {...tip(sourceTip(f()))}>
                        {f().value}
                    </span>
                </div>
            )}
        </Show>
    );
}

function KeyLines(props: { option: ConnectOption }): JSX.Element {
    return (
        <Show when={props.option.key}>
            {(k) => (
                <div class="accounts-guide-line">
                    <span class="accounts-guide-label">{t("providerGuide.theKey")}</span>
                    <span class="accounts-guide-value">
                        <Show
                            when={shown(k().prefix)}
                            fallback={t("providerGuide.called", { name: k().calledOnVendorSite })}
                        >
                            {(p) => (
                                <span {...tip(sourceTip(p()))}>
                                    <Rich k="providerGuide.calledStarting" params={{ name: k().calledOnVendorSite, prefix: p().value }} />
                                </span>
                            )}
                        </Show>
                        .
                        <Show when={shown(k().createAt)}>
                            {(u) => (
                                <Button density="compact" tone="quiet" icon="arrow-up-right-from-square" onClick={() => openLink(u().value)}>
                                    {t("providerGuide.makeOne")}
                                </Button>
                            )}
                        </Show>
                    </span>
                </div>
            )}
        </Show>
    );
}

function OptionDetails(props: { option: ConnectOption }): JSX.Element {
    const o = () => props.option;
    return (
        <section class="accounts-guide-option">
            <h4 class="accounts-guide-title">{o().title}</h4>
            <Line label={t("providerGuide.whatItIs")} fact={o().what} />
            <Show when={shown(o().plans)}>
                {(p) => (
                    <div class="accounts-guide-line">
                        <span class="accounts-guide-label">{t("providerGuide.worksWith")}</span>
                        <span class="accounts-guide-value" {...tip(sourceTip(p()))}>
                            {p().value.join(", ")}
                        </span>
                    </div>
                )}
            </Show>
            <Line label={t("providerGuide.also")} fact={o().plansNote} />
            <Line label={t("providerGuide.costs")} fact={o().billedAgainst} />
            <Show when={o().drives?.length}>
                <div class="accounts-guide-line">
                    <span class="accounts-guide-label">{t("providerGuide.runs")}</span>
                    <span class="accounts-guide-value">{o().drives?.join(", ")}</span>
                </div>
            </Show>
            <KeyLines option={o()} />
            <Show when={o().pickWhen}>
                {(when) => (
                    <div class="accounts-guide-line">
                        <span class="accounts-guide-label">{t("providerGuide.pickWhen")}</span>
                        <span class="accounts-guide-value">{when()}</span>
                    </div>
                )}
            </Show>
        </section>
    );
}

/** The ways to connect the person picks between (a sign-in, a key), not the ones the agent's own CLI asks for. */
const choices = (guide: ProviderGuide) => guide.options.filter((o) => o.kind !== "inside");

function Pointers(props: { guide: ProviderGuide }): JSX.Element {
    const pointers = () => props.guide.pointers.filter((p) => shown(p.url));
    return (
        <Show when={pointers().length > 0}>
            <div class="accounts-guide-pointers">
                <For each={pointers()}>
                    {(p) => (
                        <Button
                            density="compact"
                            tone="quiet"
                            icon="arrow-up-right-from-square"
                            onClick={() => openLink(p.url.value)}
                            {...tip(sourceTip(p.url))}
                        >
                            {p.label}
                        </Button>
                    )}
                </For>
            </div>
        </Show>
    );
}

/** "Which one should I pick?": the sign-in and the key side by side. Nothing for a brand with nothing to pick between. */
export function ProviderGuideDetails(props: { guide: ProviderGuide }): JSX.Element {
    return (
        <Show when={choices(props.guide).length > 0}>
            <details class="accounts-guide">
                <summary class="accounts-guide-summary">{t("providerGuide.whichOne")}</summary>
                <For each={choices(props.guide)}>{(o) => <OptionDetails option={o} />}</For>
                <Pointers guide={props.guide} />
            </details>
        </Show>
    );
}

/** What a brand's agents ask for inside the agent, in plain view above the tile's form: there is no choice to open. */
export function ProviderGuideInside(props: { guide: ProviderGuide }): JSX.Element {
    const inside = () => props.guide.options.filter((o) => o.kind === "inside");
    return (
        <Show when={inside().length > 0}>
            <div class="accounts-guide accounts-guide--inside">
                <For each={inside()}>{(o) => <OptionDetails option={o} />}</For>
                <Pointers guide={props.guide} />
            </div>
        </Show>
    );
}

ProviderGuideDetails.displayName = "ProviderGuideDetails";
