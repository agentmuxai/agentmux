// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// "Save to Vault?" for a sign-in the page sent
// (docs/specs/SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §5.2): a band
// under the nav bar, below any attention banner. srv writes it to the block's
// `browser:signin_offer` meta with only the exact origin and the masked user name,
// so a page can't make the question say anything else.

import { createMemo, createRenderEffect, createSignal, on, onCleanup, Show, type JSX } from "solid-js";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { agentDisplayName, followAgentNames } from "@/app/store/agent-names";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { readSigninOffer, readSigninPending, signinOfferQuestion, signinPendingText } from "./browser-signin-offer-model";

/** How long a strip's buttons take no click after it came up, so a click meant for the one before it doesn't answer it. */
export const SETTLE_MS = 600;

export function BrowserSigninOffer(props: {
    blockId: string;
    meta: () => Record<string, unknown> | undefined;
    /** An attention banner is up: it comes first, and the offer waits. */
    covered: () => boolean;
}): JSX.Element {
    const offer = createMemo(() => readSigninOffer(props.meta()));
    const [error, setError] = createSignal<string | null>(null);
    // Memos, so that another update of the pane (its title, say) starts neither of these again.
    const offerId = createMemo(() => offer()?.id);
    const covered = createMemo(() => props.covered());
    let upSince = 0;
    createRenderEffect(on([offerId, covered], () => (upSince = performance.now())));
    // Why an answer failed is about the question it was for.
    createRenderEffect(on(offerId, () => setError(null)));
    const answer = (id: string, answer: "save" | "never" | "not_now" | "undo") => {
        if (performance.now() - upSince < SETTLE_MS) return;
        setError(null);
        RpcApi.SigninOfferAnswerCommand(TabRpcClient, { block_id: props.blockId, id, answer }).catch((e) =>
            setError(e instanceof Error ? e.message : String(e))
        );
    };
    return (
        <Show when={!props.covered() && offer()}>
            {(o) => (
                <div class="browser-signin-offer" role="region" aria-label={o().saved ? t("browser.signinOffer.savedLabel") : t("browserSigninOffer.label")} data-operator-only="">
                    <i class="fa-solid fa-key" aria-hidden="true" />
                    <span class="browser-signin-offer-question">{signinOfferQuestion(o())}</span>
                    <div class="browser-signin-offer-actions">
                        <Show
                            when={o().saved}
                            fallback={
                                <>
                                    <Button density="compact" tone="accent" onClick={() => answer(o().id, "save")}>
                                        {o().update ? t("browserSigninOffer.update") : t("browserSigninOffer.save")}
                                    </Button>
                                    <Show when={!o().unconfirmed}>
                                        <Button density="compact" onClick={() => answer(o().id, "never")}>
                                            {t("browserSigninOffer.never")}
                                        </Button>
                                    </Show>
                                    <Button density="compact" tone="quiet" onClick={() => answer(o().id, "not_now")}>
                                        {o().unconfirmed && o().update ? t("browserSigninOffer.keepSaved") : t("browserSigninOffer.notNow")}
                                    </Button>
                                </>
                            }
                        >
                            <Button density="compact" tone="accent" onClick={() => answer(o().id, "undo")}>
                                {t("browser.signinOffer.undo")}
                            </Button>
                            <Button density="compact" onClick={() => answer(o().id, "never")}>
                                {t("browser.signinOffer.dontSave")}
                            </Button>
                            <Button density="compact" tone="quiet" onClick={() => answer(o().id, "not_now")}>
                                {t("browser.signinOffer.ok")}
                            </Button>
                        </Show>
                    </div>
                    <Show when={error()}>
                        <div class="browser-signin-offer-error" role="alert">
                            {error()}
                        </div>
                    </Show>
                </div>
            )}
        </Show>
    );
}

/**
 * "<agent> is signing in to <site> [Stop]": shown for 5 seconds before a sign-in
 * the person said "Always" to is typed (§5.3). It comes before an attention
 * banner's turn, since it is over in seconds and Stop has to be reachable.
 */
export function BrowserSigninPending(props: { blockId: string; meta: () => Record<string, unknown> | undefined }): JSX.Element {
    const pending = createMemo(() => readSigninPending(props.meta()));
    followAgentNames();
    const [now, setNow] = createSignal(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 250);
    onCleanup(() => clearInterval(timer));
    const [error, setError] = createSignal<string | null>(null);
    const stop = (id: string) => {
        setError(null);
        RpcApi.SigninStopCommand(TabRpcClient, { block_id: props.blockId, id }).catch((e) => setError(e instanceof Error ? e.message : String(e)));
    };
    return (
        <Show when={pending()}>
            {(p) => (
                <div class="browser-signin-offer browser-signin-pending" role="alert" aria-label={t("browserSigninOffer.pendingAria")} data-operator-only="">
                    <i class="fa-solid fa-key" aria-hidden="true" />
                    <span class="browser-signin-offer-question">{signinPendingText({ ...p(), agent: agentDisplayName(p().agent) }, now())}</span>
                    <div class="browser-signin-offer-actions">
                        <Button density="compact" tone="danger" onClick={() => stop(p().id)}>
                            {t("browser.driven.stop")}
                        </Button>
                    </div>
                    <Show when={error()}>
                        <div class="browser-signin-offer-error" role="alert">
                            {error()}
                        </div>
                    </Show>
                </div>
            )}
        </Show>
    );
}
