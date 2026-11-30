// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { openDestination } from "@/app/deeplinks/open";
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

/** Opens the Vault on its Requests list, scrolled to and marking the pending use or ask `id`, through the resolver:
 *  `agentmux://vault/waiting/<id>`. An id a link can't carry opens the Vault as it is. */
export async function openVaultAt(id: string | undefined): Promise<void> {
    if (!id) return openVault();
    const out = await openDestination({ view: "vault", place: "waiting", values: { waiting: id } }, { source: { kind: "person", via: "click" } });
    if (out.outcome === "refused" && out.reason?.code === "invalid_link") await openVault();
}
