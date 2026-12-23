// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The first-run factory offer (SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md §5).
// The stored value is the whole state.

import { setSettingPref } from "@/app/store/ui-pref";

/** The docs home the "What's a factory?" link opens. */
export const FACTORY_DOCS_URL = "https://docs.agentmux.ai";

export type FactoryOfferRecord = "unseen" | "dismissed" | "chosen" | "done";

/** `unseen` (absent, empty, or the word) is the only state that shows the one-time card. */
export function factoryOfferRecord(stored: string | null | undefined): FactoryOfferRecord {
    if (stored === "chosen" || stored === "done") return stored;
    if (stored === "dismissed" || (typeof stored === "string" && stored.startsWith("dismissed@"))) return "dismissed";
    return "unseen";
}

/** The one-time card shows only while the offer has not been dismissed or chosen. */
export function factoryOfferVisible(stored: string | null | undefined): boolean {
    return factoryOfferRecord(stored) === "unseen";
}

/**
 * "Not now" records the release it was dismissed at. A later release does not show the card again:
 * any `dismissed` value, with or without a release, stays dismissed.
 */
export function factoryOfferDismissRecord(release: string | null | undefined): string {
    const rel = release?.trim() ?? "";
    return rel.length > 0 ? `dismissed@${rel}` : "dismissed";
}

/** The release string to store with a dismiss: the build label, else the version. */
export function factoryOfferRelease(about: { version?: string | null; buildLabel?: string | null } | null | undefined): string | null {
    const label = about?.buildLabel?.trim();
    if (label) return label;
    const version = about?.version?.trim();
    return version ? version : null;
}

/**
 * The Factory pane shows the types when a loaded board has no factory record, and when the palette
 * opened setup. A ledger that has not loaded is not an empty board. The create panel owns the screen
 * while it is open.
 */
export function factoryOfferReachVisible(input: { ledger: { factory?: unknown } | null; creating: boolean; forced: boolean }): boolean {
    if (input.creating) return false;
    if (input.forced) return true;
    return input.ledger != null && (input.ledger.factory ?? null) == null;
}

/** Marks the one-time card chosen. The empty state and the palette stay reachable. */
export function chooseFactoryOffer(): void {
    setSettingPref("factory:offer", "chosen");
}

/** "Not now": store dismissed, with the release when one can be read. The card does not return. */
export async function persistFactoryOfferDismiss(): Promise<void> {
    let release: string | null = null;
    try {
        const { getApi } = await import("@/util/app-api");
        release = factoryOfferRelease(getApi().getAboutModalDetails?.() ?? null);
    } catch {
        release = null;
    }
    setSettingPref("factory:offer", factoryOfferDismissRecord(release));
}

let beingMade = 0;

/** True from "Create this factory" until the factory is shown: the card goes before the pane is there, so the focus is on neither. */
export function factoryBeingMade(): boolean {
    return beingMade > 0;
}

/** Counts `work`, which makes a factory and opens its pane, for `factoryBeingMade`. */
export function whileFactoryIsMade<T>(work: Promise<T>): Promise<T> {
    beingMade += 1;
    return work.finally(() => {
        beingMade -= 1;
    });
}

/** Shows the factory on board `slug` in a Factory pane, through the existing new-pane flow. */
export function openFactoryPane(slug: string): Promise<unknown> {
    return import("@/app/store/palette-open-pane").then(({ openPane }) => openPane({ meta: { view: "factory", "factory:board": slug } }, true));
}

/** Opens the factory docs page. */
export async function openFactoryOfferDocs(): Promise<void> {
    const { getApi } = await import("@/util/app-api");
    await getApi().openExternal(FACTORY_DOCS_URL);
}
