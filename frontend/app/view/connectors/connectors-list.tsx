// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Connectors' list (docs/specs/SPEC_CONNECTORS_ONE_LIST_2026_11_19.md): one card per connector, Connected first, then
// Available. The cards reflow with the pane's width: one column when thin, up to four when wide (§4.7). A card that is not
// connected has Connect, which opens the add section under its row of cards; a connected one opens its accounts there and
// keeps its Connect, to add another account (§4.10).
// It replaces the Accounts section's two lists, the add gallery and the Connected cards. Its section id stays `accounts`.

import { createEffect, createUniqueId, on, Show, type Accessor, type JSX } from "solid-js";

import { holdPlace, markPlace } from "@/app/deeplinks/place-mark";
import type { ConnectorsSection } from "@/app/store/section-panes";
import { afterTwoFrames } from "@/app/util/after-two-frames";
import type { SectionPaneModel } from "@/app/view/section-pane/section-pane";
import { releasePaneFocus } from "@/util/link-focus";

import { Button, CardGrid, EmptyState, FilterInput, SectionHeader } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { AddAccountSection } from "@/app/view/accounts/AddAccountSection";
import { OtherAgentsSection } from "@/app/view/accounts/OtherAgentsSection";
import { AccountForm } from "@/app/view/identity/identity-account-form";
import { AccountDeleteNotice } from "@/app/view/identity/identity-accounts-tab";
import { refreshAccountCache } from "@/app/view/identity/identity-model";
import { ConnectorCard } from "./connector-card";
import { ConnectorDetails } from "./connector-details";
import type { ConnectorEntry } from "./connector-entries";
import { useConnectorsState, type ConnectorsState } from "./connectors-state";
import { linkTarget } from "./google-tile";
import "@/app/view/identity/identity-view.scss";

/** At most this many columns, each at most this wide, however wide the pane is (§4.7). */
const MAX_COLUMNS = 4;
const MAX_CARD_WIDTH = 380;
/** A card's own minimum: a column is never narrower, so the pane drops a column instead. */
const MIN_CARD_WIDTH = 270;

/** One group of cards (Connected or Available): its heading and its grid, which opens the details under a card's row. */
function Group(props: {
    s: ConnectorsState;
    title: string;
    detailId: string;
    items: Accessor<ConnectorEntry[]>;
    renderDetail: (e: ConnectorEntry) => JSX.Element;
}): JSX.Element {
    const s = props.s;
    return (
        <Show when={props.items().length > 0}>
            <SectionHeader variant="group" class="accounts-connected-heading" title={props.title} />
            <CardGrid
                class="connectors-grid"
                ariaLabel={props.title}
                items={props.items()}
                keyOf={(e) => e.key}
                minCardWidth={MIN_CARD_WIDTH}
                maxColumns={MAX_COLUMNS}
                maxCardWidth={MAX_CARD_WIDTH}
                // Every group gets the open card, and shows its details only if it holds that card. So the key changes
                // when a card is opened or closed, not when a filter or a refresh takes the card off the list and back.
                selectedKey={s.openKey()}
                detailId={props.detailId}
                detailLabel={(e) => t("connectors.detailsLabel", { name: e.name })}
                focusDetails
                onClose={s.close}
                renderCard={(e) => (
                    <ConnectorCard
                        entry={e}
                        open={s.openKey() === e.key}
                        flash={s.flash().has(e.key)}
                        adding={s.openKey() === e.key && s.adding()}
                        detailId={props.detailId}
                        onToggle={() => s.toggle(e)}
                        onConnect={() => s.connect(e)}
                        onReconnect={() => s.reconnect(e)}
                    />
                )}
                renderDetail={props.renderDetail}
            />
        </Show>
    );
}

/**
 * A link's card (`connectors:card`, SPEC_DEEP_LINK_FOCUS_2026_11_30.md step 6): scrolled to and marked as a link's
 * place, holding the pane's default focus so the filter does not take the caret. A person's own open selects it, so its
 * details open and take the focus as a click would; an agent's leaves the details closed, and moves no focus. A key no
 * card has leaves the pane as it is (the resolver says the place is missing).
 */
function showLinkedCard(s: ConnectorsState, pane: SectionPaneModel<ConnectorsSection>): void {
    createEffect(
        on(() => pane.meta()?.["connectors:card"], (key) => {
            if (typeof key !== "string" || !key) return;
            const person = pane.meta()?.["deeplink:focus"] === true;
            pane.setMeta({ "connectors:card": null, "deeplink:focus": null });
            // The accounts decide the card's group (Connected or Available): shown once they are read. AgentMux's is
            // decided by its sign-in: opened before that is read, it would close again when the connection showed up.
            const signIn = linkTarget(key).key === "agentmux" ? s.muxbus.refresh() : undefined;
            void Promise.all([refreshAccountCache(), signIn]).then(() => showCard(s, pane, key, person));
        })
    );
}

/** The card `key` shown as a link's place, once the list reflects the accounts (see showLinkedCard). */
function showCard(s: ConnectorsState, pane: SectionPaneModel<ConnectorsSection>, key: string, person: boolean): void {
    const target = linkTarget(key);
    const entry = s.entryOf(target.key);
    if (!entry) return releasePaneFocus(pane.blockId);
    s.setFilter("");
    if (person && s.openKey() !== target.key) s.toggle(entry);
    if (person && target.row) s.linkRow(target.row);
    // After the grid has laid the card out and, for a person's open, focused its details.
    afterTwoFrames(() => {
        const root = document.querySelector<HTMLElement>(`[data-blockid="${CSS.escape(pane.blockId)}"]`);
        const card = root?.querySelector<HTMLElement>(`[data-connector="${CSS.escape(target.key)}"]`);
        if (!card) return releasePaneFocus(pane.blockId);
        markPlace(card);
        const details = person ? card.closest(".ui-card-grid")?.querySelector<HTMLElement>(".ui-card-detail") : null;
        if (details) holdPlace(details);
    });
}

export function ConnectorsList(props: { pane?: SectionPaneModel<ConnectorsSection> }): JSX.Element {
    const s = useConnectorsState();
    if (props.pane) showLinkedCard(s, props.pane);
    // Panel ids are per pane: two Connectors panes in one window must not share an id (aria-controls points at it).
    const uid = createUniqueId();
    // The agents that sign in inside their own pane have no Connect: they end the list, under their own heading (§4.2).
    const withConnect = () => s.available().filter((e) => e.control !== "howto");
    const ownPane = () => s.available().filter((e) => e.control === "howto");
    const renderAdd = (e: ConnectorEntry) => (
        <AddAccountSection
            tile={e.tile}
            name={e.name}
            model={s.model}
            muxbus={s.muxbus}
            onClose={s.close}
            link={s.link}
        />
    );
    return (
        <div class="identity-view accounts-manager">
            <div class="identity-body accounts-manager-body">
                <section class="ui-card-section ui-density-compact connectors-section" aria-label={t("connectors.title")}>
                    <SectionHeader title={t("connectors.title")} count={s.connectedCount() > 0 ? s.connectedCount() : undefined}>
                        <FilterInput
                            class="ui-card-section-filter"
                            placeholder={t("connectors.filter")}
                            value={s.filter()}
                            onInput={s.setFilter}
                        />
                    </SectionHeader>

                    <AccountDeleteNotice model={s.model} />

                    <Group
                        s={s}
                        title={t("connectors.group.connected")}
                        detailId={`connectors-${uid}-connected`}
                        items={s.connected}
                        renderDetail={(e) => (
                            <ConnectorDetails
                                entry={() => s.entryOf(e.key) ?? e}
                                model={s.model}
                                muxbus={s.muxbus}
                                usedBy={s.usedBy}
                                adding={s.adding}
                                setAdding={s.setAdding}
                                openRows={s.openRows}
                                openRow={s.openRow}
                                toggleRow={s.toggleRow}
                                openTile={s.show}
                                openAssistants={() => props.pane?.selectSection("assistants")}
                                onScreen={() => !props.pane || props.pane.sectionAtom() === "accounts"}
                            />
                        )}
                    />
                    <Group
                        s={s}
                        title={t("connectors.group.available")}
                        detailId={`connectors-${uid}-available`}
                        items={withConnect}
                        renderDetail={renderAdd}
                    />
                    <Group
                        s={s}
                        title={t("connectors.group.ownPane")}
                        detailId={`connectors-${uid}-own-pane`}
                        items={ownPane}
                        renderDetail={renderAdd}
                    />
                    <OtherAgentsSection />
                    <Show when={s.filter() && s.shownCount() === 0}>
                        <EmptyState>{t("connectors.noMatch", { query: s.filter() })}</EmptyState>
                    </Show>

                    <p class="connectors-foot">
                        {t("connectors.foot.prompt")}{" "}
                        <Button variant="link" onClick={s.openCustom}>
                            {t("connectors.foot.custom")}
                        </Button>
                    </p>
                </section>
            </div>

            {/* Deleting an account asks in a panel under its row (connector-details.tsx), not over the pane. */}

            {/* Editing an account is the pane's form; adding one opens in the add section. */}
            <Show when={s.model.formOpenAtom() && s.model.editingAccountAtom()}>
                <AccountForm model={s.model} />
            </Show>
        </div>
    );
}

ConnectorsList.displayName = "ConnectorsList";
