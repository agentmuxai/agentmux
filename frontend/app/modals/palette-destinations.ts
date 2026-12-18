// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The palette's destination entries (SPEC_COMMAND_PALETTE_REACH_ANYTHING_2026_12_18
 * Phase 1): every place the deep-link registry names that the palette does not
 * already reach. Enum places expand to one entry per value — "Connectors ›
 * Assistants" is the Connectors section place at `section=assistants` — while a
 * place whose segments need a value only a list can give (an agent, a path, an
 * id) names no entry. A view-level entry appears only when no visible command
 * already opens the view (the registry's own `command`, as
 * palette-destination-commands.ts registers it, or a hand `open:<view>`), so
 * nothing is listed twice. Choosing an entry opens it through the one executor
 * (`openDestination`), as a person's own palette pick.
 */

import { destinationLabel, openableViews, paneViewOf } from "@/app/deeplinks/registry";
import type { DeepLinkPlace, DeepLinkView } from "@/app/deeplinks/registry-types";
import { t } from "@/app/i18n/i18n";
import { commandRegistry, type CommandEntry } from "@/app/store/command-registry";

/** The palette group these entries list under while browsing. */
export const DESTINATION_PLACES_GROUP = "View";

/** A place that would expand past this many entries names none (a guard for registry growth, not a measured limit). */
const MAX_EXPANSIONS = 64;

function valuesKey(values: Record<string, string>): string {
    return Object.entries(values)
        .map(([k, v]) => `${k}=${v}`)
        .join(",");
}

/** Every value assignment an enum-only place expands to, or null when the place needs a value the palette cannot give. */
function expansions(place: DeepLinkPlace): Record<string, string>[] | null {
    let out: Record<string, string>[] = [{}];
    for (const segment of place.segments) {
        if (typeof segment === "string") continue;
        if (segment.kind !== "enum" || !segment.values) return null;
        const next: Record<string, string>[] = [];
        for (const base of out) {
            for (const value of segment.values) next.push({ ...base, [segment.var]: value.id });
        }
        out = next;
        if (out.length > MAX_EXPANSIONS) return null;
    }
    return out;
}

/** The ids of the visible commands the palette lists, against which a view counts as already opened by a command. */
function listedCommandIds(): ReadonlySet<string> {
    return new Set(commandRegistry.all().filter((c) => !c.hidden).map((c) => c.id));
}

function entryFor(view: DeepLinkView, place: string | null, values: Record<string, string>): CommandEntry {
    return {
        id: `dest:${view.id}:${place ?? ""}:${valuesKey(values)}`,
        get label() {
            return destinationLabel({ view: view.id, place, values }, t);
        },
        category: DESTINATION_PLACES_GROUP,
        icon: view.icon,
        keywords: [...(view.keywords ?? []), view.id, place ?? "", ...Object.values(values)].filter(Boolean).join(" "),
        // The executor and its refusal notice load on first use: the palette's own graph stays the registry data
        // only. A refused open is shown (as PlaceLink shows it), never silently dropped.
        execute: async (opts) => {
            const [{ openDestination }, { showRefusal }] = await Promise.all([
                import("@/app/deeplinks/open"),
                import("@/app/deeplinks/refusal-notice"),
            ]);
            const dest = { view: view.id, place, values };
            const out = await openDestination(dest, {
                source: { kind: "person", via: "palette" },
                ...(opts?.forceNew ? { target: { kind: "new" as const } } : {}),
            });
            showRefusal(out, destinationLabel(dest, t));
        },
    };
}

/** The destination entries the palette lists beyond its commands: uncovered views, and every enum place expanded. */
export function destinationEntries(): CommandEntry[] {
    const listed = listedCommandIds();
    const coveredByCommand = (view: DeepLinkView): boolean =>
        (view.command !== undefined && listed.has(view.command)) || listed.has(`open:${view.id}`);
    const out: CommandEntry[] = [];
    for (const view of openableViews()) {
        if (view.prefix) continue;
        const covered = coveredByCommand(view);
        if (!view.requiresPlace && paneViewOf(view) !== null && !covered) out.push(entryFor(view, null, {}));
        for (const place of view.places) {
            const expanded = expansions(place);
            if (!expanded) continue;
            for (const values of expanded) out.push(entryFor(view, place.id, values));
        }
    }
    return out;
}
