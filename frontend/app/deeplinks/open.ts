// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The executor (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md R1 to R5, R11a, §8): `openDestination` and the
 * typed wrappers. Every destination goes through one path: a request is written as a link and read back, so there is
 * one validation; the link becomes a pane and meta (`destination-meta.ts`); the pane is found or made through the
 * window's own openers (`open-deps.ts`), and nothing else makes panes.
 *
 * What it guarantees: an open is one pane, never a chain (G10); a person's opens are at most five a second (G11); an
 * agent's open takes no focus, is announced in a polite live region (G13), waits while the person is typing, lands
 * beside the agent's own conversation, and never replaces an agent that is running, a terminal with a process, an
 * editor with unsaved changes, a browser pane or a pane the person has used (R5); the same destination asked for
 * again reuses its pane and reveals the place again (R4); a place that is gone opens the view with
 * `place: "missing"` (§8).
 */

import type {
    CanOpen,
    DestinationRequest,
    OpenOptions,
    OpenOutcome,
    OpenReasonCode,
    OpenSource,
    OpenTarget,
    OpenWrappers,
} from "./open-types";
import { formatLink, parseLink, type ParsedDeepLink } from "./parse";
import { DEEPLINKS, destinationLabel, deepLinkView } from "./registry";
import type { DeepLinkSurface } from "./registry-types";
import { clearSelectionMeta, DEST_META, isPlanProblem, planDestination, type PanePlan } from "./destination-meta";
import { claimPaneFocus } from "@/util/link-focus";
import { namesThisComputer, onAnotherComputer, type PeerSighting } from "./open-host";

/** What a pane is, for the replace rules (R5). */
export interface PaneFacts {
    view: string;
    /** An agent pane whose agent is running. */
    agentRunning?: boolean;
    /** A terminal with a process. */
    termProcess?: boolean;
    /** An editor with unsaved changes. */
    editorDirty?: boolean;
    /** The agent that opened it through a link, when one did. */
    openedBy?: string;
    /** The person has clicked or typed in it since. */
    usedByPerson?: boolean;
}

/** Whether `pane` may be replaced by `view` for `source` (R5). "reuse": it shows the same view. */
export function replaceRule(pane: PaneFacts, view: string, source: OpenSource): "reuse" | "replace" | "never" {
    if (pane.view === view) return "reuse";
    if (pane.agentRunning || pane.termProcess || pane.editorDirty || pane.view === "browser" || pane.usedByPerson) return "never";
    // Only a pane the caller opened itself and the person has not used.
    if (source.kind === "agent" && pane.openedBy === source.agentId) return "replace";
    return "never";
}

/** Who may have the person's attention for an agent's open: typing, dictating or composing (2 s, at most 10 s). */
export interface PersonInput {
    lastKeyAt: number;
    recording: boolean;
    composing: boolean;
}

export const TYPING_QUIET_MS = 2000;
export const TYPING_MAX_WAIT_MS = 10_000;
export const PERSON_OPENS_PER_SECOND = 5;
export const AGENT_PANES_PER_TAB = 8;
export const AGENT_PANES_IN_ALL = 24;

/** What the executor does to the window. The real ones are `open-deps.ts`; the tests give their own. */
export interface ExecutorDeps {
    now(): number;
    sleep(ms: number): Promise<void>;
    translate(key: string): string;
    /** Runs a person's open as one step of the window's trail of places (Back and Forward walk it); tests may leave it out. */
    gesture?<T>(run: () => Promise<T>): Promise<T>;
    /** A person's open: the window's own `openOrFocusPaneIdByView` (it focuses), or a new or floating pane.
     *  `originBlockId` is the pane the click came from, when the cross-link names it: that pane is used. */
    openForPerson(plan: PanePlan, how: { newPane: boolean; floating: boolean; originBlockId?: string }): Promise<string | undefined>;
    /** The pane of `view` (and its identity) in `tabId`, or in the shown tab when no tab is named. */
    findPane(plan: PanePlan, tabId?: string): Promise<string | null>;
    setMeta(blockId: string, meta: Record<string, unknown>): Promise<void>;
    /** Show a pane in its tab without moving focus. */
    showWithoutFocus(blockId: string): Promise<void>;
    /** A new pane, without focus: beside `besideBlockId` when given, else in `tabId`. */
    openWithoutFocus(plan: PanePlan, at: { besideBlockId?: string; tabId?: string }): Promise<string | undefined>;
    /** A new pane as a tab of `blockId`'s pane, without focus. */
    stackOnto(plan: PanePlan, blockId: string): Promise<string | undefined>;
    paneFacts(blockId: string): PaneFacts | undefined;
    tabOf(blockId: string): string | undefined;
    /** The tab this window shows. */
    shownTab(): string | undefined;
    tabExists(tabId: string): boolean;
    /** Whether a setting with this id is in this version's Settings. */
    settingExists(id: string): Promise<boolean>;
    /** Whether a Vault entry has this opaque link id. */
    vaultEntryExists(linkId: string): Promise<boolean>;
    /** A Connectors card of this key exists (every connector has one, connected or not). */
    connectorExists(key: string): Promise<boolean>;
    /** The locate flash on the pane: the person sees where it went. */
    locate(blockId: string): void;
    /** A polite live region; never moves focus. */
    announce(text: string): void;
    personInput(): PersonInput;
    /** The person's own browser. */
    openExternal(url: string): Promise<void>;
    /** A browser pane, floating or new. */
    openBrowserPane(url: string, floating: boolean): Promise<string | undefined>;
    /** The computers on this network, for a link that names one (`host`, build 4d). */
    peers?(): PeerSighting[];
    /** srv's machine name: a link whose `host` is this computer opens here. */
    thisComputer?(): string;
    /** The surface this app runs on; absent, the desktop. A view the surface lacks is refused with its fallback. */
    surface?(): DeepLinkSurface;
}

const TEXT: Record<OpenReasonCode, string> = {
    invalid_link: "That link isn't a place in AgentMux.",
    not_yet: "That place doesn't open in this version of AgentMux yet.",
    not_allowed: "That place can't be opened from here.",
    not_open: "That tab isn't open.",
    not_on_this_surface: "That place isn't on this surface.",
    feature_off: "That feature is off.",
    would_replace: "The pane you named has work in it, so this opened beside it.",
    another_window: "An agent can't open a place in another window.",
    rate_limited: "Too many links at once: try again in a moment.",
    too_many_panes: "Agents already have too many unused panes open here: close some first.",
    person_typing: "Waiting until you stop typing.",
    prompt_open: "Waiting until you answer the open prompt.",
    would_cover_card: "Waiting: it would cover a card that is waiting for you.",
    app_starting: "AgentMux is still starting.",
    queue_full: "Too many opens are waiting.",
    on_another_computer: "That place is on another computer.",
};

/** F1: the plan names a place in the pane, so the link claims the pane's default focus. */
function claimsFocus(plan: PanePlan): boolean {
    return plan.focusMeta[DEST_META.placeClaim] !== undefined;
}

function refused(code: OpenReasonCode, label = ""): OpenOutcome {
    return { outcome: "refused", label, reason: { code, text: TEXT[code] } };
}

/** One validation path: whatever comes in is written as a link and read back (R7, R8). */
function readDestination(dest: DestinationRequest | ParsedDeepLink | string): { ok: true; link: ParsedDeepLink } | { ok: false; code: OpenReasonCode } {
    let text: string;
    if (typeof dest === "string") text = dest;
    else if ("canonical" in dest && typeof dest.canonical === "string") text = dest.canonical;
    else {
        try {
            text = formatLink({ ...dest, values: dest.values ?? {}, params: dest.params ?? {} });
        } catch {
            return { ok: false, code: "invalid_link" };
        }
    }
    const read = parseLink(text);
    if (read.ok === false) return { ok: false, code: read.code === "not_yet" ? "not_yet" : "invalid_link" };
    return { ok: true, link: read.link };
}

/** The executor's own state: the person's recent opens (G11) and the panes agents opened (the caps). */
export class Executor {
    private personOpens: number[] = [];
    private agentPanes = new Map<string, { tabId?: string; agentId: string }>();
    /** A destination being opened for a person: asking for it again while it runs is the same open (§8, a double click). */
    private inFlight = new Map<string, Promise<OpenOutcome>>();

    constructor(private deps: ExecutorDeps) {}

    /** The agent that opened `blockId` through a link, for the replace rules. */
    openedBy(blockId: string): string | undefined {
        return this.agentPanes.get(blockId)?.agentId;
    }

    private label(link: ParsedDeepLink): string {
        return destinationLabel(link, (k) => this.deps.translate(k));
    }

    async open(dest: DestinationRequest | ParsedDeepLink | string, options: OpenOptions): Promise<OpenOutcome> {
        const read = readDestination(dest);
        if (read.ok === false) return refused(read.code);
        const link = read.link;
        const label = this.label(link);
        const elsewhere = this.elsewhere(link, label) ?? this.notHere(link, label);
        if (elsewhere) return elsewhere;
        const plan = planDestination(link, this.deps.now());
        if (isPlanProblem(plan)) return refused("not_yet", label);
        if (options.source.kind === "person") {
            const targetPane = options.target?.kind === "pane" ? `|pane:${options.target.blockId}` : "";
            const key = link.canonical + (options.newPane ? "|new" : "") + (options.floating ? "|float" : "") + targetPane;
            const running = this.inFlight.get(key);
            if (running) return running;
            if (!this.takePersonSlot()) return refused("rate_limited", label);
            const run = () => this.openForPerson(plan, label, options);
            const p = (this.deps.gesture ? this.deps.gesture(run) : run()).finally(() => this.inFlight.delete(key));
            this.inFlight.set(key, p);
            return p;
        }
        if (options.source.kind === "agent") return this.openForAgent(link, plan, label, options);
        if (options.source.kind === "os") return this.openForOs(link, plan, label);
        // Widgets (build 3) have no opens yet.
        return refused("not_yet", label);
    }

    /** The answer for a link whose place is on another computer (`host`), or undefined when it is this one's. */
    private elsewhere(link: ParsedDeepLink, label: string): OpenOutcome | undefined {
        const host = link.host;
        if (!host || namesThisComputer(host, this.deps.thisComputer?.() ?? "")) return undefined;
        return onAnotherComputer({ ...link, host }, label, this.deps.peers?.() ?? [], this.deps.now());
    }

    /** The answer for a view this surface lacks (R18): what would work instead, from the registry. */
    private notHere(link: ParsedDeepLink, label: string): OpenOutcome | undefined {
        const view = deepLinkView(link.view);
        const surface = this.deps.surface?.() ?? "desktop";
        if (!view || view.surfaces.includes(surface)) return undefined;
        return { ...refused("not_on_this_surface", label), remedy: { text: view.fallback ?? DEEPLINKS.fallback } };
    }

    /** G11: five a second. */
    private takePersonSlot(): boolean {
        const now = this.deps.now();
        this.personOpens = this.personOpens.filter((t) => now - t < 1000);
        if (this.personOpens.length >= PERSON_OPENS_PER_SECOND) return false;
        this.personOpens.push(now);
        return true;
    }

    private async placeOutcome(plan: PanePlan, label: string, blockId: string | undefined, reused: boolean): Promise<OpenOutcome> {
        if (!blockId) return { outcome: "refused", label, reason: { code: "not_open", text: "The pane couldn't be opened." } };
        // F1: a place inside the pane claims its default focus until the view shows it (SPEC_DEEP_LINK_FOCUS_2026_11_30.md).
        // A new pane has it in its meta from its first moment; this is for a pane the open found.
        if (claimsFocus(plan)) claimPaneFocus(blockId);
        const missing =
            plan.missing !== undefined ||
            (plan.revealSetting !== undefined && !(await this.deps.settingExists(plan.revealSetting))) ||
            (plan.vaultEntry !== undefined && !(await this.deps.vaultEntryExists(plan.vaultEntry))) ||
            (plan.connectorCard !== undefined && !(await this.deps.connectorExists(plan.connectorCard)));
        return { outcome: reused ? "reused" : "opened", label, blockId, ...(missing ? { place: "missing" as const } : {}) };
    }

    private async openForPerson(plan: PanePlan, label: string, options: OpenOptions): Promise<OpenOutcome> {
        // G13: a person's click moves focus to the place it reveals; an agent's open never does.
        if (claimsFocus(plan)) {
            const focus = { [DEST_META.placeFocus]: true };
            plan = { ...plan, meta: { ...plan.meta, ...focus }, focusMeta: { ...plan.focusMeta, ...focus } };
        }
        const newPane = !!options.newPane || options.target?.kind === "new";
        const floating = !!options.floating || options.target?.kind === "window";
        // An in-app cross-link names the pane it was clicked in (two Drone panes may be open): the place
        // belongs to that pane when it still shows the destination's view; otherwise the usual search runs.
        const targetPane =
            !newPane && !floating && options.target?.kind === "pane" && this.deps.paneFacts(options.target.blockId)?.view === plan.view
                ? options.target.blockId
                : undefined;
        const before = newPane || floating ? null : (targetPane ?? (await this.deps.findPane(plan)));
        // The open focuses a pane it finds before it answers: the claim must be there first.
        if (before && claimsFocus(plan)) claimPaneFocus(before);
        const blockId = await this.deps.openForPerson(plan, {
            newPane,
            floating,
            ...(targetPane ? { originBlockId: targetPane } : {}),
        });
        return this.placeOutcome(plan, label, blockId, !!before && before === blockId);
    }

    /**
     * G4e: a link another program handed over (srv's guard has refused a path destination and taken the place out of a
     * view that is not public, and holds it to five a minute). It navigates and nothing more: in this window, never in
     * a new or floating pane, replacing nothing, the pane brought forward and the place revealed without taking
     * focus (no field takes the caret, the pane's default one included), in a view that is not public with nothing
     * selected, as one step of the trail.
     */
    private async openForOs(link: ParsedDeepLink, plan: PanePlan, label: string): Promise<OpenOutcome> {
        const sensitivity = deepLinkView(link.view)?.sensitivity;
        if (sensitivity === "path") return refused("not_allowed", label);
        // A person's ask left in a pane it reuses is cleared with its place; in a view that is not public, so is what
        // the pane has selected (srv took the link's own place out).
        const clear = sensitivity === "public" ? {} : clearSelectionMeta(plan.view, this.deps.now());
        plan = { ...plan, focusMeta: { ...plan.focusMeta, [DEST_META.placeFocus]: null, ...clear } };
        // No field's focus, the pane's default field included: shown or made the way an agent's open is, never through
        // the person's opener, which focuses the pane.
        const run = async () => {
            const found = await this.deps.findPane(plan);
            if (found) await this.reveal(found, plan);
            const blockId = found ?? (await this.deps.openWithoutFocus(plan, { tabId: this.deps.shownTab() }));
            if (blockId) {
                this.deps.locate(blockId);
                this.deps.announce(`Opened ${label} from a link in another program`);
            }
            return this.placeOutcome(plan, label, blockId, !!found);
        };
        return this.deps.gesture ? this.deps.gesture(run) : run();
    }

    /** Unused panes agents opened, in `tabId` and in all (the caps). A pane that is gone or that the person used no longer counts. */
    private agentPaneCounts(tabId: string | undefined): { tab: number; all: number } {
        let tab = 0;
        for (const [blockId, at] of [...this.agentPanes]) {
            const facts = this.deps.paneFacts(blockId);
            if (!facts || facts.usedByPerson) {
                this.agentPanes.delete(blockId);
                continue;
            }
            if (tabId !== undefined && at.tabId === tabId) tab++;
        }
        return { tab, all: this.agentPanes.size };
    }

    /** Waits while the person is typing, dictating or composing: until 2 s are quiet, at most 10 s. */
    private async waitForQuiet(): Promise<void> {
        const start = this.deps.now();
        for (;;) {
            const input = this.deps.personInput();
            const now = this.deps.now();
            const busy = input.recording || input.composing || now - input.lastKeyAt < TYPING_QUIET_MS;
            if (!busy || now - start >= TYPING_MAX_WAIT_MS) return;
            await this.deps.sleep(250);
        }
    }

    private async reveal(blockId: string, plan: PanePlan): Promise<void> {
        if (Object.keys(plan.focusMeta).length > 0) await this.deps.setMeta(blockId, plan.focusMeta);
        await this.deps.showWithoutFocus(blockId);
    }

    private async openForAgent(link: ParsedDeepLink, plan: PanePlan, label: string, options: OpenOptions): Promise<OpenOutcome> {
        // G13: an agent's open never moves focus, so a person's ask left in a pane it reuses is cleared with its place.
        plan = { ...plan, focusMeta: { ...plan.focusMeta, [DEST_META.placeFocus]: null } };
        const source = options.source as Extract<OpenSource, { kind: "agent" }>;
        const target: OpenTarget = options.target ?? { kind: "beside" };
        if (target.kind === "window") return refused("another_window", label);
        // G1: a worker view is never started by an agent; build 1 has none, and the parser refuses them as not_yet.
        if (deepLinkView(link.view)?.effect !== "none") return refused("not_allowed", label);
        const ownTab = source.pane ? this.deps.tabOf(source.pane) : undefined;
        if (target.kind === "tab" && target.tabId !== undefined && !this.deps.tabExists(target.tabId)) return refused("not_open", label);
        const tabId = target.kind === "tab" && target.tabId !== undefined ? target.tabId : ownTab;

        await this.waitForQuiet();

        let blockId: string | undefined;
        let reused = false;
        let note: OpenOutcome["reason"];
        if (target.kind === "pane") {
            const facts = this.deps.paneFacts(target.blockId);
            const rule = facts ? replaceRule({ ...facts, openedBy: facts.openedBy ?? this.openedBy(target.blockId) }, plan.view, source) : "never";
            if (rule === "reuse") {
                await this.reveal(target.blockId, plan);
                blockId = target.blockId;
                reused = true;
            } else if (rule === "replace") {
                blockId = await this.newAgentPane(tabId, () => this.deps.stackOnto(plan, target.blockId), source);
                if (!blockId) return refused("too_many_panes", label);
            } else {
                note = { code: "would_replace", text: TEXT.would_replace };
            }
        }
        if (blockId === undefined && target.kind !== "new") {
            const found = await this.deps.findPane(plan, tabId);
            if (found) {
                await this.reveal(found, plan);
                blockId = found;
                reused = true;
            }
        }
        if (blockId === undefined) {
            blockId = await this.newAgentPane(tabId, () => this.deps.openWithoutFocus(plan, { besideBlockId: source.pane, tabId }), source);
            if (!blockId) return refused("too_many_panes", label);
        }
        this.deps.locate(blockId);
        // G13: announced, focus left where it is.
        this.deps.announce(`Opened ${label} beside this conversation`);
        const out = await this.placeOutcome(plan, label, blockId, reused);
        return note && out.outcome !== "refused" ? { ...out, reason: note } : out;
    }

    /** A new pane for an agent, within the caps (8 unused per tab, 24 in all). Undefined when over them. */
    private async newAgentPane(
        tabId: string | undefined,
        make: () => Promise<string | undefined>,
        source: Extract<OpenSource, { kind: "agent" }>
    ): Promise<string | undefined> {
        const counts = this.agentPaneCounts(tabId);
        if (counts.tab >= AGENT_PANES_PER_TAB || counts.all >= AGENT_PANES_IN_ALL) return undefined;
        const blockId = await make();
        if (blockId) this.agentPanes.set(blockId, { tabId, agentId: source.agentId });
        return blockId;
    }

    canOpen(dest: DestinationRequest | string, source: OpenSource): CanOpen {
        const read = readDestination(dest);
        if (read.ok === false) {
            const code: OpenReasonCode = read.code;
            return { ok: false, code, text: TEXT[code] };
        }
        const label = this.label(read.link);
        const elsewhere = this.elsewhere(read.link, label) ?? this.notHere(read.link, label);
        if (elsewhere?.reason) return { ok: false, code: elsewhere.reason.code, text: elsewhere.reason.text };
        if (isPlanProblem(planDestination(read.link, 0))) return { ok: false, code: "not_yet", text: TEXT.not_yet };
        if (source.kind === "os" || source.kind === "widget") return { ok: false, code: "not_yet", text: TEXT.not_yet };
        return { ok: true, label };
    }

    wrappers(): OpenWrappers {
        return {
            openTask: (task, options) =>
                this.open(task.board ? { view: "kanban", place: "board-task", values: { board: task.board, task: task.number } } : { view: "kanban", place: "task", values: { task: task.number } }, options),
            openFile: (file, options) =>
                this.open({ view: "editor", place: "file", values: { path: file.path }, params: file.line !== undefined ? { line: file.line } : {} }, options),
            openUrl: async (url, options) => {
                if (!/^https?:\/\//i.test(url)) return refused("invalid_link");
                if (options.source.kind === "person" && !this.takePersonSlot()) return refused("rate_limited", url);
                if (options.floating || options.newPane) {
                    const blockId = await this.deps.openBrowserPane(url, !!options.floating);
                    return blockId ? { outcome: "opened", label: url, blockId } : refused("not_open", url);
                }
                await this.deps.openExternal(url);
                return { outcome: "opened", label: url };
            },
            // Build 2.
            openAgent: async () => refused("not_yet"),
            openTab: async () => refused("not_yet"),
            canOpen: (dest, source) => this.canOpen(dest, source),
        };
    }
}

let shared: Executor | undefined;

async function executor(): Promise<Executor> {
    if (!shared) {
        const { windowDeps } = await import("./open-deps");
        shared = new Executor(windowDeps());
    }
    return shared;
}

/** The executor (R11a). */
export async function openDestination(dest: DestinationRequest | ParsedDeepLink | string, options: OpenOptions): Promise<OpenOutcome> {
    return (await executor()).open(dest, options);
}

/** srv's request for an agent's open, after its guard (1c): the link, where, and who. */
export interface AgentOpenRequest {
    link: string;
    target?: OpenTarget;
    source: Extract<OpenSource, { kind: "agent" }>;
    requestId: string;
}

/** The window's side of a link another program handed over, after srv's guard (G4e). */
export async function handleOsOpen(link: string): Promise<OpenOutcome> {
    return openDestination(link, { source: { kind: "os" } });
}

/** The window's side of an agent's open: what srv carries to the app, answered with the outcome. */
export async function handleAgentOpen(req: AgentOpenRequest): Promise<OpenOutcome> {
    return openDestination(req.link, { source: { ...req.source, requestId: req.requestId }, target: req.target });
}

/** The typed wrappers (R11a), each one `openDestination`. */
export async function openWrappers(): Promise<OpenWrappers> {
    return (await executor()).wrappers();
}
