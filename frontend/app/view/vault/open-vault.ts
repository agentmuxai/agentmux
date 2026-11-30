// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { openDestination } from "@/app/deeplinks/open";
import { openOrFocusPaneByView } from "@/app/store/block-component-registry";
import type { VaultPaneSection } from "./vault-kinds";

/** Opens the Vault, or switches the one already in this tab, through the resolver (R15): on its `section` if given, and
 *  with `requestId`, on the form that fills that agent's request (which opens on the request's own section). */
export async function openVault(section?: VaultPaneSection, requestId?: string): Promise<void> {
    const dest = requestId
        ? { view: "vault", place: "request", values: { request: requestId } }
        : section
          ? { view: "vault", place: "section", values: { section } }
          : { view: "vault" };
    await openDestination(dest, { source: { kind: "person", via: "click" } });
}

/** Opens the Vault on its Requests list, scrolled to and marking the pending use or ask `id`. Not a place of the registry
 *  yet, so it opens the pane itself. */
export function openVaultAt(id: string | undefined): Promise<void> {
    if (!id) return openVault();
    const meta: Record<string, string> = { "vault:focus": id };
    return openOrFocusPaneByView("vault", { meta: { view: "vault", ...meta } }, meta);
}
