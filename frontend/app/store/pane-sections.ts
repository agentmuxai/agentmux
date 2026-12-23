// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A pane's sections: a row of tabs, one shown at a time (Warden, the Vault,
 * Connectors, Memory, Settings). A pane declares them on its manifest
 * (`PaneTabManifest.sections`), and its selected section is always in block
 * meta under `<view>:section`. So anything that opens a pane can open it on a
 * section: a widget-bar entry (`"section"` in widgets.json), a palette command,
 * another pane, an agent, or a widget's `am.panes.open`
 * (docs/reports/REPORT_PANE_SECTIONS_AS_WIDGETS_AND_VAULT_IN_WARDEN_2026_10_21.md §3.4).
 *
 * No components here, so models and the widget bridge can import it.
 */

import { getPaneTab, resolvePaneTabView } from "@/app/store/pane-tab-registry";

export interface PaneSectionInfo<Id extends string = string> {
    id: Id;
    label: string;
    /** Font Awesome name. */
    icon: string;
    tooltip?: string;
    /** A section that is itself a row of sections (Warden's Vault): the selected one is in meta
     *  under `<section id>:section`. */
    sections?: PaneSections;
}

export interface PaneSections<Id extends string = string> {
    /** Shown when the meta names no section, or one the pane doesn't have. */
    default: Id;
    items: readonly PaneSectionInfo<Id>[];
    /** Old section ids the pane still opens, each read as the section that now holds it. */
    redirects?: Readonly<Record<string, Id>>;
}

/** The block meta key that holds `view`'s selected section. */
export function sectionKeyOf(view: string): string {
    return `${view}:section`;
}

/** Why `id` is absent or a redirect target, without reading inherited object properties. */
function redirectOf<Id extends string>(sections: PaneSections<Id>, id: string): Id | undefined {
    return sections.redirects && Object.prototype.hasOwnProperty.call(sections.redirects, id) ? sections.redirects[id] : undefined;
}

export function hasSection<Id extends string>(sections: PaneSections<Id>, id: unknown): id is Id {
    return typeof id === "string" && (sections.items.some((s) => s.id === id) || redirectOf(sections, id) !== undefined);
}

/** A sectioned pane's title from its meta alone: the selected section's label, after `prefix` when it has one
 *  ("Vault · Cards"). A live title built the same way agrees with it, so a tab does not rename itself on mount. */
export function sectionTitleOf(
    sections: PaneSections,
    view: string,
    meta: Record<string, unknown> | null | undefined,
    prefix?: string
): string {
    const label = sections.items.find((s) => s.id === sectionOf(sections, view, meta))?.label ?? "";
    return prefix ? `${prefix} · ${label}` : label;
}

/** The section `meta` selects, or the pane's default. An old id redirects to the section that holds it now. */
export function sectionOf<Id extends string>(
    sections: PaneSections<Id>,
    view: string,
    meta: Record<string, unknown> | null | undefined
): Id {
    const s = meta?.[sectionKeyOf(view)];
    if (typeof s !== "string") return sections.default;
    const redirect = redirectOf(sections, s);
    if (redirect !== undefined) return redirect;
    return hasSection(sections, s) ? s : sections.default;
}

/** A section that moved out of a pane: to a section of another pane, or (no `section`) to a pane of its
 *  own (the Kanban left Warden for the Swarm, then the Swarm for the Kanban pane; Warden's Vault,
 *  History and Audit became panes). An old pin, widget entry, saved pane or `am.panes.open` call
 *  naming the old pair keeps working through this table: the widget bridge, `sectionProblem`, the
 *  widget bar's pins, `openWarden` and srv's `resolve_section`
 *  (crates/srv-core/src/backend/wconfig/types.rs, which has the same table) all read it. A section of the
 *  Vault (`vault/cards`) keeps its own `vault:section`, which the Vault pane reads under the same key. */
const MOVED_SECTIONS: readonly { from: { view: string; section: string }; to: { view: string; section?: string } }[] = [
    { from: { view: "warden", section: "jobs" }, to: { view: "drone" } },
    { from: { view: "drone", section: "jobs" }, to: { view: "drone", section: "drones" } },
    { from: { view: "warden", section: "kanban" }, to: { view: "kanban" } },
    { from: { view: "swarm", section: "kanban" }, to: { view: "kanban" } },
    { from: { view: "warden", section: "vault" }, to: { view: "vault" } },
    { from: { view: "warden", section: "history" }, to: { view: "audit", section: "conversations" } },
    { from: { view: "warden", section: "audit" }, to: { view: "audit" } },
    { from: { view: "warden", section: "host" }, to: { view: "swarm" } },
];

/** A pane that became a section of another pane, as `(old view, new view, section)`: the History pane is the Audit pane's
 *  Conversations section. A saved pane, pin, widget entry, link or `panes.open` call naming the old view opens the new one
 *  on that section. srv has the same table (`MOVED_VIEWS` in `crates/srv-core/src/backend/wconfig/types.rs`). */
const MOVED_VIEWS: readonly { from: string; to: { view: string; section: string } }[] = [
    { from: "history", to: { view: "audit", section: "conversations" } },
];

/** Where the pane `view` went, or null when it is still a pane of its own. */
export function movedView(view: string | null | undefined): { view: string; section: string } | null {
    return MOVED_VIEWS.find((m) => m.from === view)?.to ?? null;
}

/** Sections that left a pane with nowhere to go as a pane, and where they are instead. Naming one
 *  opens the pane with no section, and `sectionProblem` and the widget bridge say where it went. */
const RETIRED_SECTIONS: readonly { view: string; section: string; now: string }[] = [
    { view: "warden", section: "lan", now: "LAN peers are in the status bar's network pill" },
    { view: "warden", section: "ambient", now: "AgentMux's own model calls are in the token popover, under AgentMux internal" },
    { view: "warden", section: "internet", now: "the Internet section is gone; the cloud relay is in the network pill's MuxBus Cloud block" },
];

/** Where a retired section went, in words, or null when `view`'s `section` was not retired. */
export function retiredSection(view: string | null | undefined, section: string): string | null {
    return RETIRED_SECTIONS.find((r) => r.view === view && r.section === section)?.now ?? null;
}

/** Where `view`'s `section` lives now, or null when it has not moved. */
export function movedSection(view: string | null | undefined, section: string): { view: string; section?: string } | null {
    return MOVED_SECTIONS.find((m) => m.from.view === view && m.from.section === section)?.to ?? null;
}

/** `meta` in today's names when it uses the ones the Swarm pane is being renamed to (`view: fleet`,
 *  `fleet:section`): docs/specs/SPEC_SWARM_PANE_RENAMED_FLEET_2026_12_21.md. srv does the same
 *  (`current_view_name`). Any other meta comes back as it is. */
export function currentViewNames(meta: Record<string, unknown>): Record<string, unknown> {
    if (meta.view !== "fleet" && meta.view !== "swarm") return meta;
    const newer = Object.keys(meta).filter((k) => k.startsWith("fleet:"));
    if (meta.view === "swarm" && newer.length === 0) return meta;
    const out: Record<string, unknown> = { ...meta, view: "swarm" };
    for (const key of newer) {
        const current = `swarm:${key.slice("fleet:".length)}`;
        out[current] ??= out[key];
        delete out[key];
    }
    return out;
}

/** `meta` as the pane that holds a moved section reads it: a blockdef or `panes.open` meta naming
 *  the old pair (`view: swarm`, `swarm:section: kanban`) comes back naming the new one. Any other
 *  meta comes back as it is. */
export function movedMeta(meta: Record<string, unknown>): Record<string, unknown>;
export function movedMeta(meta: Record<string, unknown> | undefined): Record<string, unknown> | undefined;
export function movedMeta(given: Record<string, unknown> | undefined): Record<string, unknown> | undefined {
    if (!given) return given;
    const meta = currentViewNames(given);
    const whole = typeof meta.view === "string" ? movedView(meta.view) : null;
    if (whole) {
        const { [sectionKeyOf(String(meta.view))]: _old, ...rest } = meta;
        const key = sectionKeyOf(whole.view);
        return { ...rest, view: whole.view, [key]: rest[key] ?? whole.section };
    }
    const view = typeof meta.view === "string" ? meta.view : undefined;
    const section = String(meta[sectionKeyOf(view ?? "")]);
    if (view && retiredSection(view, section)) {
        const { [sectionKeyOf(view)]: _retired, ...rest } = meta;
        return rest;
    }
    const to = movedSection(view, section);
    if (view === "warden" && (!to || to.view === "drone")) {
        // Warden (and its Jobs section, or a section it no longer knows) is the Drone pane on its default, Drones.
        const { [sectionKeyOf(view)]: _old, ...rest } = meta;
        const existing = rest[sectionKeyOf("drone")];
        const section = typeof existing === "string" ? (existing === "jobs" ? "drones" : existing) : "drones";
        return { ...rest, view: "drone", [sectionKeyOf("drone")]: section };
    }
    if (!view || !to) return meta;
    const { [sectionKeyOf(view)]: _old, ...rest } = meta;
    return to.section === undefined ? { ...rest, view: to.view } : { ...rest, view: to.view, [sectionKeyOf(to.view)]: to.section };
}

/** The sections a registered view declares (an old alias resolves to its view). */
export function paneSectionsOf(view: string | null | undefined): PaneSections | undefined {
    return getPaneTab(view)?.sections;
}

/** Why `section` can't open on `view`, or null when it can. For widgets.json
 *  entries and anything else that names a section by hand. `section` is an id,
 *  or `<id>/<sub id>` for a section of a section (`vault/cards` on Warden). */
export function sectionProblem(view: string | null | undefined, section: string): string | null {
    if (!view) return `"section": "${section}" needs a "view" in its blockdef`;
    const whole = movedView(view);
    if (whole) return `"${view}" is now the ${whole.view} pane's ${whole.section} section: use "view": "${whole.view}"`;
    const sections = paneSectionsOf(view);
    if (!sections) return `the ${view} pane has no sections`;
    // srv keys the section by the view as written; an old name's pane reads its own name's key.
    const name = resolvePaneTabView(view);
    const [id, sub, ...rest] = section.split("/");
    // A moved pair is not wrong: it opens where the section lives now. A retired one is, and says where it went.
    const retired = retiredSection(name, id) ?? (name !== view ? retiredSection(view, id) : null);
    if (retired) return `the ${name} pane's "${id}" section is gone: ${retired}`;
    const moved = movedSection(view, id);
    // An old view's section that moved to a different pane keeps working silently; one that
    // now lives on the view it is an alias of (Warden's Jobs on Drone) is written correctly.
    if (moved && (name === view || moved.view !== name)) return null;
    if (name !== view) return `"${view}" is now the ${name} pane: use "view": "${name}"`;
    if (moved) return null;
    if (!hasSection(sections, id)) {
        return `the ${name} pane has no "${id}" section (it has ${sections.items.map((s) => s.id).join(", ")})`;
    }
    if (sub === undefined) return null;
    const inner = sections.items.find((s) => s.id === id)?.sections;
    if (!inner || rest.length > 0) return `the ${name} pane's "${id}" section has no sections of its own`;
    if (!hasSection(inner, sub)) {
        return `the ${name} pane's "${id}" section has no "${sub}" (it has ${inner.items.map((s) => s.id).join(", ")})`;
    }
    return null;
}

/** The meta that opens `view` on `section` (an id, or `<id>/<sub id>`). */
export function sectionMetaOf(view: string, section: string): Record<string, string> {
    const [id, sub] = section.split("/");
    return sub === undefined ? { [sectionKeyOf(view)]: id } : { [sectionKeyOf(view)]: id, [sectionKeyOf(id)]: sub };
}

/** Whether `key: value` selects a section `view` declares: its own section key, or the key of a
 *  section's own sections. */
export function isSectionMeta(view: string, key: string, value: unknown): boolean {
    // An old view name opens its pane, which reads its own name's key: no section through an alias.
    if (resolvePaneTabView(view) !== view) return false;
    const sections = paneSectionsOf(view);
    if (!sections) return false;
    if (key === sectionKeyOf(view) && hasSection(sections, value)) return true;
    return sections.items.some((s) => !!s.sections && key === sectionKeyOf(s.id) && hasSection(s.sections, value));
}

/** The section keys in a blockdef's meta: what a widget-bar entry asks an open pane to show. */
export function sectionKeysIn(meta: Record<string, unknown> | null | undefined): Record<string, unknown> | undefined {
    const out = Object.fromEntries(Object.entries(meta ?? {}).filter(([k]) => k.endsWith(":section")));
    return Object.keys(out).length > 0 ? out : undefined;
}

/** The label of `section` on `view`, for a title or a menu. */
export function sectionLabelOf(view: string, section: string): string | undefined {
    const sections = paneSectionsOf(view);
    if (!sections) return undefined;
    const id = redirectOf(sections, section) ?? section;
    return sections.items.find((s) => s.id === id)?.label;
}
