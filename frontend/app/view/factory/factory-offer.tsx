// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The first-run factory card and the always-reachable type list
// (SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md §5).
// The card is inline. It is never a dialog. A pick reports only the template id.
//
// reactive-coverage: one-shot the open agent panes are read when the offer mounts, after Start, and when a type is picked.

import { createEffect, createSignal, onCleanup, onMount, Show } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { atoms } from "@/app/store/global";
import { getSettingPref } from "@/app/store/ui-pref";

import {
    factoryOfferTarget,
    factoryOfferReachVisible,
    factoryOfferVisible,
    FACTORY_DOCS_URL,
    chooseFactoryOffer,
    openFactoryOfferDocs,
    persistFactoryOfferDismiss,
    sendFactoryOffer,
    startFactoryOfferAgent,
} from "./factory-offer-state";
import { FactoryTemplateOptions, useFactoryTemplates, type FactoryTemplateOption } from "./factory-templates";

import "./factory-offer.scss";

/** The open agent pane that can take the brief, or stopped when none is running. */
function useFactoryOfferAgent() {
    const [status, setStatus] = createSignal<"ready" | "stopped" | "unknown">("unknown");
    const [blockId, setBlockId] = createSignal<string | null>(null);
    const refresh = (): Promise<{ status: "ready" | "stopped"; blockId: string | null }> =>
        Promise.resolve()
            .then(() => RpcApi.AgentOpenPanesCommand(TabRpcClient, {}))
            .then((res) => {
                const target = factoryOfferTarget(res.panes, atoms.activeTabId());
                setBlockId(target.blockId);
                setStatus(target.status);
                return target;
            })
            .catch(() => {
                setBlockId(null);
                setStatus("stopped");
                return { status: "stopped" as const, blockId: null };
            });
    onMount(() => {
        void refresh();
    });
    return { status, blockId, refresh };
}

/** The type list, shared by the one-time card and the always-reachable places. */
function FactoryOfferTypes(props: { templates: FactoryTemplateOption[]; failed: boolean; onPick: (id: string) => void }) {
    return (
        <Show when={props.failed} fallback={
            <div class="factory-offer__types">
                <FactoryTemplateOptions templates={props.templates} onPick={(id) => props.onPick(id)} />
            </div>
        }>
            <p class="factory-offer__error">{t("factory.templatesFailed")}</p>
        </Show>
    );
}

/** Inline offer. `card` is the one-time card. `reach` is the empty state and the palette place. */
/** Below this pane height (CSS px) the offer drops its explanatory line so its controls fit in 60%. */
export const COMPACT_OFFER_PANE_HEIGHT = 280;
/** Below this height (CSS px) the type list has less than one useful row and the offer goes compact. */
export const COMPACT_OFFER_MIN_LIST_HEIGHT = 48;

export function FactoryOfferCard(props: {
    mode: "card" | "reach";
    templates: FactoryTemplateOption[];
    failed: boolean;
    agent: "ready" | "stopped" | "unknown";
    onPick: (id: string) => void;
    onDismiss: () => void;
    onStart: () => void;
    onDocs: () => void;
    sendError?: boolean;
}) {
    const [compact, setCompact] = createSignal(false);
    let root: HTMLElement | undefined;
    let paneHeight = 0;
    // Compact when the pane is short, or when the title/line/notice/links would leave the list no
    // room (e.g. a 168px pane at 200% zoom, where the wrapped line alone fills the 60% cap).
    const update = () => {
        const parent = root?.parentElement;
        if (!parent || !root) return;
        const height = paneHeight > 0 ? paneHeight : parent.clientHeight;
        const short = height > 0 && height < COMPACT_OFFER_PANE_HEIGHT;
        let tight = false;
        if (!short && root.clientHeight > 0) {
            const alreadyCompact = root.hasAttribute("data-compact");
            if (alreadyCompact) root.removeAttribute("data-compact");
            const list = root.querySelector<HTMLElement>(".factory-offer__types");
            const hasList = root.querySelector(".factory-template-options") !== null;
            tight =
                root.scrollHeight > root.clientHeight + 1 ||
                root.scrollWidth > root.clientWidth + 1 ||
                (hasList && list !== null && list.clientHeight < COMPACT_OFFER_MIN_LIST_HEIGHT);
            if (alreadyCompact) root.setAttribute("data-compact", "true");
        }
        setCompact(short || tight);
    };
    onMount(() => {
        const parent = root?.parentElement;
        if (!parent) return;
        update();
        if (typeof ResizeObserver === "undefined") return;
        const observer = new ResizeObserver((entries) => {
            paneHeight = entries[0]?.contentRect.height ?? parent.clientHeight;
            update();
        });
        observer.observe(parent);
        onCleanup(() => observer.disconnect());
    });
    createEffect(() => {
        props.templates;
        props.failed;
        props.agent;
        props.mode;
        props.sendError;
        update();
    });
    return (
        <section
            ref={root}
            class="factory-offer"
            data-agent={props.agent}
            data-mode={props.mode}
            data-compact={compact() ? "true" : undefined}
            aria-label={t("factory.offer.title")}
        >
            <Show when={props.mode === "card"}>
                <h3 class="factory-offer__title">{t("factory.offer.title")}</h3>
                <p class="factory-offer__line">{t("factory.offer.line")}</p>
            </Show>
            <FactoryOfferTypes templates={props.templates} failed={props.failed} onPick={props.onPick} />
            <Show when={props.sendError}>
                <p class="factory-offer__error" role="alert">{t("factory.offer.sendFailed")}</p>
            </Show>
            <Show when={props.agent === "stopped"}>
                <p class="factory-offer__stopped">{t("factory.offer.stopped")}</p>
                <Button variant="link" onClick={() => props.onStart()}>
                    {t("factory.offer.start")}
                </Button>
            </Show>
            <Show when={props.mode === "card"}>
                <div class="factory-offer__links">
                    <a class="factory-offer__docs" href={FACTORY_DOCS_URL} onClick={(event) => { event.preventDefault(); props.onDocs(); }}>
                        {t("factory.offer.docs")}
                    </a>
                    <Button variant="link" onClick={() => props.onDismiss()}>
                        {t("factory.offer.notNow")}
                    </Button>
                </div>
            </Show>
        </section>
    );
}

/** Loads the types and the agent, then renders the card or the reachable list. */
export function FactoryOfferLive(props: { mode: "card" | "reach" }) {
    const { templates, failed } = useFactoryTemplates();
    const agent = useFactoryOfferAgent();
    const [sendError, setSendError] = createSignal(false);
    const pick = (id: string) => {
        setSendError(false);
        void agent.refresh().then((target) => {
            if (target.status !== "ready" || target.blockId === null) return;
            return sendFactoryOffer(target.blockId, id).then(
                () => {
                    if (props.mode === "card") chooseFactoryOffer();
                },
                () => setSendError(true),
            );
        });
    };
    return (
        <FactoryOfferCard
            mode={props.mode}
            templates={templates()}
            failed={failed()}
            agent={agent.status()}
            sendError={sendError()}
            onPick={pick}
            onDismiss={() => void persistFactoryOfferDismiss()}
            onStart={() => {
                void startFactoryOfferAgent().then(
                    () => agent.refresh(),
                    () => undefined,
                );
            }}
            onDocs={() => void openFactoryOfferDocs()}
        />
    );
}

/** The one-time card, at the top of the Kanban and the new-tab surface. Hidden once dismissed or chosen. */
export function FactoryOfferSlot() {
    const stored = () => getSettingPref("factory:offer", () => undefined);
    return (
        <Show when={factoryOfferVisible(stored())}>
            <FactoryOfferLive mode="card" />
        </Show>
    );
}

/** The Factory pane's empty state, and the palette's "Set up a factory" place. */
export function FactoryOfferReach(props: { ledger: { factory?: unknown } | null; creating: boolean; forced: boolean }) {
    return (
        <Show when={factoryOfferReachVisible(props)}>
            <FactoryOfferLive mode="reach" />
        </Show>
    );
}
