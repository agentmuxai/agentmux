// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Move in pane, first half: the read-only dry run (§5, §6.4, §14). It shows the history stores this
//! build knows, lets the person choose what may be read and adds folders for repository transcripts and
//! export zips, then runs discovery and shows the inventory. Nothing is imported and no source is touched;
//! the only thing written is the run's own plan under the AgentMux data directory.

import type { PaneTabHostContext, PaneTabManifest } from "@/app/store/pane-tab-registry";
import { authHeaders } from "@/app/store/auth-headers";
import { t } from "@/app/i18n/i18n";
import { Button, Tag, TextInput } from "@/app/element/ui";
import { getWebServerEndpoint } from "@/util/endpoints";
import { formatBytes } from "@/util/format-bytes";
import { createSignal, For, onMount, Show, type JSX } from "solid-js";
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

/** A dry run over the chosen stores and folders. */
async function startDryRun(tools: string[], folders: string[]): Promise<{ inventory: Inventory; plan: PlanPaths }> {
    const answer = await post<{ ok: true; inventory: Inventory; plan: PlanPaths }>("/api/v1/move-in/inventory", {
        tools,
        extraFolders: folders,
        exclusions: [],
        model: false,
    });
    return { inventory: answer.inventory, plan: answer.plan };
}

/** The import of a plan's sessions. */
async function importPlan(planId: string): Promise<ImportReport> {
    const answer = await post<{ ok: true; planId: string; report: ImportReport }>("/api/v1/move-in/ingest", { planId });
    return answer.report;
}

/** Show the last dry run and import when the pane opens after one. */
async function restoreLast(setInventory: (value: Inventory) => void, setReport: (value: ImportReport) => void): Promise<void> {
    try {
        const last = await post<{ ok: true; inventory: Inventory | null; ingest: ImportReport | null }>("/api/v1/move-in/status", {});
        if (last.inventory) setInventory(last.inventory);
        if (last.ingest) setReport(last.ingest);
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

/** The panel's state and the calls it makes: the stores, the last run, and a new one. */
function usePanel(ctx: PaneTabHostContext) {
    const [stores, setStores] = createSignal<StoreRow[]>([]);
    const [chosen, setChosen] = createSignal<Set<string>>(new Set());
    const [folders, setFolders] = createSignal<string[]>([]);
    const [folderDraft, setFolderDraft] = createSignal("");
    const [inventory, setInventory] = createSignal<Inventory | null>(null);
    const [plan, setPlan] = createSignal<PlanPaths | null>(null);
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const [loaded, setLoaded] = createSignal(false);
    const [ingesting, setIngesting] = createSignal(false);
    const [report, setReport] = createSignal<ImportReport | null>(null);

    onMount(() => {
        void (async () => {
            try {
                const answer = await post<{ ok: true; stores: StoreRow[] }>("/api/v1/move-in/stores", {});
                setStores(answer.stores);
                // Every store this computer has is checked to start; a missing one is listed unchecked.
                setChosen(new Set(answer.stores.filter((s) => s.found || s.repoLevel).map((s) => s.id)));
            } catch (e) {
                setError(String(e instanceof Error ? e.message : e));
            }
            // A panel opened after a dry run shows that run rather than an empty form.
            await restoreLast(setInventory, setReport);
            setLoaded(true);
        })();
        ctx.setMeta({ "move-in:step": 1 }).catch(() => {});
    });

    const toggle = (id: string) => {
        const next = new Set(chosen());
        if (next.has(id)) next.delete(id);
        else next.add(id);
        setChosen(next);
    };

    const addFolder = () => {
        const path = folderDraft().trim();
        if (!path) return;
        if (!folders().includes(path)) setFolders([...folders(), path]);
        setFolderDraft("");
    };

    const run = async () => {
        setBusy(true);
        setError(null);
        try {
            const answer = await startDryRun([...chosen()], folders());
            setInventory(answer.inventory);
            setPlan(answer.plan);
        } catch (e) {
            setError(String(e instanceof Error ? e.message : e));
        } finally {
            setBusy(false);
        }
    };

    const importAll = async () => {
        setIngesting(true);
        setError(null);
        try {
            setReport(await importPlan(inventory()?.planId ?? ""));
        } catch (e) {
            setError(String(e instanceof Error ? e.message : e));
        } finally {
            setIngesting(false);
        }
    };

    const reset = () => {
        setInventory(null);
        setPlan(null);
        setReport(null);
    };

    return {
        stores,
        chosen,
        folders,
        setFolders,
        folderDraft,
        setFolderDraft,
        inventory,
        plan,
        busy,
        error,
        loaded,
        canRun: () => chosen().size > 0,
        ingesting,
        report,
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
                            <button type="button" class="move-in-run" disabled={props.ingesting} onClick={props.onImport}>
                                {props.ingesting ? t("moveIn.import.reading") : t("moveIn.import.run")}
                            </button>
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
                            <button type="button" class="move-in-run" disabled={props.ingesting} onClick={props.onImport}>
                                {props.ingesting ? t("moveIn.import.reading") : t("moveIn.import.again")}
                            </button>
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
