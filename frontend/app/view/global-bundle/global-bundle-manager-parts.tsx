// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The parts of the Memory pane's Global section (global-bundle-manager.tsx lays them out): the tile grid, with
// one tile per entry, the CLAUDE.md reference, the delivered preview and the add tile, what was removed, and the
// full view of one tile with its header.

import { createMemo, For, Show, type Accessor, type JSX } from "solid-js";

import { t } from "@/app/i18n/i18n";
import { Button as UiButton } from "@/app/element/ui";
import { MemoryTile } from "@/app/view/native-memory/MemoryTile";
import { formatFileAge } from "@/app/view/native-memory/MemoryFileCard";
import { tokensTitle } from "@/app/view/native-memory/memory-tokens";
import { estimateTokenCount } from "@/util/format-count";
import { Button } from "@/element/button";
import { agentKindLabel, removedByLabel, utf8Bytes, type GlobalBundleViewModel, type GlobalMemoryView } from "./global-bundle-model";
import { GlobalMemoryFullView } from "./GlobalMemoryFullView";
import { GlobalMemoryImportBanner } from "./GlobalMemoryImportBanner";
import { GlobalMemoryTokenStrip } from "./GlobalMemoryTokenStrip";
import type { GlobalBundleManagerState } from "./global-bundle-manager-state";

/** The open view's name for the header. An entry removed elsewhere while it is open keeps the last name it had, as
 *  its view keeps the last copy; "" for an id the list never had. */
function createViewTitle(model: GlobalBundleViewModel, view: Accessor<GlobalMemoryView>): Accessor<string> {
    const entryName = createMemo<{ id: string; name: string } | null>((last) => {
        const v = view();
        if (v.kind !== "entry") return null;
        const entry = model.openEntryAtom();
        if (entry) return { id: v.id, name: entry.name };
        return last?.id === v.id ? last : null;
    }, null);
    return () => viewTitle(model, view(), entryName()?.name ?? "");
}

function viewTitle(model: GlobalBundleViewModel, view: GlobalMemoryView, entryName: string): string {
    switch (view.kind) {
        case "new":
            return t("globalMemory.grid.newMemory");
        case "claude-config":
            return "CLAUDE.md";
        case "preview":
            return t("globalMemory.grid.delivered", { kind: agentKindLabel(model.agentKindAtom()) });
        case "entry":
            return entryName;
    }
}

/** The words AgentMux's own entries start with (srv's operator-config-seed.json). */
const BUILT_IN_PREFIX = "AgentMux Operator Config: ";

/** What a tile calls its entry. A built-in one is named without the shared start, which is all a tile cut at one line
 *  showed: the tile's badge already sets it apart, and the full name stays in the hover, the accessible name and the open
 *  view. A person's own entry keeps its whole name. */
function tileNames(entry: { name: string; is_system: boolean }): { title: string; fullTitle?: string } {
    if (!entry.is_system || !entry.name.startsWith(BUILT_IN_PREFIX)) return { title: entry.name };
    return { title: entry.name.slice(BUILT_IN_PREFIX.length), fullTitle: entry.name };
}

/** One tile per entry (system-tier first, then ordinary in injection order). */
function EntryTiles(part: { s: GlobalBundleManagerState }): JSX.Element {
    const { model, memoryEntries, deliveredTokens, entryMeta, openView, dragId, dropTargetId, dragHandlers } = part.s;
    // See the top-of-file comment in global-bundle-manager.tsx for why they're one set, not two.
    return (
        <For each={memoryEntries()}>
            {(entry) => (
                <MemoryTile
                    icon={entry.is_system ? "fa-shield-halved" : "fa-file-lines"}
                    {...tileNames(entry)}
                    monoTitle={false}
                    badges={
                        entry.is_system
                            ? [{ label: t("globalMemory.grid.system"), variant: "accent" }]
                            : model.sharedIdsAtom().has(entry.id)
                              ? [{ label: t("globalMemory.grid.shared"), icon: "fa-share-nodes", variant: "accent" }]
                              : []
                    }
                    tokens={deliveredTokens(entry)}
                    tokensTitle={
                        deliveredTokens(entry) != null
                            ? tokensTitle(
                                  deliveredTokens(entry) ?? 0,
                                  model.tokensByIdAtom().get(entry.id)?.size_bytes,
                              )
                            : undefined
                    }
                    meta={entryMeta(entry)}
                    onSelect={() => openView({ kind: "entry", id: entry.id })}
                    testId="global-memory-tile"
                    data={{ id: entry.id, kind: entry.is_system ? "system" : "entry" }}
                    classList={{
                        "memory-file-card--dragging": dragId() === entry.id,
                        "memory-file-card--drop-target": dropTargetId() === entry.id,
                    }}
                    {...dragHandlers(entry)}
                />
            )}
        </For>
    );
}

/** Read-only reference display of the CLAUDE.md in the isolated config dir a default spawned agent actually
 *  launches with (CLAUDE_CONFIG_DIR). NOT part of AgentMux's own Global Memory composition. See
 *  docs/specs/SPEC_SURFACE_CLAUDE_GLOBAL_CONFIG_2026_08_24.md §7. */
function ClaudeConfigTile(part: { s: GlobalBundleManagerState }): JSX.Element {
    const { model, openView } = part.s;
    return (
        <Show when={model.claudeGlobalConfigAtom()}>
            {(cfg) => (
                <MemoryTile
                    icon="fa-file-code"
                    title="CLAUDE.md"
                    badges={[{ label: t("globalMemory.grid.readOnly"), icon: "fa-lock", variant: "accent" }]}
                    tokens={cfg().exists ? estimateTokenCount(cfg().content ?? "") : undefined}
                    tokensTitle={
                        cfg().exists
                            ? tokensTitle(estimateTokenCount(cfg().content ?? ""), utf8Bytes(cfg().content ?? ""))
                            : undefined
                    }
                    meta={cfg().exists ? t("globalMemory.grid.providerConfig") : t("globalMemory.grid.noFile")}
                    onSelect={() => openView({ kind: "claude-config" })}
                    testId="global-memory-tile"
                    data={{ kind: "claude-config" }}
                    ariaLabel={t("globalMemory.grid.claudeAria", { path: cfg().path })}
                />
            )}
        </Show>
    );
}

/** What a chosen kind of agent is delivered, and how many entries that is. */
function PreviewTile(part: { s: GlobalBundleManagerState }): JSX.Element {
    const { model, memoryEntries, openView } = part.s;
    return (
        <MemoryTile
            icon="fa-layer-group"
            title={t("globalMemory.grid.delivered", { kind: agentKindLabel(model.agentKindAtom()) })}
            monoTitle={false}
            tokens={model.deliveredTotalsAtom()?.total}
            tokensTitle={
                model.deliveredTotalsAtom()
                    ? tokensTitle(model.deliveredTotalsAtom()?.total ?? 0, utf8Bytes(model.previewAtom()))
                    : undefined
            }
            meta={(() => {
                const n = model.deliveredTotalsAtom()?.count ?? memoryEntries().length;
                return t("globalMemory.grid.entries", { count: n });
            })()}
            onSelect={() => openView({ kind: "preview" })}
            classList={{ "memory-file-card--action": true }}
            testId="global-memory-tile"
            data={{ kind: "preview" }}
        />
    );
}

function AddTile(part: { s: GlobalBundleManagerState }): JSX.Element {
    const { openView } = part.s;
    return (
        <MemoryTile
            icon="fa-plus"
            title={t("globalMemory.grid.add")}
            monoTitle={false}
            meta={t("globalMemory.grid.addMeta")}
            onSelect={() => openView({ kind: "new" })}
            classList={{ "memory-file-card--action": true }}
            testId="global-memory-tile"
            data={{ kind: "add" }}
        />
    );
}

/** What was taken out of Global Memory: kept in history, so it can come back. */
function RemovedSection(part: { s: GlobalBundleManagerState }): JSX.Element {
    const { model } = part.s;
    return (
        <Show when={model.removedAtom().length > 0}>
            <section class="global-bundle-removed" data-testid="global-memory-removed">
                <h3 class="global-bundle-removed-title">{t("globalMemory.grid.removed")}</h3>
                <p class="global-bundle-removed-hint">
                    {t("globalMemory.grid.removedHint")}
                </p>
                <For each={model.removedAtom()}>
                    {(entry) => (
                        <div class="global-bundle-removed-row" data-id={entry.id}>
                            <span class="global-bundle-removed-name">{entry.name}</span>
                            <span class="global-bundle-removed-meta">
                                {t("globalMemory.grid.removedBy", { who: removedByLabel(entry.removed_by), age: formatFileAge(entry.removed_at) })}
                            </span>
                            <Button onClick={() => model.restore(entry)}>{t("globalMemory.grid.restore")}</Button>
                        </div>
                    )}
                </For>
            </section>
        </Show>
    );
}

export function MemoryGrid(part: { s: GlobalBundleManagerState }): JSX.Element {
    const { model, memoryEntries } = part.s;
    return (
        <div class="native-memory-manager-file-grid-view global-bundle-grid-view">
            <p class="global-bundle-intro">
                {t("globalMemory.grid.intro")}
            </p>

            <GlobalMemoryTokenStrip model={model} />

            <GlobalMemoryImportBanner onImported={() => void model.refresh()} />

            <Show when={model.errorAtom()}>
                <div class="global-bundle-error">{model.errorAtom()}</div>
            </Show>

            <div class="native-memory-manager-file-grid global-bundle-grid">
                <EntryTiles s={part.s} />
                <ClaudeConfigTile s={part.s} />
                <PreviewTile s={part.s} />
                <AddTile s={part.s} />
            </div>

            <Show when={memoryEntries().length === 0}>
                <div class="global-bundle-empty">{t("globalMemory.grid.empty")}</div>
            </Show>

            <RemovedSection s={part.s} />
        </div>
    );
}

/** One tile opened: the Personal Memory back/breadcrumb header, one level deep here, and its full view. */
export function FullViewPane(part: { s: GlobalBundleManagerState; view: Accessor<GlobalMemoryView> }): JSX.Element {
    const { model, back } = part.s;
    const title = createViewTitle(model, part.view);
    return (
        <div class="native-memory-manager-detail global-bundle-detail">
            {/* The Personal Memory back/breadcrumb header
                (native-memory-manager.tsx), one level deep here. */}
            <div class="native-memory-manager-header">
                <UiButton class="native-memory-manager-back" density="compact" pending={false} onClick={back}>
                    {t("globalMemory.grid.back")}
                </UiButton>
                <span class="native-memory-manager-crumbs">
                    <span class="native-memory-manager-agent-name">{t("globalMemory.grid.crumb")}</span>
                    <Show when={title()}>
                        <span class="native-memory-manager-crumb-sep" aria-hidden="true">
                            {"·"}
                        </span>
                        <span class="native-memory-manager-filename global-bundle-crumb-name">{title()}</span>
                    </Show>
                </span>
            </div>
            <Show when={model.errorAtom()}>
                <div class="global-bundle-error">{model.errorAtom()}</div>
            </Show>
            <div class="native-memory-manager-body native-memory-manager-body--pinned">
                <GlobalMemoryFullView model={model} />
            </div>
        </div>
    );
}
