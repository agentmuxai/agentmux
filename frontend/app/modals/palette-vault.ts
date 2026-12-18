// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The palette's Vault entries: entry labels only, from the list the Vault pane itself loaded
 * (SPEC_COMMAND_PALETTE_REACH_ANYTHING_2026_12_18 §5) — never a value, and never a field, part,
 * grant or tail of an entry. Choosing one opens the Vault at the entry, marked, through the one
 * executor (`entry` place); a refusal names no entry (a label never reaches error text).
 *
 * Only logins, API keys and notes are listed. Cards, bank accounts and ID kinds are skipped
 * entirely, as is any entry the person tagged `master` or `person-only` (srv's own tag test,
 * trimmed and case aside): those labels can carry real numbers or names.
 *
 * The palette reads the store's list; it never loads it. The store reads the list only while a
 * Vault view is on screen (reading it opens the Vault key), so the palette must not call its
 * refresh or hold it shown — opening the palette can never prompt for an unlock. While the list
 * has not been loaded, has gone stale (the Vault changed since it was read), or could not be
 * opened, there are no Vault rows.
 */

import { createMemo, createSignal, onMount } from "solid-js";
import { t } from "@/app/i18n/i18n";
import type { CommandEntry } from "@/app/store/command-registry";
import { SECTION_LABELS } from "@/app/view/vault/vault-kinds";
import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";

/** The palette group Vault label entries list under while browsing. */
export const VAULT_GROUP = "Vault";

/** The entry kinds whose labels the palette may show: logins, API keys and notes. */
const LISTED_KINDS = new Set(["login", "api-key", "note"]);

/** Whether srv's held-back tags are on the entry: `master`, or `person-only`, however written. */
function heldBack(tags: readonly string[]): boolean {
    return tags.some((tag) => {
        const written = tag.trim().toLowerCase();
        return written === "master" || written === "person-only";
    });
}

/**
 * Whether the palette may list `entry` by its label. Only an entry with an opaque link id is
 * listed: the command's id — built from that link id — is saved in the palette's recents, kept
 * across restarts and shared across windows, and an entry's own id is a slug of its label, which
 * would carry the label into settings outside the Vault.
 */
function listable(entry: VaultEntryInfo): entry is VaultEntryInfo & { link_id: string } {
    return (
        LISTED_KINDS.has(entry.kind) &&
        entry.label.trim() !== "" &&
        !heldBack(entry.tags) &&
        typeof entry.link_id === "string" &&
        entry.link_id.trim() !== ""
    );
}

function entryFor(entry: VaultEntryInfo & { link_id: string }): CommandEntry {
    // The opaque id for links (`agentmux://vault/entry/<link_id>`): says nothing about the entry.
    // It is not indexed either: the search reads the label, its section and its kind only.
    const link = entry.link_id;
    return {
        id: `vault:${link}`,
        label: entry.label,
        category: VAULT_GROUP,
        icon: "lock",
        detail: SECTION_LABELS[entry.section],
        keywords: `${entry.section} ${entry.kind}`,
        // The executor and its refusal notice load on first use: the palette's own graph stays the labels only.
        // A refusal is shown without the entry's label: it says only that that entry couldn't be opened.
        execute: async () => {
            const [{ openDestination }, { showRefusal }] = await Promise.all([
                import("@/app/deeplinks/open"),
                import("@/app/deeplinks/refusal-notice"),
            ]);
            const out = await openDestination(
                { view: "vault", place: "entry", values: { entry: link } },
                { source: { kind: "person", via: "palette" } },
            );
            showRefusal(out, t("palette.vault.entry"));
        },
    };
}

/**
 * One entry per listed Vault entry on the loaded list. `unavailable` is why the values couldn't
 * be opened right now (the store's problem, or its error): while the Vault is locked or its list
 * never loaded (`entries` null) there are no rows at all. `current` is the store's own freshness
 * judgement (`currentVaults()`): the loaded list is never cleared, so once the Vault has changed
 * since it was read — an entry deleted, archived or tagged `master`/`person-only` since the last
 * Vault view closed — it is stale and there are no rows until a Vault view reads it again.
 */
export function vaultLabelEntries(
    entries: readonly VaultEntryInfo[] | null,
    unavailable: string | null,
    current: boolean,
): CommandEntry[] {
    if (entries === null || unavailable !== null || !current) return [];
    return entries.filter(listable).map(entryFor);
}

type VaultStore = typeof import("@/app/view/vault/vault-store");

const [store, setStore] = createSignal<VaultStore | null>(null);
let watching = false;

/** The palette's Vault label entries, following the store's loaded list. Call inside a component. */
export function usePaletteVault(): () => CommandEntry[] {
    onMount(() => {
        if (watching) return;
        watching = true;
        // Loaded on first use only, and loading the module reads nothing: the store's list is read
        // while a Vault view is on screen, never from here.
        void import("@/app/view/vault/vault-store")
            .then(setStore)
            .catch(() => {});
    });
    return createMemo(() => {
        const loaded = store();
        // `currentVaults()` is non-null only when the loaded list was read at or after the Vault's
        // last change; reading it triggers no read of its own.
        return loaded
            ? vaultLabelEntries(loaded.vaultEntries(), loaded.vaultProblem() ?? loaded.vaultError(), loaded.currentVaults() !== null)
            : [];
    });
}
