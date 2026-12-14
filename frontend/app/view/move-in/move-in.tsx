// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Move in pane, first half: the read-only dry run (§5, §6.4, §14). It shows the history stores this
//! build knows, lets the person choose what may be read and adds folders for repository transcripts and
//! export zips, then runs discovery and shows the inventory. Nothing is imported and no source is touched;
//! the only thing written is the run's own plan under the AgentMux data directory.

import type { PaneTabHostContext, PaneTabManifest } from "@/app/store/pane-tab-registry";
import { openAgentInNewTab } from "@/app/store/agent-runtime-live";
import { authHeaders } from "@/app/store/auth-headers";
import { t } from "@/app/i18n/i18n";
import { Button, Tag, TextInput } from "@/app/element/ui";
import { getWebServerEndpoint } from "@/util/endpoints";
import { formatBytes } from "@/util/format-bytes";
import { createEffect, createSignal, For, onCleanup, onMount, Show, type JSX } from "solid-js";
import "./move-in.scss";

/** A store the srv side knows, with the paths it resolved to on this computer. */
type StoreRow = {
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

type Problem = { tool: string; path: string; reason: string };

type Inventory = {
    planId: string;
    createdMs: number;
    os: string;
    tools: ToolLine[];
    problems: Problem[];
    summary: { sessions: number; parsed: number; duplicates: number; failed: number; bytes: number; projects: number };
};

type PlanPaths = { dir: string; plan: string; inventory: string };

/** What an import run did (§7): counts only, never a value. */
type ImportReport = {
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
type ReadyState = { version: number; planId: string; createdMs: number; undoneMs: number | null; agents: CreatedAgent[] };

/** What a create call did. */
type CreateResult = { ready: ReadyState; created: CreatedAgent[]; failed: CreateFailure[] };

/** What an undo removed, and what it left. */
type UndoResult = { ready: ReadyState | null; removed: string[]; workspaces: string[]; notes: string[]; undone: boolean };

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
async function post<T>(route: string, body: unknown): Promise<T> {
    const res = await fetch(`${getWebServerEndpoint()}${route}`, {
        method: "POST",
        headers: authHeaders({ "Content-Type": "application/json" }),
        body: JSON.stringify(body),
    });
    const json = await res.json().catch(() => null);
    if (!res.ok || !json?.ok) {
        throw new Error((json?.error as string | undefined) ?? `HTTP ${res.status}`);
    }
    return json as T;
}

/** A dry run over the chosen stores and folders, with whether a later step may use a model. */
async function startDryRun(tools: string[], folders: string[], model: boolean): Promise<{ inventory: Inventory; plan: PlanPaths }> {
    const answer = await post<{ ok: true; inventory: Inventory; plan: PlanPaths }>("/api/v1/move-in/inventory", {
        tools,
        extraFolders: folders,
        exclusions: [],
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

/** Make the approved agents, one at a time, and say what was made and what was not. */
async function createAgents(planId: string): Promise<CreateResult> {
    const answer = await post<{ ok: true } & CreateResult>("/api/v1/move-in/create", { planId });
    return { ready: answer.ready, created: answer.created, failed: answer.failed };
}

/** Remove what the ready step made, or only forget the record when the person keeps the agents. */
async function undoMoveIn(planId: string, keepAgents: boolean): Promise<UndoResult> {
    return post<{ ok: true } & UndoResult>("/api/v1/move-in/undo", { planId, keepAgents });
}

/** Show the last dry run and import when the pane opens after one. */
async function restoreLast(
    setInventory: (value: Inventory) => void,
    setReport: (value: ImportReport) => void,
    setDomains: (value: DomainState) => void,
    setTeam: (value: TeamState) => void,
    setReady: (value: ReadyState | null) => void,
    setDreaming: (value: Dreaming | null) => void,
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
        }>("/api/v1/move-in/status", {});
        if (last.inventory) setInventory(last.inventory);
        if (last.ingest) setReport(last.ingest);
        if (last.domains) setDomains(last.domains);
        if (last.team) setTeam(last.team);
        if (last.ready) setReady(last.ready);
        if (last.dreaming) setDreaming(last.dreaming);
    } catch {
        // No last run is not an error.
    }
}
/** A stamp as the date only: the inventory's ranges are day precision. */
export function formatDay(ms: number | null): string {
    if (ms == null || !Number.isFinite(ms)) return "—";
    return new Date(ms).toISOString().slice(0, 10);
}

/** The tag colour for a store's capability: a full store is fine, a partial or binary one needs a look. */
function capabilityTone(capability: string): "ok" | "warn" | "neutral" {
    if (capability === "full") return "ok";
    if (capability === "partial" || capability === "binary") return "warn";
    return "neutral";
}

/** The consent panel: what may be read, the folders added, and the run. */
function ConsentPanel(props: {
    stores: StoreRow[];
    chosen: Set<string>;
    folders: string[];
    folderDraft: string;
    busy: boolean;
    loaded: boolean;
    canRun: boolean;
    model: boolean;
    onModel: (value: boolean) => void;
    onToggle: (id: string) => void;
    onDraft: (value: string) => void;
    onAddFolder: () => void;
    onRemoveFolder: (folder: string) => void;
    onRun: () => void | Promise<void>;
}): JSX.Element {
    return (
        <section class="move-in-panel" aria-labelledby="move-in-consent-title">
            <h2 id="move-in-consent-title">{t("moveIn.consent.title")}</h2>
            <p>{t("moveIn.consent.reads")}</p>
            <Show when={props.loaded && props.stores.length === 0}>
                <p class="move-in-muted">{t("moveIn.noStores")}</p>
            </Show>
            <ul class="move-in-stores">
                <For each={props.stores}>
                    {(store) => (
                        <li classList={{ "move-in-store": true, "move-in-store-missing": !store.found }}>
                            <label>
                                <input
                                    type="checkbox"
                                    checked={props.chosen.has(store.id)}
                                    onChange={() => props.onToggle(store.id)}
                                    aria-label={t("moveIn.include", { store: store.label })}
                                />
                                <span class="move-in-store-label">{store.label}</span>
                            </label>
                            <Tag tone={capabilityTone(store.capability)}>{store.capability}</Tag>
                            <Show when={store.limitNote}>
                                <span class="move-in-muted">{store.limitNote}</span>
                            </Show>
                            <Show when={store.repoLevel}>
                                <span class="move-in-muted">{t("moveIn.repoLevel")}</span>
                            </Show>
                            <Show when={!store.repoLevel}>
                                <span class="move-in-path">{store.paths.join(" · ")}</span>
                            </Show>
                            <Show when={!store.found}>
                                <span class="move-in-muted">{t("moveIn.notFound")}</span>
                            </Show>
                        </li>
                    )}
                </For>
            </ul>

            <h2>{t("moveIn.extra")}</h2>
            <p class="move-in-muted">{t("moveIn.extraHint")}</p>
            <div class="move-in-add">
                <TextInput
                    value={props.folderDraft}
                    placeholder={t("moveIn.extraPlaceholder")}
                    onInput={(e) => props.onDraft(e.currentTarget.value)}
                    onKeyDown={(e) => {
                        if (e.key === "Enter") props.onAddFolder();
                    }}
                    aria-label={t("moveIn.extra")}
                />
                <Button onClick={props.onAddFolder}>{t("moveIn.add")}</Button>
            </div>
            <ul class="move-in-folders">
                <For each={props.folders}>
                    {(folder) => (
                        <li>
                            <span class="move-in-path">{folder}</span>
                            <Button variant="link" onClick={() => props.onRemoveFolder(folder)} aria-label={t("moveIn.remove", { path: folder })}>
                                {t("moveIn.removeLabel")}
                            </Button>
                        </li>
                    )}
                </For>
            </ul>

            <label class="move-in-consent-model">
                <input type="checkbox" checked={props.model} onChange={(e) => props.onModel(e.currentTarget.checked)} />
                {t("moveIn.consent.model")}
            </label>
            <p class="move-in-muted">{t("moveIn.consent.modelHint")}</p>

            <div class="move-in-actions">
                <Button tone="accent" pending="lock" disabled={props.busy || !props.canRun} onClick={props.onRun}>
                    {props.busy ? t("moveIn.reading") : t("moveIn.run")}
                </Button>
            </div>
            <p class="move-in-muted">{t("moveIn.footnote")}</p>
        </section>
    );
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
    onImport: () => void;
    onAgain: () => void;
}): JSX.Element {
    const summary = () => props.inventory.summary;
    return (
        <section class="move-in-panel" aria-labelledby="move-in-inventory-title">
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
            <DomainsPanel domains={props.domains} onEdited={() => props.team.setState(null)} />
            <TeamPanel team={props.team} />
            <Show when={props.team.state() || props.ready.state()}>
                <ReadyPanel team={props.team} ready={props.ready} />
            </Show>
            <Show when={(props.ready.state()?.agents.length ?? 0) > 0 && !props.ready.state()?.undoneMs}>
                <DreamingPanel dreaming={props.dreaming} />
            </Show>
            <Show when={props.plan}>{(paths) => <p class="move-in-muted move-in-report">{t("moveIn.report", { path: paths().inventory })}</p>}</Show>
            <div class="move-in-actions">
                <Button onClick={props.onAgain}>{t("moveIn.again")}</Button>
            </div>
        </section>
    );
}

/** What could not be read, with its path and the reason (the same list the plan keeps). */
function ProblemsList(props: { problems: Problem[] }): JSX.Element {
    return (
        <Show when={props.problems.length > 0}>
            <details class="move-in-problems">
                <summary>{t("moveIn.problems", { count: String(props.problems.length) })}</summary>
                <ul>
                    <For each={props.problems.slice(0, 200)}>
                        {(problem) => (
                            <li>
                                <span class="move-in-path">{problem.path}</span> — {problem.reason}
                            </li>
                        )}
                    </For>
                </ul>
            </details>
        </Show>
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

/** The map's state and its two calls. */
function useDomains(planId: () => string, setError: (value: string | null) => void) {
    const [state, setState] = createSignal<DomainState | null>(null);
    const [busy, setBusy] = createSignal(false);
    const build = async () => {
        setBusy(true);
        setError(null);
        try {
            setState(await loadDomains(planId()));
        } catch (e) {
            setError(String(e instanceof Error ? e.message : e));
        } finally {
            setBusy(false);
        }
    };
    const edit = async (change: DomainEdit): Promise<boolean> => {
        try {
            setState(await editDomains(planId(), change));
            return true;
        } catch (e) {
            setError(String(e instanceof Error ? e.message : e));
            return false;
        }
    };
    return { state, setState, busy, build, edit };
}

/** The team's state and its two calls. */
function useTeam(planId: () => string, setError: (value: string | null) => void) {
    const [state, setState] = createSignal<TeamState | null>(null);
    const [busy, setBusy] = createSignal(false);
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
            return true;
        } catch (e) {
            setError(String(e instanceof Error ? e.message : e));
            return false;
        }
    };
    return { state, setState, busy, build, edit };
}

/** The ready step's state and its calls: make the approved agents, open one, and the undo. */
function useReady(planId: () => string, setError: (value: string | null) => void) {
    const [state, setState] = createSignal<ReadyState | null>(null);
    const [busy, setBusy] = createSignal(false);
    const [failed, setFailed] = createSignal<CreateFailure[]>([]);
    const [confirming, setConfirming] = createSignal(false);
    const [undoResult, setUndoResult] = createSignal<UndoResult | null>(null);
    const make = async () => {
        const answer = await settling(setBusy, setError, () => createAgents(planId()));
        if (!answer) return;
        setState(answer.ready);
        setFailed(answer.failed);
        setUndoResult(null);
    };
    const undo = async (keepAgents: boolean) => {
        setConfirming(false);
        const answer = await settling(setBusy, setError, () => undoMoveIn(planId(), keepAgents));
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

/** The panel's state and the calls it makes: the stores, the last run, and a new one. */
function usePanel(ctx: PaneTabHostContext) {
    const [stores, setStores] = createSignal<StoreRow[]>([]);
    const [chosen, setChosen] = createSignal<Set<string>>(new Set());
    const [folders, setFolders] = createSignal<string[]>([]);
    const [folderDraft, setFolderDraft] = createSignal("");
    const [model, setModel] = createSignal(false);
    const [inventory, setInventory] = createSignal<Inventory | null>(null);
    const [plan, setPlan] = createSignal<PlanPaths | null>(null);
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const [loaded, setLoaded] = createSignal(false);
    const [ingesting, setIngesting] = createSignal(false);
    const [report, setReport] = createSignal<ImportReport | null>(null);
    const domains = useDomains(() => inventory()?.planId ?? "", setError);
    const team = useTeam(() => inventory()?.planId ?? "", setError);
    const ready = useReady(() => inventory()?.planId ?? "", setError);
    const dreaming = useDreaming(() => inventory()?.planId ?? "", setError);

    onMount(() => {
        void (async () => {
            await loadStores(setStores, setChosen, setError);
            // A panel opened after a dry run shows that run rather than an empty form.
            await restoreLast(setInventory, setReport, domains.setState, team.setState, ready.setState, dreaming.setState);
            setLoaded(true);
        })();
        ctx.setMeta({ "move-in:step": 1 }).catch(() => {});
    });

    // A newly created team gets its dreaming jobs built (the estimate) when the panel has not read them yet.
    createEffect(() => {
        if (ready.state() && !ready.state()?.undoneMs && !dreaming.state()) void dreaming.ensure();
    });

    const toggle = (id: string) => toggleChosen(chosen, setChosen, id);

    const addFolder = () => {
        const path = folderDraft().trim();
        if (!path) return;
        if (!folders().includes(path)) setFolders([...folders(), path]);
        setFolderDraft("");
    };

    const run = async () => {
        const answer = await settling(setBusy, setError, () => startDryRun([...chosen()], folders(), model()));
        if (!answer) return;
        setInventory(answer.inventory);
        setPlan(answer.plan);
        // A new plan has its own map; the old plan's ids are not this run's.
        domains.setState(null);
        team.setState(null);
        ready.setState(null);
        dreaming.reset();
    };

    const importAll = async () => {
        const report = await settling(setIngesting, setError, () => importPlan(inventory()?.planId ?? ""));
        if (report) setReport(report);
    };

    const reset = () => {
        setInventory(null);
        setPlan(null);
        setReport(null);
        domains.setState(null);
        team.setState(null);
        ready.setState(null);
        dreaming.reset();
    };

    return {
        stores,
        chosen,
        folders,
        setFolders,
        folderDraft,
        setFolderDraft,
        model,
        setModel,
        inventory,
        plan,
        busy,
        error,
        loaded,
        canRun: () => chosen().size > 0,
        ingesting,
        report,
        domains,
        team,
        ready,
        dreaming,
        toggle,
        addFolder,
        run,
        importAll,
        reset,
    };
}

/** The import: the one action that writes into AgentMux's own history store, and what it did. */
function ImportPanel(props: { report: ImportReport | null; ingesting: boolean; onImport: () => void }): JSX.Element {
    return (
        <div class="move-in-import">
            <h2>{t("moveIn.import.title")}</h2>
            <Show
                when={props.report}
                fallback={
                    <>
                        <p class="move-in-muted">{t("moveIn.import.hint")}</p>
                        <div class="move-in-actions">
                            <Button tone="accent" pending="lock" disabled={props.ingesting} onClick={props.onImport}>
                                {props.ingesting ? t("moveIn.import.reading") : t("moveIn.import.run")}
                            </Button>
                        </div>
                    </>
                }
            >
                {(report) => (
                    <>
                        <p class="move-in-total">
                            {t("moveIn.import.result", {
                                imported: String(report().imported),
                                skipped: String(report().skipped),
                                appended: String(report().appended),
                                failed: String(report().failed.length),
                            })}
                        </p>
                        <div class="move-in-actions">
                            <Button pending="lock" disabled={props.ingesting} onClick={props.onImport}>
                                {props.ingesting ? t("moveIn.import.reading") : t("moveIn.import.again")}
                            </Button>
                        </div>
                        <Show when={report().withheld.length > 0}>
                            <p class="move-in-muted">{t("moveIn.import.withheld", { count: String(report().withheld.length) })}</p>
                        </Show>
                        <Show when={report().failed.length > 0}>
                            <details class="move-in-problems">
                                <summary>{t("moveIn.problems", { count: String(report().failed.length) })}</summary>
                                <ul>
                                    <For each={report().failed.slice(0, 200)}>
                                        {(failed) => (
                                            <li>
                                                <span class="move-in-path">{failed.path}</span> — {failed.reason}
                                            </li>
                                        )}
                                    </For>
                                </ul>
                            </details>
                        </Show>
                    </>
                )}
            </Show>
        </div>
    );
}

/** The map: one row per domain, with the evidence, and the edits that need no second pick. */
function DomainsPanel(props: {
    domains: { state: () => DomainState | null; busy: () => boolean; build: () => void | Promise<void>; edit: (edit: DomainEdit) => Promise<boolean> };
    onEdited: () => void;
}): JSX.Element {
    // A change to the map makes the team proposal describe the old grouping: clear it so the person can
    // propose again from the map they just changed (the server rebuilds and keeps their choices).
    const edit = async (change: DomainEdit): Promise<boolean> => {
        const ok = await props.domains.edit(change);
        if (ok) props.onEdited();
        return ok;
    };
    return (
        <div class="move-in-domains">
            <h2>{t("moveIn.domains.title")}</h2>
            <Show
                when={props.domains.state()}
                fallback={
                    <>
                        <p class="move-in-muted">{t("moveIn.domains.hint")}</p>
                        <div class="move-in-actions">
                            <Button tone="accent" pending="lock" disabled={props.domains.busy()} onClick={props.domains.build}>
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
        // A rejected rename puts the saved name back, so the input never shows a name the map does not have.
        if (!(await props.onEdit({ op: "rename", id: props.domain.id, name: next }))) setName(props.domain.name);
    };
    return (
        <div classList={{ "move-in-domain": true, "move-in-domain-skipped": props.domain.skipped }}>
            <TextInput
                class="move-in-domain-name"
                value={name()}
                title={name()}
                aria-label={t("moveIn.domains.rename")}
                onInput={(e) => setName(e.currentTarget.value)}
                onBlur={() => void save()}
                onKeyDown={(e) => {
                    if (e.key === "Enter") void save();
                }}
            />
            <Tag tone={confidenceTone(props.domain.confidence)}>{t("moveIn.domains.confidence." + props.domain.confidence)}</Tag>
            <span class="move-in-muted">
                {t("moveIn.domains.evidence", {
                    count: String(props.domain.sessions.length),
                    folders: String(props.domain.folders.length),
                    from: formatDay(props.domain.firstMs),
                    to: formatDay(props.domain.lastMs),
                })}
            </span>
            <span class="move-in-domain-flags">
                <label class="move-in-domain-flag">
                    <input
                        type="checkbox"
                        checked={!props.domain.skipped}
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
        <div class="move-in-team">
            <h2>{t("moveIn.team.title")}</h2>
            <Show
                when={props.team.state()}
                fallback={
                    <>
                        <p class="move-in-muted">{t("moveIn.team.hint")}</p>
                        <div class="move-in-actions">
                            <Button tone="accent" pending="lock" disabled={props.team.busy()} onClick={props.team.build}>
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

/** The ready step (§14.1): make the approved agents, open one in a tab of its own, and undo what it made (§16). */
function ReadyPanel(props: { team: ReturnType<typeof useTeam>; ready: ReturnType<typeof useReady> }): JSX.Element {
    const approved = () => props.team.state()?.agents.filter((agent) => agent.included).length ?? 0;
    const made = () => props.ready.state()?.agents ?? [];
    const undone = () => props.ready.state()?.undoneMs != null;
    return (
        <div class="move-in-ready">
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
                    <Button tone="accent" pending="lock" disabled={props.ready.busy() || approved() === 0} onClick={props.ready.make}>
                        {props.ready.busy() ? t("moveIn.ready.creating") : t("moveIn.ready.create", { count: String(approved()) })}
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
                    <p class="move-in-total">{t("moveIn.ready.count", { count: String(made().length) })}</p>
                    <ul class="move-in-created">
                        <For each={made()}>
                            {(agent) => (
                                <li>
                                    <span class="move-in-created-name">{agent.name}</span>
                                    <Tag tone="ok">{agent.provider}</Tag>
                                    <Button disabled={props.ready.busy()} onClick={() => props.ready.open(agent)}>
                                        {t("moveIn.ready.open")}
                                    </Button>
                                    <span class="move-in-path">{agent.workspace}</span>
                                </li>
                            )}
                        </For>
                    </ul>
                    <Show
                        when={props.ready.confirming()}
                        fallback={
                            <div class="move-in-actions">
                                <Button tone="danger" disabled={props.ready.busy()} onClick={() => props.ready.setConfirming(true)}>
                                    {t("moveIn.ready.undo")}
                                </Button>
                            </div>
                        }
                    >
                        <p class="move-in-muted">{t("moveIn.ready.undoHint")}</p>
                        <div class="move-in-actions">
                            <Button tone="danger" disabled={props.ready.busy()} onClick={() => props.ready.undo(false)}>
                                {t("moveIn.ready.undoRemove")}
                            </Button>
                            <Button disabled={props.ready.busy()} onClick={() => props.ready.undo(true)}>
                                {t("moveIn.ready.undoKeep")}
                            </Button>
                            <Button tone="quiet" onClick={() => props.ready.setConfirming(false)}>
                                {t("moveIn.ready.cancel")}
                            </Button>
                        </div>
                    </Show>
                </Show>
            </Show>
        </div>
    );
}

/** The tag tone for a dreaming pass state: done, waiting/running, or needs a look. */
function dreamTone(state: string): "ok" | "warn" | "neutral" {
    if (state === "applied" || state === "partly_applied") return "ok";
    if (state === "ready" || state === "queued" || state === "running" || state === "checking") return "warn";
    return "neutral";
}

/** The dreaming step (§10, §14 step 6): the estimate per agent, starting a pass, its result, and undo. */
function DreamingPanel(props: { dreaming: ReturnType<typeof useDreaming> }): JSX.Element {
    const jobs = () => props.dreaming.state()?.jobs ?? [];
    const active = () => jobs().some(dreamActive);
    const route = () => props.dreaming.state()?.route;
    return (
        <div class="move-in-dreams">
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

/** What a pass proposed, its check counts, and why it is held or failed. */
function DreamJobDetail(props: { job: DreamJob }): JSX.Element {
    const detail = () => {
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

/** The state's dictionary key: a Dreams state `partly_applied` becomes `partly-applied` (keys allow no underscore). */
function dreamStateKey(state: string): string {
    return "moveIn.dream.state." + state.replace(/_/g, "-");
}

/** A small icon so a pass state reads without relying on the tag's colour alone, in every theme. */
function dreamIcon(state: string): string | undefined {
    switch (state) {
        case "applied":
        case "partly_applied":
            return "circle-check";
        case "ready":
            return "hourglass-half";
        case "queued":
            return "clock";
        case "running":
        case "checking":
            return "spinner";
        case "refused":
            return "ban";
        case "rejected":
            return "xmark";
        case "reverted":
            return "rotate-left";
        case "held":
            return "pause";
        case "failed":
            return "triangle-exclamation";
        default:
            return undefined;
    }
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
        <li classList={{ "move-in-dream-job": true, "move-in-dream-job-private": props.job.private }}>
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
                    <Button
                        tone="quiet"
                        disabled={props.dreaming.busy()}
                        onClick={() => props.dreaming.act(props.job.proposedId, "reject")}
                    >
                        {t("moveIn.dream.reject")}
                    </Button>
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
        if (!(await props.onEdit({ op: "name", id: props.agent.id, name: next }))) setName(props.agent.name);
    };
    return (
        <div classList={{ "move-in-agent": true, "move-in-agent-skipped": !props.agent.included }}>
            <label class="move-in-agent-flag">
                <input
                    type="checkbox"
                    checked={props.agent.included}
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
                {t("moveIn.team.evidence", {
                    sessions: String(props.agent.sessions.length),
                    corrections: String(props.agent.instructions.length),
                })}
            </span>
            <span class="move-in-path">
                {props.agent.workspace}
                <Show when={!props.agent.workspaceExists}> {t("moveIn.team.willCreate")}</Show>
            </span>
            <Show when={props.agent.instructions.length > 0}>
                <details class="move-in-instructions">
                    <summary>{t("moveIn.team.instructions", { count: String(props.agent.instructions.length) })}</summary>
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
        <div class="move-in" tabIndex={0}>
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
