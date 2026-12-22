// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The first-run factory offer (SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md §5).
// The stored value is the whole state. A click contributes only a template id; the brief is fixed.

import { setSettingPref } from "@/app/store/ui-pref";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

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
 * The fixed brief a pick sends. The only value that changes is the template id: purpose, stages
 * and the template object never enter the message.
 */
export function factoryOfferBrief(templateId: string): string {
    const id = templateId.trim();
    return `Create a factory from the template ${id} with Factory create. Staff it with staff: create. Then explain in this pane what was made, what each stage and gate means, and how to undo it.`;
}

/**
 * An open agent pane can take the brief. No open pane means none is running (a missing definition looks the same here).
 * A pane in the tab the person is looking at takes it first — that is the agent they are working with — and the
 * first usable pane in the server's order is the fallback when no pane is open in that tab.
 */
export function factoryOfferTarget(
    panes: readonly { block_id: string; tab_id?: string }[] | null | undefined,
    activeTabId?: string | null,
): { status: "ready" | "stopped"; blockId: string | null } {
    const usable = (panes ?? []).filter((pane) => pane.block_id.trim().length > 0);
    const inTab = activeTabId ? usable.find((pane) => pane.tab_id === activeTabId) : undefined;
    const blockId = (inTab ?? usable[0])?.block_id ?? null;
    return blockId === null ? { status: "stopped", blockId: null } : { status: "ready", blockId };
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

/** Sends the brief for `templateId` to the open agent pane. The id is the only variable. Resolves when the pane has it. */
export function sendFactoryOffer(blockId: string, templateId: string): Promise<void> {
    const message = factoryOfferBrief(templateId);
    return Promise.resolve(RpcApi.AgentInputCommand(TabRpcClient, { blockid: blockId, message })).then(() => undefined);
}

/** Starts an agent pane through the existing new-pane flow. Does not mark the offer chosen. */
export function startFactoryOfferAgent(): Promise<unknown> {
    return import("@/app/store/palette-open-pane").then(({ openPane }) => openPane({ meta: { view: "agent" } }, true));
}

/** Opens the factory docs page. */
export async function openFactoryOfferDocs(): Promise<void> {
    const { getApi } = await import("@/util/app-api");
    await getApi().openExternal(FACTORY_DOCS_URL);
}
