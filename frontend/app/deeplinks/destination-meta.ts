// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What pane a destination opens and the meta it writes (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md R14).
 * A link's place goes into the same meta keys the pane's own openers and a saved layout already use
 * (`<view>:section` through `pane-sections.ts`, `kanban:open`, `vault:request`, `audit:agent`, `files:path`...), so a
 * pane opened by a link and one restored from a saved layout are the same pane. Pure: no store, no pane is touched.
 */

import { movedMeta, sectionMetaOf } from "@/app/store/pane-sections";
import { LINK_CLAIM_META } from "@/util/link-focus";
import type { DeepLinkValue, ParsedDeepLink } from "./parse";
import { deepLinkPlace, deepLinkView, paneViewOf } from "./registry";

/** Meta keys the panes read. Each is the one the pane's own opener writes today. */
export const DEST_META = {
    settingsBoard: "settings:kanban-board",
    settingsBoardAsk: "settings:kanban-ask",
    /** One-shot: the setting row Settings scrolls to and marks, as its search does (settings-view.tsx). */
    settingsReveal: "settings:reveal",
    settingsRevealAsk: "settings:reveal-ask",
    vaultRequest: "vault:request",
    vaultEntryLink: "vault:entry-link",
    /** A pending use or ask on the Requests list, scrolled to and marked (vault-view.tsx). Cleared once shown. */
    vaultFocus: "vault:focus",
    /** A Connectors card to show, by its key (the section place's anchor). Cleared once shown. */
    connectorsCard: "connectors:card",
    /** One-shot, beside a reveal: the open was the person's own, so the revealed place takes focus (G13). Cleared with the reveal. */
    placeFocus: "deeplink:focus",
    /** The time a link asked for a place in the pane: its claim on the pane's default focus, from the pane's first
     *  moment, until the view shows the place (util/link-focus.ts, SPEC_DEEP_LINK_FOCUS_2026_11_30.md F1, F2). */
    placeClaim: LINK_CLAIM_META,
    /** One-shot, the time of an open from another program in a view that is not public: the pane drops what it has
     *  selected (G4e). Memory (native-memory-manager.tsx) and the Vault (its marked request, vault-view.tsx) read it;
     *  the other selections are meta keys, cleared by `clearSelectionMeta`. */
    selectionReset: "deeplink:reset",
    memoryAgent: "memory:agent",
    kanbanOpen: "kanban:open",
    kanbanBoard: "kanban:board",
    kanbanWaits: "kanban:waits",
    /** One-shot: a stage source to show alone in the Kanban (the Factory pane's stage click). */
    kanbanFocusStage: "kanban:focus-stage",
    factoryBoard: "factory:board",
    /** One-shot: open the Factory pane at its template picker. */
    factoryNew: "factory:new",
    /** One-shot: open the Factory pane on the always-reachable type list. */
    factorySetup: "factory:setup",
    auditAgent: "audit:agent",
    auditSound: "audit:sound",
    auditMessage: "audit:message",
    editorFile: "file",
    editorLine: "editor:line",
    editorOffset: "editor:offset",
    editorFollowFolder: "editor:follow_folder",
    /** A saved drone whose graph the Drone pane shows (view/drone/open-drone.ts). Cleared once shown. */
    droneOpen: "drone:open",
    /** One run, or old job/trigger id, the Drone pane's Runs section opens and marks (`drone:job`). Cleared once selected. */
    droneJob: "drone:job",
    filesPath: "files:path",
    filesSelect: "files:select",
    chatConversation: "chat:conversation",
    peoplePerson: "people:person",
} as const;

/** What the executor opens for a destination. */
export interface PanePlan {
    /** The pane view (block `meta.view`). */
    view: string;
    /** The whole meta of a new pane, `view` included. */
    meta: Record<string, unknown>;
    /** What is merged into a pane of the view that is already open: the place, and nothing of the pane's own. */
    focusMeta: Record<string, unknown>;
    /** A setting row to reveal (Settings' anchor). */
    revealSetting?: string;
    /** A Vault entry to reveal, by its opaque link id (G2). */
    vaultEntry?: string;
    /** A Connectors card to show, by its key (the anchor of a Connectors section). */
    connectorCard?: string;
    /** A person's open goes to the pane of the view in whichever tab holds it, switching tabs, before it makes one. */
    switchTabs?: boolean;
    /**
     * The place can't be shown by this build, so the view opens at its nearest place (§8): the words say which
     * part. The pane's own notice says it too where the pane has one.
     */
    missing?: string;
}

/** Why a link names no pane: a view that is not a pane (the status bar, build 2). */
type PlanProblem = { code: "not_yet"; text: string };

function str(v: unknown): string {
    return String(v);
}

/** F1: `link` names a place inside its pane (a row, an entry, a card, a task), so it claims the pane's default focus from
 *  the pane's first moment (SPEC_DEEP_LINK_FOCUS_2026_11_30.md). `found` are the places the plan read off it. */
function namesPlaceInPane(link: ParsedDeepLink, found: (string | undefined)[]): boolean {
    if (found.some((p) => p !== undefined)) return true;
    // A Kanban task, an Audit row (SPEC_DEEP_LINK_FOCUS steps 3 and 4), and a Drone run.
    if (link.view === "kanban") return link.place === "task" || link.place === "board-task";
    if (link.view === "drone") return link.place === "run";
    return link.view === "audit" && (link.place === "sound" || link.place === "message");
}

/** A time a link carries as digits (ms), or now: a link without one asks for a row from about now. */
function timeOf(v: DeepLinkValue | undefined): number {
    return typeof v === "string" && /^[0-9]{1,16}$/.test(v) ? Number(v) : Date.now();
}

/**
 * An Audit row a link names, as the Audit pane reads it: the sound's ref "block|event|at|ask" (audit-sound.ts) or the
 * message's "at|ask|msgid" (audit-message.ts). `ask` is the wall clock now, so the same row asked for again is a new
 * ask, which the pane reads as fresh for a few seconds.
 */
function auditRowMeta(link: ParsedDeepLink): Record<string, string> {
    const v = link.values;
    const p = link.params;
    const asked = Date.now();
    if (link.place === "sound") return { [DEST_META.auditSound]: [str(v.sound), p.event === undefined ? "" : str(p.event), timeOf(p.at), asked].join("|") };
    return { [DEST_META.auditMessage]: [timeOf(p.at), asked, str(v.message)].join("|") };
}

/** The Drone pane's places: a graph on its Drones section, or one run (or old job/trigger id) on its Runs section. */
function droneMeta(link: ParsedDeepLink, paneView: string, focus: Record<string, unknown>): void {
    const v = link.values;
    if (link.place === "graph") {
        focus[DEST_META.droneOpen] = str(v.drone);
        Object.assign(focus, sectionMetaOf(paneView, "drones"));
    }
    if (link.place === "run") {
        focus[DEST_META.droneJob] = str(v.run);
        Object.assign(focus, sectionMetaOf(paneView, "runs"));
    }
    // A bare agentmux://drone opens the pane's default Drones section, including on a pane left on Runs.
    if (!link.place) Object.assign(focus, sectionMetaOf(paneView, "drones"));
}

/** The board views' places: a Kanban task, board, stage or pull-request filter, and a Factory board. */
function boardViewMeta(link: ParsedDeepLink, focus: Record<string, unknown>): void {
    const v = link.values;
    if (link.view === "factory") {
        if (link.place === "board") focus[DEST_META.factoryBoard] = str(v.board);
        if (link.place === "new") focus[DEST_META.factoryNew] = "1";
        if (link.place === "setup") focus[DEST_META.factorySetup] = "1";
        return;
    }
    if (link.place === "task") focus[DEST_META.kanbanOpen] = str(v.task);
    if (link.place === "board") focus[DEST_META.kanbanBoard] = str(v.board);
    if (link.place === "stage") {
        focus[DEST_META.kanbanBoard] = str(v.board);
        focus[DEST_META.kanbanFocusStage] = str(v.stage);
    }
    // `agentmux://reviews` is an alias of this place: the board filtered to cards with open pull requests.
    if (link.place === "pulls") focus[DEST_META.kanbanWaits] = "open";
    // The Kanban reads `<board>#<n>` as that board's task (kanban-section-state.ts).
    if (link.place === "board-task") focus[DEST_META.kanbanOpen] = `${str(v.board)}#${str(v.task)}`;
}

/** The Editor's file (and the Media view, the Editor following its folder) and the Files view's folder, into `focus`. */
function fileViewMeta(link: ParsedDeepLink, focus: Record<string, unknown>): void {
    const v = link.values;
    const p = link.params;
    if (link.view === "files") {
        if (link.place !== "folder") return;
        focus[DEST_META.filesPath] = str(v.path);
        if (p.select !== undefined) focus[DEST_META.filesSelect] = [str(p.select)];
        return;
    }
    if (link.place !== "file") return;
    focus[DEST_META.editorFile] = str(v.path);
    if (p.line !== undefined) focus[DEST_META.editorLine] = Number(p.line);
    if (p.offset !== undefined) focus[DEST_META.editorOffset] = Number(p.offset);
    // The Media view is the Editor following newer files in the file's folder.
    if (link.view === "media") focus[DEST_META.editorFollowFolder] = true;
}

/**
 * The pane and meta `link` opens. `now` stamps a one-shot ask, so asking again for the same place is a new ask
 * (as `openSettingsAt` does).
 */
export function planDestination(link: ParsedDeepLink, now: number = Date.now()): PanePlan | PlanProblem {
    const view = deepLinkView(link.view);
    const paneView = view ? paneViewOf(view) : null;
    if (!view || paneView === null) return { code: "not_yet", text: `${link.view} is not a pane in this build` };
    const place = deepLinkPlace(link.view, link.place);
    const v = link.values;
    const p = link.params;
    let focus: Record<string, unknown> = {};
    let revealSetting: string | undefined;
    let missing: string | undefined;
    let vaultEntry: string | undefined;
    let connectorCard: string | undefined;
    let memoryAgent: string | undefined;
    let swarmSection: string | undefined;

    // A place whose one enum segment is the pane's section (R14).
    if (place?.sections) {
        const seg = place.segments.find((s) => typeof s !== "string");
        if (seg && typeof seg !== "string") focus = { ...sectionMetaOf(paneView, str(v[seg.var])) };
    }

    switch (link.view) {
        case "settings":
            if (p.board !== undefined) {
                focus[DEST_META.settingsBoard] = str(p.board);
                focus[DEST_META.settingsBoardAsk] = now;
            } else if (v.section === "kanban") {
                // As openSettingsAt: opened on the Kanban section with no board forgets the one asked for before.
                focus[DEST_META.settingsBoard] = null;
                focus[DEST_META.settingsBoardAsk] = null;
            }
            if (link.anchor) {
                revealSetting = link.anchor;
                focus[DEST_META.settingsReveal] = link.anchor;
                focus[DEST_META.settingsRevealAsk] = now;
            }
            break;
        case "vault":
            if (link.place === "request") focus[DEST_META.vaultRequest] = str(v.request);
            if (link.place === "waiting") focus[DEST_META.vaultFocus] = str(v.waiting);
            if (link.place === "entry") {
                vaultEntry = str(v.entry);
                focus[DEST_META.vaultEntryLink] = vaultEntry;
            }
            break;
        case "connectors":
            // The card is on the Accounts list, whichever section the link names (SPEC_DEEP_LINK_FOCUS step 6).
            if (link.anchor) {
                connectorCard = link.anchor;
                focus[DEST_META.connectorsCard] = link.anchor;
                Object.assign(focus, sectionMetaOf(paneView, "accounts"));
            }
            break;
        case "memory":
            if (p.agent !== undefined) {
                memoryAgent = str(p.agent);
                focus[DEST_META.memoryAgent] = memoryAgent;
            }
            break;
        case "kanban":
        case "factory":
            boardViewMeta(link, focus);
            break;
        case "swarm":
            if (link.place === "section") {
                swarmSection = str(v.section);
                focus[`swarm:section`] = swarmSection;
            }
            break;
        case "audit":
            if (link.place === "agent") focus[DEST_META.auditAgent] = str(v.agent);
            if (link.place === "sound" || link.place === "message") Object.assign(focus, auditRowMeta(link));
            // Each of these places is a row of the Events list: a pane left on another section shows Events (as open-audit.ts does).
            if (link.place === "agent" || link.place === "sound" || link.place === "message") Object.assign(focus, sectionMetaOf(paneView, "events"));
            break;
        case "drone":
            droneMeta(link, paneView, focus);
            break;
        case "people":
            // A conversation takes the place of a person's page on a pane that shows one.
            if (link.place === "conversation") Object.assign(focus, { [DEST_META.chatConversation]: str(v.conversation), [DEST_META.peoplePerson]: null });
            break;
        case "editor":
        case "media":
        case "files":
            fileViewMeta(link, focus);
            break;
    }

    // The claim's clock is the wall clock whatever `now` is (the executor's is performance.now()): util/link-focus.ts
    // ends it by Date.now().
    if (namesPlaceInPane(link, [revealSetting, vaultEntry, connectorCard, memoryAgent, swarmSection])) focus[DEST_META.placeClaim] = Date.now();

    // A moved or retired section follows pane-sections.ts, as a saved pane does.
    const meta = movedMeta({ view: paneView, ...focus });
    const finalView = typeof meta.view === "string" ? meta.view : paneView;
    const { view: _v, ...focusMeta } = meta;
    return { view: finalView, meta: { ...meta, view: finalView }, focusMeta, ...(link.view === "people" ? { switchTabs: true } : {}), ...(revealSetting ? { revealSetting } : {}), ...(vaultEntry ? { vaultEntry } : {}), ...(connectorCard ? { connectorCard } : {}), ...(missing ? { missing } : {}) };
}

/**
 * G4e: what an open from another program merges into a pane it reuses of a view that is not public, so the pane shows
 * no entry or row: the places a link or the pane's own openers left in its meta, and for Memory the reset it reads.
 * The Audit's agent filter is emptied (`""`: an absent key leaves the filter as it is). A form the person has open in
 * the Vault, and Memory's open file with unsaved edits, are the person's own work and stay.
 */
export function clearSelectionMeta(view: string, now: number): Record<string, unknown> {
    switch (view) {
        case "people":
            return { [DEST_META.chatConversation]: null, [DEST_META.peoplePerson]: null };
        case "memory":
            return { [DEST_META.memoryAgent]: null, [DEST_META.selectionReset]: now };
        case "audit":
            return { [DEST_META.auditAgent]: "", [DEST_META.auditSound]: null, [DEST_META.auditMessage]: null };
        case "vault":
            return { [DEST_META.vaultRequest]: null, [DEST_META.vaultEntryLink]: null, [DEST_META.vaultFocus]: null, [DEST_META.selectionReset]: now };
        default:
            return {};
    }
}

export function isPlanProblem(x: PanePlan | PlanProblem): x is PlanProblem {
    return (x as PlanProblem).code !== undefined;
}
