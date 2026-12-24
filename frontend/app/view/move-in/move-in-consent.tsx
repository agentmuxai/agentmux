// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Move in consent, import and problem panels: what may be read, the run, and what the import did. */

import { t } from "@/app/i18n/i18n";
import { Button, Tag, TextInput } from "@/app/element/ui";
import { For, Show, type JSX } from "solid-js";
import type { ImportReport, Problem, StoreRow } from "./move-in";

function capabilityTone(capability: string): "ok" | "warn" | "neutral" {
    if (capability === "full") return "ok";
    if (capability === "partial" || capability === "binary") return "warn";
    return "neutral";
}

/** The paths the last run was told never to read, each with a way to let a run read it again. */
function ExcludedPaths(props: { paths: string[]; onRemove: (path: string) => void }): JSX.Element {
    return (
        <Show when={props.paths.length > 0}>
            <h2>{t("moveIn.excluded")}</h2>
            <p class="move-in-muted">{t("moveIn.excludedHint")}</p>
            <ul class="move-in-folders" data-testid="move-in-exclusions">
                <For each={props.paths}>
                    {(path) => (
                        <li>
                            <span class="move-in-path">{path}</span>
                            <Button variant="link" onClick={() => props.onRemove(path)} aria-label={t("moveIn.remove", { path })}>
                                {t("moveIn.removeLabel")}
                            </Button>
                        </li>
                    )}
                </For>
            </ul>
        </Show>
    );
}

/** The folders added to a run, each with a way to take it off again. */
function FolderList(props: { folders: string[]; onRemove: (folder: string) => void }): JSX.Element {
    return (
        <ul class="move-in-folders">
            <For each={props.folders}>
                {(folder) => (
                    <li>
                        <span class="move-in-path">{folder}</span>
                        <Button variant="link" onClick={() => props.onRemove(folder)} aria-label={t("moveIn.remove", { path: folder })}>
                            {t("moveIn.removeLabel")}
                        </Button>
                    </li>
                )}
            </For>
        </ul>
    );
}

/** The consent panel: what may be read, the folders added, and the run. */
export function ConsentPanel(props: {
    stores: StoreRow[];
    chosen: Set<string>;
    folders: string[];
    exclusions: string[];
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
    onRemoveExclusion: (path: string) => void;
    onRun: () => void | Promise<void>;
}): JSX.Element {
    return (
        <section class="move-in-panel" aria-labelledby="move-in-consent-title" data-testid="move-in-consent" data-loaded={props.loaded ? "true" : "false"}>
            <h2 id="move-in-consent-title">{t("moveIn.consent.title")}</h2>
            <p>{t("moveIn.consent.reads")}</p>
            <Show when={props.loaded && props.stores.length === 0}>
                <p class="move-in-muted">{t("moveIn.noStores")}</p>
            </Show>
            <ul class="move-in-stores">
                <For each={props.stores}>
                    {(store) => (
                        <li classList={{ "move-in-store": true, "move-in-store-missing": !store.found && !store.repoLevel }}>
                            <label>
                                <input
                                    type="checkbox"
                                    checked={props.chosen.has(store.id)}
                                    data-testid={`move-in-store-${store.id}`}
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
                            <Show when={!store.found && !store.repoLevel}>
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
                    data-testid="move-in-folder-input"
                />
                <Button onClick={props.onAddFolder} data-testid="move-in-folder-add">{t("moveIn.add")}</Button>
            </div>
            <FolderList folders={props.folders} onRemove={props.onRemoveFolder} />

            <ExcludedPaths paths={props.exclusions} onRemove={props.onRemoveExclusion} />

            <label class="move-in-consent-model">
                <input type="checkbox" checked={props.model} data-testid="move-in-model-toggle" onChange={(e) => props.onModel(e.currentTarget.checked)} />
                {t("moveIn.consent.model")}
            </label>
            <p class="move-in-muted">{t("moveIn.consent.modelHint")}</p>

            <div class="move-in-actions">
                <Button tone="accent" pending="lock" disabled={props.busy || !props.canRun} onClick={props.onRun} data-testid="move-in-run-dry-run">
                    {props.busy ? t("moveIn.reading") : t("moveIn.run")}
                </Button>
            </div>
            <p class="move-in-muted">{t("moveIn.footnote")}</p>
        </section>
    );
}

/** What could not be read, with its path and the reason (the same list the plan keeps). */
export function ProblemsList(props: { problems: Problem[] }): JSX.Element {
    return (
        <Show when={props.problems.length > 0}>
            <details class="move-in-problems" data-testid="move-in-inventory-problems">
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

/** The import: the one action that writes into AgentMux's own history store, and what it did. */
export function ImportPanel(props: { report: ImportReport | null; ingesting: boolean; onImport: () => void }): JSX.Element {
    return (
        <div class="move-in-import" data-testid="move-in-import">
            <h2>{t("moveIn.import.title")}</h2>
            <Show
                when={props.report}
                fallback={
                    <>
                        <p class="move-in-muted">{t("moveIn.import.hint")}</p>
                        <div class="move-in-actions">
                            <Button tone="accent" pending="lock" disabled={props.ingesting} onClick={props.onImport} data-testid="move-in-import-run">
                                {props.ingesting ? t("moveIn.import.reading") : t("moveIn.import.run")}
                            </Button>
                        </div>
                    </>
                }
            >
                {(report) => (
                    <>
                        <p class="move-in-total" data-testid="move-in-import-result">
                            {t("moveIn.import.result", {
                                imported: String(report().imported),
                                skipped: String(report().skipped),
                                appended: String(report().appended),
                                failed: String(report().failed.length),
                            })}
                        </p>
                        <div class="move-in-actions">
                            <Button pending="lock" disabled={props.ingesting} onClick={props.onImport} data-testid="move-in-import-again">
                                {props.ingesting ? t("moveIn.import.reading") : t("moveIn.import.again")}
                            </Button>
                        </div>
                        <Show when={report().withheld.length > 0}>
                            <p class="move-in-muted">{t("moveIn.import.withheld", { count: report().withheld.length })}</p>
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
