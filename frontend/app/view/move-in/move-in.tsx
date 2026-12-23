// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Move in pane, first half: the read-only dry run (§5, §6.4, §14). It shows the history stores this
//! build knows, lets the person choose what may be read and adds folders for repository transcripts and
//! export zips, then runs discovery and shows the inventory. Nothing is imported and no source is touched;
//! the only thing written is the run's own plan under the AgentMux data directory.

import type { PaneTabHostContext, PaneTabManifest } from "@/app/store/pane-tab-registry";
import { openAgentInNewTab } from "@/app/store/agent-runtime-live";
import { workspace } from "@/app/store/global";
import { WorkspaceService } from "@/app/store/services";
import { t } from "@/app/i18n/i18n";
import { Button, Tag, TextInput } from "@/app/element/ui";
import { formatBytes } from "@/util/format-bytes";
import { post } from "./move-in-http";
import { ConsentPanel, ImportPanel, ProblemsList } from "./move-in-consent";
import { choicesFromConsent, type RunConsent } from "./move-in-choices";
import { dreamIcon, dreamStateKey, dreamTone } from "./move-in-dream";
import {
    MoveInSummaryFromSource,
    type SummaryAgent,
    type SummaryOngoing,
    type SummaryOngoingStore,
    type SummaryProps,
} from "./move-in-environment";
import { useSummaryState, type MoveInEnvironment, type VaultRequestRecord } from "./move-in-summary-state";
import { createEffect, createSignal, For, onCleanup, onMount, Show, type JSX } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import "./move-in.scss";

/** A store the srv side knows, with the paths it resolved to on this computer. */
export type StoreRow = {
    id: string;
    label: string;
    capability: string;
    limitNote: string;
    found: boolean;
    repoLevel: boolean;
    paths: string[];
};

/** One tool's line in the inventory. */
type ToolLine = {
    tool: string;
    label: string;
    capability: string;
    limitNote: string;
    found: boolean;
    paths: string[];
    sessions: number;
    parsed: number;
    skipped: number;
    bytes: number;
    startedMs: number | null;
    endedMs: number | null;
    projects: string[];
};

export type Problem = { tool: string; path: string; reason: string };

type Inventory = {
    planId: string;
    createdMs: number;
    os: string;
    tools: ToolLine[];
    problems: Problem[];
    summary: { sessions: number; parsed: number; duplicates: number; failed: number; bytes: number; projects: number };
    /** What the run was given: the stores left ticked, the folders added, whether a model may be used. */
    consent?: RunConsent;
};

type PlanPaths = { dir: string; plan: string; inventory: string };

/** What an import run did (§7): counts only, never a value. */
export type ImportReport = {
    planId: string;
    imported: number;
    skipped: number;
    appended: number;
    failed: { tool: string; sessionId: string; path: string; reason: string }[];
    withheld: { tool: string; sessionId: string; path: string; line: number }[];
    bytes: number;
};

/** One session in a domain, as the map names it in the store. */
type DomainSession = {
    tool: string;
    sessionId: string;
    path: string;
    cwd: string | null;
    startedMs: number | null;
    endedMs: number | null;
    messages: number;
};

/** One group of the person's work, with the evidence that decided it (§8). */
type Domain = {
    id: string;
    name: string;
    key: string;
    folders: string[];
    sessions: DomainSession[];
    firstMs: number | null;
    lastMs: number | null;
    confidence: "clear" | "mixed" | "weak";
    private: boolean;
    skipped: boolean;
};

type DomainState = { version: number; planId: string; updatedMs: number; domains: Domain[] };

/** An edit the person makes to the map. */
type DomainEdit =
    | { op: "rename"; id: string; name: string }
    | { op: "private"; id: string; value: boolean }
    | { op: "skip"; id: string; value: boolean }
    | { op: "merge"; from: string; into: string }
    | { op: "move"; tool: string; session_id: string; to: string }
    | { op: "split"; id: string; name: string; sessions: DomainSession[] }
    | { op: "add"; name: string };

/** One instruction drawn from corrections repeated in two or more sessions (§9). */
type Instruction = { text: string; sessions: string[] };

/** One agent the team proposal offers for a domain (§9). */
type ProposedAgent = {
    id: string;
    domainId: string;
    domainName: string;
    names: string[];
    name: string;
    workspace: string;
    workspaceExists: boolean;
    tool: string | null;
    model: string | null;
    instructions: Instruction[];
    sessions: DomainSession[];
    private: boolean;
    included: boolean;
};

type TeamState = { version: number; planId: string; updatedMs: number; agents: ProposedAgent[] };

/** An edit the person makes to the proposal: the chosen name, or whether the agent is approved. */
type TeamEdit = { op: "name"; id: string; name: string } | { op: "include"; id: string; value: boolean };

/** One agent the ready step made (§9.1, §14.1), as the plan's record keeps it. */
type CreatedAgent = {
    proposedId: string;
    domainId: string;
    domainName: string;
    definitionId: string;
    slug: string;
    name: string;
    provider: string;
    workspace: string;
    workspaceCreated: boolean;
    instanceStubId: string | null;
    sessions: DomainSession[];
    createdMs: number;
};

/** An approved agent that was not made, and why. The others are still made. */
type CreateFailure = { proposedId: string; name: string; reason: string };

/** What the ready step made for the plan, and whether undo has run. */
type ReadyState = {
    version: number;
    planId: string;
    createdMs: number;
    undoneMs: number | null;
    agents: CreatedAgent[];
    /** Agents an undo that could not finish did remove: not listed, and the undo is still to be run again. */
    removed?: CreatedAgent[];
};

/** What a create call did. */
type CreateResult = {
    ready: ReadyState;
    created: CreatedAgent[];
    failed: CreateFailure[];
    environment?: MoveInEnvironment | null;
    environmentNotes?: string[];
};

/** What an undo removed, and what it left. */
type UndoResult = {
    ready: ReadyState | null;
    removed: string[];
    workspaces: string[];
    tabs?: string[];
    imported?: number;
    boardTasks?: number;
    vaultRequests?: number;
    notes: string[];
    undone: boolean;
};

/** What a memory pass is estimated to read and cost (§10, §12). */
type DreamEstimate = {
    sessions: number;
    sessionsFound: number;
    messages: number;
    trustedBytes: number;
    tokens: number;
    passes: number;
    costLowUsd: number | null;
    costHighUsd: number | null;
};

/** One operation a memory pass proposes, as the panel shows it. */
type DreamOp = { op: string; file: string; reason: string; flags: string[]; applied: boolean };

/** What the checker said about a pass's operations. */
type DreamChecks = { approved?: number; refused?: number; unchecked?: number };

/** One created agent's dreaming job and its latest pass (§10). */
type DreamJob = {
    proposedId: string;
    domainId: string;
    agentName: string;
    agentId: string;
    workspace: string;
    private: boolean;
    sessions: number;
    missingSessions: number;
    estimate: DreamEstimate;
    dreamId: string | null;
    state: string;
    holdReason: string;
    error: string;
    model: string;
    inputTokens: number;
    outputTokens: number;
    costUsd: number | null;
    capsHit: string[];
    ops: DreamOp[];
    checks: DreamChecks;
    reason: string | null;
    canRun: boolean;
    canApply: boolean;
    canRevert: boolean;
};

/** The Dreams route an estimate was priced at, and the jobs for the plan's created agents. */
type Dreaming = {
    version: number;
    planId: string;
    updatedMs: number;
    route: { via: string; model: string; priced: boolean };
    jobs: DreamJob[];
};

type DreamSkip = { proposedId: string; name: string; reason: string };
type DreamStart = { dreaming: Dreaming | null; started: { proposedId: string; name: string; dreamId: string }[]; skipped: DreamSkip[] };

/** A pass that is still running: the panel keeps refreshing while one is. */
function dreamActive(job: DreamJob): boolean {
    return job.state === "queued" || job.state === "running" || job.state === "checking";
}

/** The plan's team, built on first ask and then read back with the person's choices. */
async function loadTeam(planId: string): Promise<TeamState> {
    const answer = await post<{ ok: true; team: TeamState }>("/api/v1/move-in/team", { planId });
    return answer.team;
}

/** Apply one edit to the proposal and return the state it left. */
async function editTeam(planId: string, edit: TeamEdit): Promise<TeamState> {
    const answer = await post<{ ok: true; team: TeamState }>("/api/v1/move-in/team/edit", { planId, edit });
    return answer.team;
}

/** The plan's domains, built on first ask and then read back with the person's edits. */
async function loadDomains(planId: string): Promise<DomainState> {
    const answer = await post<{ ok: true; domains: DomainState }>("/api/v1/move-in/domains", { planId });
    return answer.domains;
}

/** Apply one edit to the map and return the state it left. */
async function editDomains(planId: string, edit: DomainEdit): Promise<DomainState> {
    const answer = await post<{ ok: true; domains: DomainState }>("/api/v1/move-in/domains/edit", { planId, edit });
    return answer.domains;
}

/** POST a JSON body to srv and return its answer, or the reason it refused. */
/** A dry run over the chosen stores and folders, never reading the excluded paths, with whether a later step may use a model. */
async function startDryRun(tools: string[], folders: string[], exclusions: string[], model: boolean): Promise<{ inventory: Inventory; plan: PlanPaths }> {
    const answer = await post<{ ok: true; inventory: Inventory; plan: PlanPaths }>("/api/v1/move-in/inventory", {
        tools,
        extraFolders: folders,
        exclusions,
        model,
    });
    return { inventory: answer.inventory, plan: answer.plan };
}

/** The plan's dreaming jobs and their estimates; builds the record when it is not there yet. */
async function loadDreaming(planId: string): Promise<Dreaming | null> {
    const answer = await post<{ ok: true; dreaming?: Dreaming | null }>("/api/v1/move-in/dreams", { planId });
    return answer.dreaming ?? null;
}

/** The latest pass states from the read-only status route, for polling while a pass is running. */
async function loadDreamingStatus(): Promise<Dreaming | null> {
    const answer = await post<{ ok: true; dreaming?: Dreaming | null }>("/api/v1/move-in/status", {});
    return answer.dreaming ?? null;
}

/** Queue memory passes for one created agent (or all, with an empty id). */
async function startDreams(planId: string, proposedId: string): Promise<DreamStart> {
    const answer = await post<{ ok: true; dreaming?: Dreaming | null; started?: DreamStart["started"]; skipped?: DreamSkip[] }>(
        "/api/v1/move-in/dream",
        { planId, proposedId },
    );
    return { dreaming: answer.dreaming ?? null, started: answer.started ?? [], skipped: answer.skipped ?? [] };
}

/** Apply, reject or undo one pass from the panel. */
async function dreamAction(planId: string, proposedId: string, action: "apply" | "reject" | "revert"): Promise<Dreaming | null> {
    const answer = await post<{ ok: true; dreaming?: Dreaming | null }>("/api/v1/move-in/dream/action", { planId, proposedId, action });
    return answer.dreaming ?? null;
}

/** The import of a plan's sessions. */
async function importPlan(planId: string): Promise<ImportReport> {
    const answer = await post<{ ok: true; planId: string; report: ImportReport }>("/api/v1/move-in/ingest", { planId });
    return answer.report;
}

/** Make the approved agents, open their stopped tabs, seed the board and the Vault requests (§14.1). */
async function createAgents(planId: string, workspaceId?: string): Promise<CreateResult> {
    const answer = await post<{ ok: true } & CreateResult>("/api/v1/move-in/create", { planId, workspaceId });
    return {
        ready: answer.ready,
        created: answer.created,
        failed: answer.failed,
        environment: answer.environment,
        environmentNotes: answer.environmentNotes,
    };
}

/** Undo what the plan made, or keep the agents stopped; `keepRecord` keeps the report. */
async function undoMoveIn(planId: string, keepAgents: boolean, keepRecord: boolean): Promise<UndoResult> {
    return post<{ ok: true } & UndoResult>("/api/v1/move-in/undo", { planId, keepAgents, keepRecord });
}

/** Show the last dry run and import when the pane opens after one. */
async function restoreLast(
    setInventory: (value: Inventory) => void,
    setReport: (value: ImportReport) => void,
    setDomains: (value: DomainState) => void,
    setTeam: (value: TeamState) => void,
    setReady: (value: ReadyState | null) => void,
    setDreaming: (value: Dreaming | null) => void,
    setEnvironment: (value: MoveInEnvironment | null) => void,
    setVaultRequests: (value: VaultRequestRecord[]) => void,
    setOngoing: (value: SummaryOngoing | null) => void,
    planId = "",
): Promise<void> {
    try {
        const last = await post<{
            ok: true;
            inventory: Inventory | null;
            ingest: ImportReport | null;
            domains: DomainState | null;
            team: TeamState | null;
            ready: ReadyState | null;
            dreaming?: Dreaming | null;
            environment?: MoveInEnvironment | null;
            vaultRequests?: VaultRequestRecord[];
            ongoing?: SummaryOngoing | null;
        }>("/api/v1/move-in/status", planId ? { planId } : {});
        if (last.inventory) setInventory(last.inventory);
        if (last.ingest) setReport(last.ingest);
        if (last.domains) setDomains(last.domains);
        if (last.team) setTeam(last.team);
        if (last.ready) setReady(last.ready);
        if (last.dreaming) setDreaming(last.dreaming);
        if (last.environment !== undefined) setEnvironment(last.environment);
        if (last.vaultRequests) setVaultRequests(last.vaultRequests);
        if (last.ongoing !== undefined) setOngoing(last.ongoing);
    } catch {
        // No last run is not an error.
    }
}
/** A stamp as the date only: the inventory's ranges are day precision. */
export function formatDay(ms: number | null): string {
    if (ms == null || !Number.isFinite(ms)) return "—";
    return new Date(ms).toISOString().slice(0, 10);
}

/** The inventory panel: the totals, one line per tool, what could not be read, and the report. */
function InventoryPanel(props: {
    inventory: Inventory;
    plan: PlanPaths | null;
    report: ImportReport | null;
    ingesting: boolean;
    domains: ReturnType<typeof useDomains>;
    team: ReturnType<typeof useTeam>;
    ready: ReturnType<typeof useReady>;
    dreaming: ReturnType<typeof useDreaming>;
    environment: MoveInEnvironment | null;
    vaultRequests: VaultRequestRecord[];
    ongoing: SummaryOngoing | null;
    ongoingStores: SummaryOngoingStore[];
    onStartAgent: SummaryProps["onStartAgent"];
    onOpenBoard: SummaryProps["onOpenBoard"];
    onOngoing: SummaryProps["onOngoing"];
    onVaultAction: SummaryProps["onVaultAction"];
    onVaultFilled: () => void;
    onImport: () => void;
    onAgain: () => void;
}): JSX.Element {
    const summary = () => props.inventory.summary;
    return (
        <section class="move-in-panel" aria-labelledby="move-in-inventory-title" data-testid="move-in-inventory">
            <h2 id="move-in-inventory-title">{t("moveIn.inventory")}</h2>
            <p class="move-in-total">
                {t("moveIn.total", {
                    sessions: String(summary().sessions),
                    size: formatBytes(summary().bytes),
                    projects: String(summary().projects),
                })}
            </p>
            <Show when={summary().duplicates > 0}>
                <p class="move-in-muted">{t("moveIn.duplicates", { count: String(summary().duplicates) })}</p>
            </Show>
            <div class="move-in-table-wrap">
                <table class="move-in-table">
                    <thead>
                        <tr>
                            <th scope="col">{t("moveIn.colTool")}</th>
                            <th scope="col">{t("moveIn.colSessions")}</th>
                            <th scope="col">{t("moveIn.colRange")}</th>
                            <th scope="col">{t("moveIn.colSize")}</th>
                        </tr>
                    </thead>
                    <tbody>
                        <For each={props.inventory.tools.filter((line) => line.sessions > 0 || line.found)}>
                            {(line) => (
                                <tr>
                                    <th scope="row">
                                        {line.label}
                                        <Show when={line.limitNote}> <span class="move-in-muted">{line.limitNote}</span></Show>
                                    </th>
                                    <td>{line.sessions > 0 ? String(line.sessions) : t("moveIn.notFoundShort")}</td>
                                    <td>{line.sessions > 0 ? `${formatDay(line.startedMs)} – ${formatDay(line.endedMs)}` : "—"}</td>
                                    <td>{line.sessions > 0 ? formatBytes(line.bytes) : "—"}</td>
                                </tr>
                            )}
                        </For>
                    </tbody>
                </table>
            </div>
            <ProblemsList problems={props.inventory.problems} />
            <ImportPanel report={props.report} ingesting={props.ingesting} onImport={props.onImport} />
            <DomainsPanel domains={props.domains} onEdited={() => props.team.reset()} />
            <TeamPanel team={props.team} />
            <Show when={props.team.state() || props.ready.state()}>
                <ReadyPanel
                    team={props.team}
                    ready={props.ready}
                    environment={props.environment}
                    vaultRequests={props.vaultRequests}
                    domains={props.domains.state()?.domains ?? []}
                    dreaming={props.dreaming.state()}
                    ongoing={props.ongoing}
                    ongoingStores={props.ongoingStores}
                    onStartAgent={props.onStartAgent}
                    onOpenBoard={props.onOpenBoard}
                    onOngoing={props.onOngoing}
                    onVaultAction={props.onVaultAction}
                    onVaultFilled={props.onVaultFilled}
                />
            </Show>
            <Show when={(props.ready.state()?.agents.length ?? 0) > 0 && !props.ready.state()?.undoneMs}>
                <DreamingPanel dreaming={props.dreaming} />
            </Show>
            <Show when={props.plan}>{(paths) => <p class="move-in-muted move-in-report">{t("moveIn.report", { path: paths().inventory })}</p>}</Show>
            <div class="move-in-actions">
                <Button onClick={props.onAgain} data-testid="move-in-again">{t("moveIn.again")}</Button>
            </div>
        </section>
    );
}

/** The tag colour for how sure a grouping is. */
function confidenceTone(confidence: string): "ok" | "warn" | "neutral" {
    if (confidence === "clear") return "ok";
    if (confidence === "mixed") return "warn";
    return "neutral";
}

/** Run a call with the panel's busy flag and error line around it: the same shape for every action. */
async function settling<T>(
    setBusy: (value: boolean) => void,
    setError: (value: string | null) => void,
    work: () => Promise<T>,
): Promise<T | undefined> {
    setBusy(true);
    setError(null);
    try {
        return await work();
    } catch (e) {
        setError(String(e instanceof Error ? e.message : e));
        return undefined;
    } finally {
        setBusy(false);
    }
}

/** The map's state and its two calls. Its failures stay in its own section (#50115), beside the button that
 * was pressed, rather than only at the top of the pane where a scrolled reader would not see what failed. */
function useDomains(planId: () => string) {
    // A store, reconciled by domain id: an edit response carries freshly parsed objects for every row, and
    // applying them wholesale recreates each DomainRow (<For> keys by reference) — discarding a name being
    // typed in another row and its focus (#50118). Reconciling by id keeps each row's component and DOM node
    // and updates only the fields the response changed.
    const [store, setStore] = createStore<{ current: DomainState | null }>({ current: null });
    const state = () => store.current;
    const setState = (next: DomainState | null) =>
        next ? setStore("current", reconcile(next, { key: "id" })) : setStore("current", null);
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    // A request made for a plan that has since been replaced must not land: reset() (Run again / a fresh dry
    // run) clears the map, but a grouping or edit still in flight would otherwise restore the old plan's map
    // over the new plan — showing old sessions while edits go to the new plan id (#50119). Each request stamps
    // the generation and plan id it was made for; only a response still matching both is applied.
    let generation = 0;
    const build = async () => {
        const gen = generation;
        const forPlan = planId();
        const current = () => gen === generation && planId() === forPlan;
        setBusy(true);
        setError(null);
        try {
            const domains = await loadDomains(forPlan);
            if (current()) setState(domains);
        } catch (e) {
            if (current()) setError(String(e instanceof Error ? e.message : e));
        } finally {
            if (current()) setBusy(false);
        }
    };
    const edit = async (change: DomainEdit): Promise<boolean> => {
        const gen = generation;
        const forPlan = planId();
        const current = () => gen === generation && planId() === forPlan;
        try {
            const domains = await editDomains(forPlan, change);
            if (!current()) return false;
            setState(domains);
            setError(null);
            return true;
        } catch (e) {
            if (current()) setError(String(e instanceof Error ? e.message : e));
            return false;
        }
    };
    // A new plan (or a reset) starts clean: the old plan's failure must not show inside the new plan's section,
    // and anything still in flight for the old plan is dropped when it lands.
    const reset = () => {
        generation += 1;
        setState(null);
        setError(null);
        setBusy(false);
    };
    return { state, setState, busy, error, build, edit, reset };
}

/** The team's state and its two calls. Like the map, its failures stay in its own section (#50115): proposing
 * the team before grouping fails here, far below the pane-level error line. */
function useTeam(planId: () => string) {
    // Reconciled by agent id, as the map is by domain id (#50118): an edit's answer must not recreate the other
    // rows and drop a name being typed in one of them.
    const [store, setStore] = createStore<{ current: TeamState | null }>({ current: null });
    const state = () => store.current;
    const setState = (next: TeamState | null) =>
        next ? setStore("current", reconcile(next, { key: "id" })) : setStore("current", null);
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const build = async () => {
        setBusy(true);
        setError(null);
        try {
            setState(await loadTeam(planId()));
        } catch (e) {
            setError(String(e instanceof Error ? e.message : e));
        } finally {
            setBusy(false);
        }
    };
    const edit = async (change: TeamEdit): Promise<boolean> => {
        try {
            setState(await editTeam(planId(), change));
            setError(null);
            return true;
        } catch (e) {
            setError(String(e instanceof Error ? e.message : e));
            return false;
        }
    };
    const reset = () => {
        setState(null);
        setError(null);
    };
    return { state, setState, busy, error, build, edit, reset };
}

/** The ready step's state and its calls: make the approved agents, open one, and the undo. */
function useReady(planId: () => string, setError: (value: string | null) => void, onMade?: (result: CreateResult) => void) {
    const [state, setState] = createSignal<ReadyState | null>(null);
    const [busy, setBusy] = createSignal(false);
    const [failed, setFailed] = createSignal<CreateFailure[]>([]);
    const [confirming, setConfirming] = createSignal(false);
    const [undoResult, setUndoResult] = createSignal<UndoResult | null>(null);
    const make = async () => {
        const answer = await settling(setBusy, setError, () => createAgents(planId(), workspace()?.oid));
        if (!answer) return;
        setState(answer.ready);
        setFailed(answer.failed);
        setUndoResult(null);
        onMade?.(answer);
    };
    const undo = async (keepAgents: boolean, keepRecord = false) => {
        setConfirming(false);
        const answer = await settling(setBusy, setError, () => undoMoveIn(planId(), keepAgents, keepRecord));
        if (!answer) return;
        setState(answer.ready);
        setUndoResult(answer);
    };
    const open = async (agent: CreatedAgent) => {
        const reason = await openAgentInNewTab({ agent_id: agent.definitionId, name: agent.name });
        if (reason) setError(t("moveIn.ready.openFailed", { name: agent.name, reason }));
    };
    return { state, setState, busy, failed, confirming, setConfirming, undoResult, make, undo, open };
}

/** The dreaming step's state and its calls: estimate, start a pass, apply or undo it, and keep polling while one
 *  is running so the person watches progress. */
function useDreaming(planId: () => string, setError: (value: string | null) => void) {
    const [state, setState] = createSignal<Dreaming | null>(null);
    const [busy, setBusy] = createSignal(false);
    let timer: ReturnType<typeof setTimeout> | undefined;
    function stop() {
        if (timer) {
            clearTimeout(timer);
            timer = undefined;
        }
    }
    const active = () => (state()?.jobs ?? []).some(dreamActive);
    function schedule() {
        stop();
        if (!active()) return;
        timer = setTimeout(() => {
            void refresh();
        }, 1500);
    }
    async function refresh() {
        try {
            const dreaming = await loadDreamingStatus();
            if (dreaming) setState(dreaming);
            schedule();
        } catch (e) {
            setError(String(e instanceof Error ? e.message : e));
        }
    }
    /** Build (or refresh) the estimate once, when the plan has created agents and no dreaming record was read. */
    async function ensure() {
        if (!planId()) return;
        try {
            const dreaming = await loadDreaming(planId());
            if (dreaming) setState(dreaming);
            schedule();
        } catch (e) {
            setError(String(e instanceof Error ? e.message : e));
        }
    }
    onCleanup(stop);
    const start = async (proposedId: string) => {
        const answer = await settling(setBusy, setError, () => startDreams(planId(), proposedId));
        if (!answer) return;
        if (answer.dreaming) setState(answer.dreaming);
        if (answer.skipped.length > 0) setError(answer.skipped.map((skip) => `${skip.name}: ${skip.reason}`).join("; "));
        schedule();
    };
    const act = async (proposedId: string, action: "apply" | "reject" | "revert") => {
        const dreaming = await settling(setBusy, setError, () => dreamAction(planId(), proposedId, action));
        if (dreaming !== undefined) {
            if (dreaming) setState(dreaming);
            schedule();
        }
    };
    const reset = () => {
        stop();
        setState(null);
    };
    return { state, setState, busy, refresh, ensure, start, act, reset };
}

/** Load the stores this computer has; every store found is checked to start, a missing one is listed unchecked. */
async function loadStores(
    onStores: (list: StoreRow[]) => void,
    onChosen: (ids: Set<string>) => void,
    setError: (value: string | null) => void,
): Promise<void> {
    try {
        const answer = await post<{ ok: true; stores: StoreRow[] }>("/api/v1/move-in/stores", {});
        onStores(answer.stores);
        onChosen(new Set(answer.stores.filter((s) => s.found || s.repoLevel).map((s) => s.id)));
    } catch (e) {
        setError(String(e instanceof Error ? e.message : e));
    }
}

/** Toggle one store in the checked set, as a new set so the signal updates. */
function toggleChosen(
    chosen: () => Set<string>,
    setChosen: (value: Set<string>) => void,
    id: string,
): void {
    const next = new Set(chosen());
    next.has(id) ? next.delete(id) : next.add(id);
    setChosen(next);
}

/** Bring an already open Move in tab forward without starting its held agent. */
function showTab(workspaceId: string, tabId: string): void {
    WorkspaceService.SetActiveTab(workspaceId, tabId).catch(() => {});
}

/** The panel's signals and sub-hooks. */
function usePanelState() {
    const [stores, setStores] = createSignal<StoreRow[]>([]);
    const [chosen, setChosen] = createSignal<Set<string>>(new Set());
    const [folders, setFolders] = createSignal<string[]>([]);
    const [exclusions, setExclusions] = createSignal<string[]>([]);
    const [folderDraft, setFolderDraft] = createSignal("");
    const [model, setModel] = createSignal(false);
    const [inventory, setInventory] = createSignal<Inventory | null>(null);
    const [plan, setPlan] = createSignal<PlanPaths | null>(null);
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const [loaded, setLoaded] = createSignal(false);
    const [ingesting, setIngesting] = createSignal(false);
    const [report, setReport] = createSignal<ImportReport | null>(null);
    const summary = useSummaryState(() => inventory()?.planId ?? "", setError);
    const domains = useDomains(() => inventory()?.planId ?? "");
    const team = useTeam(() => inventory()?.planId ?? "");
    const ready = useReady(() => inventory()?.planId ?? "", setError, summary.applyCreate);
    const dreaming = useDreaming(() => inventory()?.planId ?? "", setError);
    return { stores, setStores, chosen, setChosen, folders, setFolders, exclusions, setExclusions, folderDraft, setFolderDraft, model, setModel, inventory, setInventory, plan, setPlan, busy, setBusy, error, setError, loaded, setLoaded, ingesting, setIngesting, report, setReport, summary, domains, team, ready, dreaming };
}

/** The panel's mount effect and its actions. */
function usePanelActions(ctx: PaneTabHostContext, s: ReturnType<typeof usePanelState>) {
    const { setStores, setChosen, setError, setInventory, setReport, setBusy, setLoaded, setIngesting, summary, domains, team, ready, dreaming } = s;
    const loadPanel = async () => {
        await loadStores(setStores, setChosen, setError);
        // A panel opened after a dry run shows that run rather than an empty form.
        await restoreLast(setInventory, setReport, domains.setState, team.setState, ready.setState, dreaming.setState, summary.setEnvironment, summary.setVaultRequests, summary.setOngoing);
        await summary.refreshOngoing();
        // A run started again from a reopened pane starts from what that run was given, not from every store found.
        const last = s.inventory()?.consent;
        if (last) {
            const choices = choicesFromConsent(last, s.stores());
            if (choices.chosen) s.setChosen(choices.chosen);
            s.setFolders(choices.folders);
            s.setExclusions(choices.exclusions);
            s.setModel(choices.model);
        }
        setLoaded(true);
    };
    onMount(() => {
        void loadPanel();
        ctx.setMeta({ "move-in:step": 1 }).catch(() => {});
    });
    // A newly created team gets its dreaming jobs built (the estimate) when the panel has not read them yet.
    createEffect(() => {
        if (ready.state() && !ready.state()?.undoneMs && !dreaming.state()) void dreaming.ensure();
    });
    const toggle = (id: string) => toggleChosen(s.chosen, s.setChosen, id);
    const addFolder = () => {
        const path = s.folderDraft().trim();
        if (!path) return;
        if (!s.folders().includes(path)) s.setFolders([...s.folders(), path]);
        s.setFolderDraft("");
    };
    const run = async () => {
        const answer = await settling(setBusy, setError, () => startDryRun([...s.chosen()], s.folders(), s.exclusions(), s.model()));
        if (!answer) return;
        setInventory(answer.inventory);
        s.setPlan(answer.plan);
        // A new plan has its own map; the old plan's ids are not this run's.
        domains.reset();
        team.reset();
        ready.setState(null);
        dreaming.reset();
        summary.clear();
    };
    const importAll = async () => {
        const report = await settling(setIngesting, setError, () => importPlan(s.inventory()?.planId ?? ""));
        if (report) setReport(report);
        void summary.refreshSummary();
        // An import after agents were created changes what their dreaming jobs can read: rebuild the jobs
        // so the panel picks the newly imported sessions up without a reload.
        if (ready.state() && !ready.state()?.undoneMs) void dreaming.ensure();
    };
    const reset = () => {
        setInventory(null);
        s.setPlan(null);
        setReport(null);
        domains.reset();
        team.reset();
        ready.setState(null);
        dreaming.reset();
        summary.clear();
    };
    return { toggle, addFolder, run, importAll, reset };
}

/** The panel's state and the calls it makes: the stores, the last run, and a new one. */
function usePanel(ctx: PaneTabHostContext) {
    const s = usePanelState();
    const a = usePanelActions(ctx, s);
    const { summary } = s;
    return {
        stores: s.stores,
        chosen: s.chosen,
        folders: s.folders,
        setFolders: s.setFolders,
        exclusions: s.exclusions,
        setExclusions: s.setExclusions,
        folderDraft: s.folderDraft,
        setFolderDraft: s.setFolderDraft,
        model: s.model,
        setModel: s.setModel,
        inventory: s.inventory,
        plan: s.plan,
        busy: s.busy,
        error: s.error,
        loaded: s.loaded,
        canRun: () => s.chosen().size > 0,
        ingesting: s.ingesting,
        report: s.report,
        domains: s.domains,
        team: s.team,
        ready: s.ready,
        dreaming: s.dreaming,
        environment: summary.environment,
        vaultRequests: summary.vaultRequests,
        ongoing: summary.ongoing,
        ongoingStores: summary.ongoingStores,
        toggle: a.toggle,
        addFolder: a.addFolder,
        run: a.run,
        importAll: a.importAll,
        reset: a.reset,
        startCreatedAgent: summary.startCreatedAgent,
        openBoard: summary.openBoard,
        changeOngoing: summary.changeOngoing,
        changeVault: summary.changeVault,
        refreshSummary: summary.refreshSummary,
    };
}

/** The map: one row per domain, with the evidence, and the edits that need no second pick. */
function DomainsPanel(props: {
    domains: {
        state: () => DomainState | null;
        busy: () => boolean;
        error: () => string | null;
        build: () => void | Promise<void>;
        edit: (edit: DomainEdit) => Promise<boolean>;
    };
    onEdited: () => void;
}): JSX.Element {
    // A change to the map makes the team proposal describe the old grouping: clear it so the person can
    // propose again from the map they just changed (the server rebuilds and keeps their choices).
    const edit = async (change: DomainEdit): Promise<boolean> => {
        const ok = await props.domains.edit(change);
        if (ok) props.onEdited();
        return ok;
    };
    // Grouping successfully also fixes the cause of a team error left by pressing Propose before any domains
    // existed, so it clears the stale team (and its error) the same way an edit does.
    const build = async () => {
        await props.domains.build();
        if (props.domains.state()) props.onEdited();
    };
    return (
        <div class="move-in-domains" data-testid="move-in-domains">
            <h2>{t("moveIn.domains.title")}</h2>
            <Show when={props.domains.error()}>
                <p class="move-in-error" role="alert">
                    {t("moveIn.error", { error: props.domains.error() ?? "" })}
                </p>
            </Show>
            <Show
                when={props.domains.state()}
                fallback={
                    <>
                        <p class="move-in-muted">{t("moveIn.domains.hint")}</p>
                        <div class="move-in-actions">
                            <Button tone="accent" pending="lock" disabled={props.domains.busy()} onClick={build} data-testid="move-in-group">
                                {props.domains.busy() ? t("moveIn.domains.reading") : t("moveIn.domains.run")}
                            </Button>
                        </div>
                    </>
                }
            >
                {(state) => (
                    <For each={state().domains}>
                        {(domain) => <DomainRow domain={domain} onEdit={edit} />}
                    </For>
                )}
            </Show>
        </div>
    );
}

/** One domain: its name (editable), the evidence, and whether it is included or private. */
function DomainRow(props: { domain: Domain; onEdit: (edit: DomainEdit) => Promise<boolean> }): JSX.Element {
    const [name, setName] = createSignal(props.domain.name);
    const save = async () => {
        const next = name().trim();
        if (!next || next === props.domain.name) {
            setName(props.domain.name);
            return;
        }
        // The row survives its own save now (the map reconciles by id), so show the saved (trimmed) name here;
        // a rejected rename puts the saved name back, so the input never shows a name the map does not have.
        if (await props.onEdit({ op: "rename", id: props.domain.id, name: next })) setName(next);
        else setName(props.domain.name);
    };
    return (
        <div
            classList={{ "move-in-domain": true, "move-in-domain-skipped": props.domain.skipped }}
            data-testid="move-in-domain-row"
            data-domain-id={props.domain.id}
            data-domain-name={props.domain.name}
            data-domain-private={props.domain.private ? "true" : "false"}
            data-domain-skipped={props.domain.skipped ? "true" : "false"}
            data-domain-folders={props.domain.folders.join("\n")}
        >
            <TextInput
                class="move-in-domain-name"
                value={name()}
                title={name()}
                aria-label={t("moveIn.domains.rename")}
                data-testid="move-in-domain-name"
                onInput={(e) => setName(e.currentTarget.value)}
                onBlur={() => void save()}
                onKeyDown={(e) => {
                    if (e.key === "Enter") void save();
                }}
            />
            <Tag tone={confidenceTone(props.domain.confidence)}>{t("moveIn.domains.confidence." + props.domain.confidence)}</Tag>
            <span class="move-in-muted">
                {t("moveIn.domains.evidenceSessions", { count: props.domain.sessions.length })} ·{" "}
                {t("moveIn.domains.evidenceFolders", { count: props.domain.folders.length })} ·{" "}
                {t("moveIn.domains.evidenceRange", {
                    from: formatDay(props.domain.firstMs),
                    to: formatDay(props.domain.lastMs),
                })}
            </span>
            <span class="move-in-domain-flags">
                <label class="move-in-domain-flag">
                    <input
                        type="checkbox"
                        checked={!props.domain.skipped}
                        data-testid="move-in-domain-include"
                        onChange={(e) => {
                            const input = e.currentTarget;
                            void props.onEdit({ op: "skip", id: props.domain.id, value: !input.checked }).then((ok) => {
                                if (!ok) input.checked = !props.domain.skipped;
                            });
                        }}
                    />
                    {t("moveIn.domains.include")}
                </label>
                <label class="move-in-domain-flag">
                    <input
                        type="checkbox"
                        checked={props.domain.private}
                        data-testid="move-in-domain-private-toggle"
                        onChange={(e) => {
                            const input = e.currentTarget;
                            void props.onEdit({ op: "private", id: props.domain.id, value: input.checked }).then((ok) => {
                                if (!ok) input.checked = props.domain.private;
                            });
                        }}
                    />
                    {t("moveIn.domains.private")}
                </label>
            </span>
            <Show when={props.domain.folders.length > 0}>
                <span class="move-in-path">{props.domain.folders.join(" · ")}</span>
            </Show>
        </div>
    );
}

/** The team proposal (§9): one agent per included domain, reviewed and chosen before anything is created. */
function TeamPanel(props: { team: ReturnType<typeof useTeam> }): JSX.Element {
    return (
        <div class="move-in-team" data-testid="move-in-team">
            <h2>{t("moveIn.team.title")}</h2>
            <Show when={props.team.error()}>
                <p class="move-in-error" role="alert">
                    {t("moveIn.error", { error: props.team.error() ?? "" })}
                </p>
            </Show>
            <Show
                when={props.team.state()}
                fallback={
                    <>
                        <p class="move-in-muted">{t("moveIn.team.hint")}</p>
                        <div class="move-in-actions">
                            <Button tone="accent" pending="lock" disabled={props.team.busy()} onClick={props.team.build} data-testid="move-in-propose-team">
                                {props.team.busy() ? t("moveIn.team.reading") : t("moveIn.team.run")}
                            </Button>
                        </div>
                    </>
                }
            >
                {(state) => (
                    <>
                        <p class="move-in-total">
                            {t("moveIn.team.chosen", {
                                count: String(state().agents.filter((agent) => agent.included).length),
                                total: String(state().agents.length),
                            })}
                        </p>
                        <For each={state().agents}>{(agent) => <TeamRow agent={agent} onEdit={props.team.edit} />}</For>
                    </>
                )}
            </Show>
        </div>
    );
}

/** The undo confirmation: remove the agents or keep them stopped, and whether to keep the record as a report. */
function ReadyUndo(props: { ready: ReturnType<typeof useReady> }): JSX.Element {
    const [keepRecord, setKeepRecord] = createSignal(false);
    return (
        <Show
            when={props.ready.confirming()}
            fallback={
                <div class="move-in-actions">
                    <Button tone="danger" disabled={props.ready.busy()} onClick={() => props.ready.setConfirming(true)} data-testid="move-in-undo">
                        {t("moveIn.ready.undo")}
                    </Button>
                </div>
            }
        >
            <p class="move-in-muted">{t("moveIn.ready.undoHint")}</p>
            <label class="move-in-summary__confirm">
                <input type="checkbox" checked={keepRecord()} onChange={(e) => setKeepRecord(e.currentTarget.checked)} />
                <span>{t("moveIn.ready.undoKeepRecord")}</span>
            </label>
            <div class="move-in-actions">
                <Button tone="danger" disabled={props.ready.busy()} onClick={() => props.ready.undo(false, keepRecord())} data-testid="move-in-undo-confirm-remove">
                    {t("moveIn.ready.undoRemove")}
                </Button>
                <Button disabled={props.ready.busy()} onClick={() => props.ready.undo(true, keepRecord())} data-testid="move-in-undo-confirm-keep">
                    {t("moveIn.ready.undoKeep")}
                </Button>
                <Button tone="quiet" onClick={() => props.ready.setConfirming(false)} data-testid="move-in-undo-cancel">
                    {t("moveIn.ready.cancel")}
                </Button>
            </div>
        </Show>
    );
}

/** One made agent in the ready list: its name, provider, Show/Open action and folder path. */
function CreatedAgentRow(props: {
    agent: CreatedAgent;
    tab: { workspaceId: string; tabId: string } | null;
    busy: boolean;
    onOpen: () => void;
}): JSX.Element {
    return (
        <li data-testid="move-in-created-agent" data-agent-name={props.agent.name} data-definition-id={props.agent.definitionId} data-proposed-id={props.agent.proposedId}>
            <span class="move-in-created-name">{props.agent.name}</span>
            <Tag tone="accent">{props.agent.provider}</Tag>
            <Button
                tone="accent"
                disabled={props.busy}
                onClick={() => (props.tab ? showTab(props.tab.workspaceId, props.tab.tabId) : props.onOpen())}
                data-testid="move-in-created-agent-open"
            >
                {props.tab ? t("moveIn.ready.show") : t("moveIn.ready.open")}
            </Button>
            <span class="move-in-path">{props.agent.workspace}</span>
        </li>
    );
}

/** The ready step (§14.1): make the approved agents, open one in a tab of its own, and undo what it made (§16). */
function ReadyPanel(props: {
    team: ReturnType<typeof useTeam>;
    ready: ReturnType<typeof useReady>;
    environment: MoveInEnvironment | null;
    vaultRequests: VaultRequestRecord[];
    domains: Domain[];
    dreaming: Dreaming | null;
    ongoing: SummaryOngoing | null;
    ongoingStores: SummaryOngoingStore[];
    onStartAgent: SummaryProps["onStartAgent"];
    onOpenBoard: SummaryProps["onOpenBoard"];
    onOngoing: SummaryProps["onOngoing"];
    onVaultAction: SummaryProps["onVaultAction"];
    onVaultFilled: () => void;
}): JSX.Element {
    const approved = () => props.team.state()?.agents.filter((agent) => agent.included).length ?? 0;
    const made = () => props.ready.state()?.agents ?? [];
    // Approved agents not yet made: a failed agent is not in the ready record, so it stays counted here and
    // the button stays enabled for a retry; once everything approved is made the count (and button) rests.
    const gone = () => props.ready.state()?.removed?.length ?? 0;
    const remaining = () => Math.max(0, approved() - made().length - gone());
    const undone = () => props.ready.state()?.undoneMs != null;
    return (
        <div class="move-in-ready" data-testid="move-in-ready" data-undone={undone() ? "true" : "false"}>
            <h2>{t("moveIn.ready.title")}</h2>
            <Show when={props.ready.undoResult()}>
                {(result) => (
                    <p class="move-in-muted">
                        {result().undone
                            ? t("moveIn.ready.removed", { agents: String(result().removed.length), folders: String(result().workspaces.length) })
                            : t("moveIn.ready.notUndone")}
                        <For each={result().notes}>{(note) => <span class="move-in-muted"> · {note}</span>}</For>
                    </p>
                )}
            </Show>
            <Show when={!undone()} fallback={<p class="move-in-muted">{t("moveIn.ready.undone")}</p>}>
                <p class="move-in-muted">{t("moveIn.ready.hint")}</p>
                <div class="move-in-actions">
                    <Button tone="accent" pending="lock" disabled={props.ready.busy() || remaining() === 0} onClick={props.ready.make} data-testid="move-in-create-agents">
                        {props.ready.busy() ? t("moveIn.ready.creating") : t("moveIn.ready.create", { count: remaining() })}
                    </Button>
                </div>
                <Show when={props.ready.failed().length > 0}>
                    <ul class="move-in-failures">
                        <For each={props.ready.failed()}>
                            {(failure) => <li>{t("moveIn.ready.failed", { name: failure.name, reason: failure.reason })}</li>}
                        </For>
                    </ul>
                </Show>
                <Show when={made().length > 0}>
                    <p class="move-in-total">{t("moveIn.ready.count", { count: made().length })}</p>
                    <ul class="move-in-created">
                        <For each={made()}>
                            {(agent) => (
                                <CreatedAgentRow
                                    agent={agent}
                                    tab={props.environment?.tabs.find((tab) => tab.proposedId === agent.proposedId) ?? null}
                                    busy={props.ready.busy()}
                                    onOpen={() => props.ready.open(agent)}
                                />
                            )}
                        </For>
                    </ul>
                </Show>
                <Show when={made().length > 0 || gone() > 0}>
                    <ReadyUndo ready={props.ready} />
                </Show>
                <Show when={made().length > 0}>
                    <MoveInSummaryFromSource
                        domains={props.domains}
                        agents={made()}
                        environment={props.environment}
                        dreaming={props.dreaming}
                        vaultRequests={props.vaultRequests.map((r) => ({
                            id: r.id,
                            kind: r.kind,
                            label: r.label,
                            why: r.why,
                            tool: r.tool,
                            sessionId: r.sessionId,
                            line: r.line,
                            status: r.status,
                        }))}
                        ongoing={props.ongoing}
                        ongoingStores={props.ongoingStores}
                        onStartAgent={props.onStartAgent}
                        onOpenBoard={props.onOpenBoard}
                        onOngoing={props.onOngoing}
                        onVaultAction={props.onVaultAction}
                        onVaultFilled={props.onVaultFilled}
                    />
                </Show>
            </Show>
        </div>
    );
}

/** The dreaming step (§10, §14 step 6): the estimate per agent, starting a pass, its result, and undo. */
function DreamingPanel(props: { dreaming: ReturnType<typeof useDreaming> }): JSX.Element {
    const jobs = () => props.dreaming.state()?.jobs ?? [];
    const active = () => jobs().some(dreamActive);
    const route = () => props.dreaming.state()?.route;
    return (
        <div class="move-in-dreams" data-testid="move-in-dreaming">
            <h2>{t("moveIn.dream.title")}</h2>
            <p class="move-in-muted">{t("moveIn.dream.hint")}</p>
            <Show when={route()}>
                {(r) => (
                    <p class="move-in-muted">
                        {t("moveIn.dream.route", {
                            model: r().model,
                            via: t(r().via === "bedrock" ? "moveIn.dream.viaBedrock" : "moveIn.dream.viaPlan"),
                        })}
                    </p>
                )}
            </Show>
            <Show when={jobs().length > 0}>
                <div class="move-in-actions">
                    <Button
                        tone="accent"
                        pending="lock"
                        disabled={props.dreaming.busy() || active() || !jobs().some((job) => job.canRun)}
                        onClick={() => props.dreaming.start("")}
                        data-testid="move-in-dream-all"
                    >
                        {active() ? t("moveIn.dream.running") : t("moveIn.dream.runAll")}
                    </Button>
                </div>
                <ul class="move-in-dream-jobs">
                    <For each={jobs()}>{(job) => <DreamJobRow job={job} dreaming={props.dreaming} />}</For>
                </ul>
            </Show>
        </div>
    );
}

/** A pass whose apply stopped part way: memory has changed, so it is finished or undone (as `dreams-model.ts` decides). */
function stoppedPartWay(job: DreamJob): boolean {
    return job.holdReason === "applying" || (job.canApply && job.canRevert);
}

/** What a pass proposed, its check counts, and why it is held or failed. */
function DreamJobDetail(props: { job: DreamJob }): JSX.Element {
    const detail = () => {
        if (stoppedPartWay(props.job)) return t("moveIn.dream.stopped");
        if (props.job.holdReason) return props.job.holdReason;
        if (props.job.error) return props.job.error;
        if (props.job.reason && props.job.state === "idle") return props.job.reason;
        return "";
    };
    const checkTotal = () => (props.job.checks.approved ?? 0) + (props.job.checks.refused ?? 0) + (props.job.checks.unchecked ?? 0);
    return (
        <>
            <Show when={detail()}>
                <p class="move-in-dream-detail">{detail()}</p>
            </Show>
            <Show when={checkTotal() > 0}>
                <span class="move-in-muted">
                    {t("moveIn.dream.checks", {
                        approved: String(props.job.checks.approved ?? 0),
                        refused: String(props.job.checks.refused ?? 0),
                        unchecked: String(props.job.checks.unchecked ?? 0),
                    })}
                </span>
            </Show>
            <Show when={props.job.ops.length > 0}>
                <details class="move-in-problems">
                    <summary>
                        {t("moveIn.dream.ops", {
                            count: String(props.job.ops.length),
                            applied: String(props.job.ops.filter((op) => op.applied).length),
                        })}
                    </summary>
                    <ul>
                        <For each={props.job.ops}>
                            {(op) => (
                                <li>
                                    <span class="move-in-path">
                                        {op.op} {op.file}
                                    </span>
                                    {" — "}
                                    {op.reason}
                                    <Show when={op.applied}>
                                        {" "}
                                        <Tag tone="ok">{t("moveIn.dream.applied")}</Tag>
                                    </Show>
                                </li>
                            )}
                        </For>
                    </ul>
                </details>
            </Show>
        </>
    );
}

/** One agent's memory pass: its estimate, state, what it wrote, and the buttons. */
function DreamJobRow(props: { job: DreamJob; dreaming: ReturnType<typeof useDreaming> }): JSX.Element {
    const est = () => props.job.estimate;
    const cost = () => {
        const e = est();
        if (e.costLowUsd == null || e.costHighUsd == null) return "";
        return t("moveIn.dream.cost", { low: e.costLowUsd.toFixed(2), high: e.costHighUsd.toFixed(2) });
    };
    return (
        <li classList={{ "move-in-dream-job": true, "move-in-dream-job-private": props.job.private }} data-testid="move-in-dream-job" data-proposed-id={props.job.proposedId} data-job-state={props.job.state}>
            <div class="move-in-dream-head">
                <span class="move-in-created-name">{props.job.agentName}</span>
                <Tag tone={dreamTone(props.job.state)} icon={dreamIcon(props.job.state)}>
                    {t(dreamStateKey(props.job.state))}
                </Tag>
                <span class="move-in-muted">
                    {t("moveIn.dream.evidence", {
                        found: String(est().sessionsFound),
                        total: String(est().sessions),
                        tokens: String(est().tokens),
                        passes: String(est().passes),
                    })}
                </span>
                <Show when={props.job.missingSessions > 0}>
                    <span class="move-in-muted">{t("moveIn.dream.missing", { count: String(props.job.missingSessions) })}</span>
                </Show>
                <Show when={cost()}>
                    <span class="move-in-muted">{cost()}</span>
                </Show>
            </div>
            <DreamJobDetail job={props.job} />
            <div class="move-in-actions">
                <Button
                    disabled={props.dreaming.busy() || !props.job.canRun}
                    onClick={() => props.dreaming.start(props.job.proposedId)}
                >
                    {t("moveIn.dream.run")}
                </Button>
                <Show when={props.job.canApply}>
                    <Button
                        tone="accent"
                        disabled={props.dreaming.busy()}
                        onClick={() => props.dreaming.act(props.job.proposedId, "apply")}
                    >
                        {t("moveIn.dream.apply")}
                    </Button>
                    <Show when={!stoppedPartWay(props.job)}>
                        <Button
                            tone="quiet"
                            disabled={props.dreaming.busy()}
                            onClick={() => props.dreaming.act(props.job.proposedId, "reject")}
                        >
                            {t("moveIn.dream.reject")}
                        </Button>
                    </Show>
                </Show>
                <Show when={props.job.canRevert}>
                    <Button
                        tone="danger"
                        disabled={props.dreaming.busy()}
                        onClick={() => props.dreaming.act(props.job.proposedId, "revert")}
                    >
                        {t("moveIn.dream.revert")}
                    </Button>
                </Show>
            </div>
        </li>
    );
}

/** One proposed agent: the chosen name, the evidence, and whether the person wants it. */
function TeamRow(props: { agent: ProposedAgent; onEdit: (edit: TeamEdit) => Promise<boolean> }): JSX.Element {
    const [name, setName] = createSignal(props.agent.name);
    const save = async () => {
        const next = name().trim();
        if (!next || next === props.agent.name) {
            setName(props.agent.name);
            return;
        }
        // The row survives its own save, so show the name the team now has: the saved one, or the old one when
        // the rename was refused.
        await props.onEdit({ op: "name", id: props.agent.id, name: next });
        setName(props.agent.name);
    };
    return (
        <div
            classList={{ "move-in-agent": true, "move-in-agent-skipped": !props.agent.included }}
            data-testid="move-in-team-row"
            data-proposed-id={props.agent.id}
            data-agent-name={props.agent.name}
            data-agent-included={props.agent.included ? "true" : "false"}
            data-agent-private={props.agent.private ? "true" : "false"}
            data-agent-workspace={props.agent.workspace}
        >
            <label class="move-in-agent-flag">
                <input
                    type="checkbox"
                    checked={props.agent.included}
                    data-testid="move-in-team-include"
                    onChange={(e) => {
                        const input = e.currentTarget;
                        void props.onEdit({ op: "include", id: props.agent.id, value: input.checked }).then((ok) => {
                            if (!ok) input.checked = props.agent.included;
                        });
                    }}
                />
                {t("moveIn.team.include")}
            </label>
            <TextInput
                class="move-in-agent-name"
                value={name()}
                title={name()}
                aria-label={t("moveIn.team.rename")}
                data-testid="move-in-team-name"
                onInput={(e) => setName(e.currentTarget.value)}
                onBlur={() => void save()}
                onKeyDown={(e) => {
                    if (e.key === "Enter") void save();
                }}
            />
            <Show when={props.agent.model}>
                {(model) => <Tag tone={props.agent.private ? "warn" : "ok"}>{model()}</Tag>}
            </Show>
            <span class="move-in-muted">
                {t("moveIn.team.evidenceSessions", { count: props.agent.sessions.length })} ·{" "}
                {t("moveIn.team.evidenceCorrections", { count: props.agent.instructions.length })}
            </span>
            <span class="move-in-path">
                {props.agent.workspace}
                <Show when={!props.agent.workspaceExists}> {t("moveIn.team.willCreate")}</Show>
            </span>
            <Show when={props.agent.instructions.length > 0}>
                <details class="move-in-instructions">
                    <summary>{t("moveIn.team.instructions", { count: props.agent.instructions.length })}</summary>
                    <ul>
                        <For each={props.agent.instructions}>{(instruction) => <li>{instruction.text}</li>}</For>
                    </ul>
                </details>
            </Show>
        </div>
    );
}

function MoveInView(props: { ctx: PaneTabHostContext }): JSX.Element {
    const panel = usePanel(props.ctx);

    return (
        <div class="move-in" tabIndex={0} data-testid="move-in-pane">
            <header class="move-in-header">
                <h1>{t("deeplinks.views.moveIn")}</h1>
                <p>{t("moveIn.subtitle")}</p>
            </header>

            <Show when={panel.error()}>
                <p class="move-in-error" role="alert">
                    {t("moveIn.error", { error: panel.error() ?? "" })}
                </p>
            </Show>

            <Show when={!panel.inventory()}>
                <ConsentPanel
                    stores={panel.stores()}
                    chosen={panel.chosen()}
                    folders={panel.folders()}
                    exclusions={panel.exclusions()}
                    folderDraft={panel.folderDraft()}
                    busy={panel.busy()}
                    loaded={panel.loaded()}
                    canRun={panel.canRun()}
                    model={panel.model()}
                    onModel={panel.setModel}
                    onToggle={panel.toggle}
                    onDraft={panel.setFolderDraft}
                    onAddFolder={panel.addFolder}
                    onRemoveFolder={(folder) => panel.setFolders(panel.folders().filter((f) => f !== folder))}
                    onRemoveExclusion={(path) => panel.setExclusions(panel.exclusions().filter((x) => x !== path))}
                    onRun={panel.run}
                />
            </Show>

            <Show when={panel.inventory()}>
                {(found) => (
                    <InventoryPanel
                        inventory={found()}
                        plan={panel.plan()}
                        report={panel.report()}
                        ingesting={panel.ingesting()}
                        domains={panel.domains}
                        team={panel.team}
                        ready={panel.ready}
                        dreaming={panel.dreaming}
                        environment={panel.environment()}
                        vaultRequests={panel.vaultRequests()}
                        ongoing={panel.ongoing()}
                        ongoingStores={panel.ongoingStores()}
                        onStartAgent={panel.startCreatedAgent}
                        onOpenBoard={panel.openBoard}
                        onOngoing={panel.changeOngoing}
                        onVaultAction={panel.changeVault}
                        onVaultFilled={() => void panel.refreshSummary()}
                        onImport={() => void panel.importAll()}
                        onAgain={panel.reset}
                    />
                )}
            </Show>
        </div>
    );
}

export const moveInPaneTab: PaneTabManifest = {
    apiVersion: 1,
    view: "move-in",
    get label() {
        return t("deeplinks.views.moveIn");
    },
    icon: "truck-ramp-box",
    defaultColor: "magenta",
    capabilities: { paneZoom: {} },
    create: (ctx) => ({ component: () => <MoveInView ctx={ctx} /> }),
};

export { MoveInView };
