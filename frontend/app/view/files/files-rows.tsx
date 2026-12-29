// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Files pane's rows: a details row, a grid tile and the rename box that sits in either, with the
 * sizes the windowed list lays them out at. Split out of files-view.tsx.
 */

import { useFitToPane } from "@/app/backdrop/pane-fit";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import type { Touch } from "@/app/store/touched-files";
import type { FsEntry } from "@/types/rpc/FsEntry";
import type { FsGitState } from "@/types/rpc/FsGitState";
import { formatBytes } from "@/util/format-bytes";
import { createEffect, createSignal, on, onCleanup, onMount, Show, type JSX } from "solid-js";
import { type FilesModel, windowsNames } from "./files-model";
import { nameProblem, stemLength } from "./files-path";
import { extensionOf } from "./files-sort";
import { cachedThumbnail, hasThumbnail, thumbnail } from "./files-thumbs";
import { labelOf, type TreeRow } from "@/app/fs/tree/tree-rows";
import { TypeIcon } from "./files-type-icon";
export const ROW_HEIGHT = 24;
/** A grid tile's box (thumbnail and a two-line name). */
export const TILE_W = 112;
export const TILE_H = 132;
export const OVERSCAN = 8;


/** "just now", "5 min ago", "3 h ago", "yesterday", else the date. */
export function formatModified(ms: number | undefined, now: number = Date.now()): string {
    if (ms == null) return "";
    const diff = now - ms;
    if (diff < 0) return new Date(ms).toLocaleDateString();
    const min = Math.floor(diff / 60_000);
    if (min < 1) return t("filesRows.justNow");
    if (min < 60) return t("filesRows.minAgo", { n: String(min) });
    const h = Math.floor(min / 60);
    if (h < 24) return t("filesRows.hAgo", { n: String(h) });
    if (h < 48) return t("filesRows.yesterday");
    return new Date(ms).toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" });
}

/** Who changed a row's file, and when; for a folder, who changed something inside it. */
function touchTip(isDir: boolean, touch: Touch): string {
    const params = { agent: touch.agentName, when: formatModified(touch.at), tool: touch.tool };
    return isDir ? t("filesRows.touchedInside", params) : t("filesRows.touched", params);
}

function kindOf(e: FsEntry): string {
    if (e.is_dir) return e.is_symlink ? t("filesRows.folderLink") : t("filesRows.folder");
    const ext = extensionOf(e.name);
    const base = ext ? t("filesRows.extFile", { ext: ext.toUpperCase() }) : t("filesRows.file");
    return e.is_symlink ? t("filesRows.kindLink", { kind: base }) : base;
}

/** The letter beside a name and what it means (spec §12, git decorations).
 *  A folder shows the most pressing state of what's inside it. */
const gitMarks = (): Record<Exclude<FsGitState, "ignored">, { letter: string; title: string }> => ({
    untracked: { letter: "U", title: t("filesRows.git.untracked") },
    added: { letter: "A", title: t("filesRows.git.added") },
    renamed: { letter: "R", title: t("filesRows.git.renamed") },
    deleted: { letter: "D", title: t("filesRows.git.deleted") },
    modified: { letter: "M", title: t("filesRows.git.modified") },
    conflicted: { letter: "!", title: t("filesRows.git.conflicted") },
});

/** A tree row's indent and the chevron that opens or closes its folder (a file gets the chevron's room, empty). */
function TreeIndent(props: { row: TreeRow; onToggle?: () => void }): JSX.Element {
    return (
        <>
            <span class="files-tree-indent" style={{ width: `${props.row.depth * 16}px` }} />
            <Show when={props.row.expandable} fallback={<span class="files-twisty files-twisty-none" />}>
                <i
                    class={`fa fa-chevron-${props.row.expanded ? "down" : "right"} files-twisty`}
                    role="button"
                    aria-label={props.row.expanded ? t("files.tree.close", { name: props.row.label }) : t("files.tree.open", { name: props.row.label })}
                    aria-expanded={props.row.expanded}
                    onClick={(e) => {
                        e.stopPropagation();
                        props.onToggle?.();
                    }}
                    onDblClick={(e) => e.stopPropagation()}
                />
            </Show>
        </>
    );
}

export function FileRow(props: {
    model: FilesModel;
    entry: FsEntry;
    index: number;
    selected: boolean;
    focused: boolean;
    renaming: boolean;
    onClick: (e: MouseEvent) => void;
    onOpen: () => void;
    onContextMenu: (e: MouseEvent) => void;
    onRenameDone: () => void;
    onDragStart: (e: DragEvent) => void;
    onPointerDown?: (e: PointerEvent) => void;
    onDragEnd: () => void;
    git?: FsGitState;
    touch?: Touch;
    onDragOver: () => void;
    dropTarget: boolean;
    /** In the tree view: the row's depth and whether it is open; `onToggle` opens or closes it. */
    tree?: TreeRow;
    onToggle?: () => void;
    /** A found row: the folder it is in, from the shown folder, shown after its name ("" at the first level). */
    where?: string;
    /** In a column of the columns view: the name alone (and an arrow on a folder), no size, date or kind. */
    inColumn?: { id?: string; onPath: boolean };
}): JSX.Element {
    const fit = useFitToPane();
    return (
        <div
            id={props.inColumn?.id ?? `files-${props.model.blockId}-row-${props.index}`}
            class="files-row"
            data-name={props.entry.name}
            classList={{
                "files-row-in-column": !!props.inColumn,
                "files-row-onpath": !!props.inColumn?.onPath && !props.selected,
                "files-row-selected": props.selected,
                "files-row-focused": props.focused,
                "files-row-hidden": props.entry.hidden,
                "files-row-ignored": props.git === "ignored",
                "files-row-droptarget": props.dropTarget,
            }}
            role="row"
            aria-rowindex={props.index + 2}
            aria-selected={props.selected}
            style={{ top: `${props.index * ROW_HEIGHT}px` }}
            onClick={props.onClick}
            onDblClick={props.onOpen}
            onContextMenu={props.onContextMenu}
            draggable={!props.renaming}
            onPointerDown={props.onPointerDown}
            onDragStart={props.onDragStart}
            onDragOver={props.onDragOver}
            onDragEnd={props.onDragEnd}
            {...tip(props.entry.error ?? (props.entry.link_target ? `→ ${props.entry.link_target}` : undefined))}
        >
            <div class="files-cell files-col-name" role="gridcell" aria-level={props.tree ? props.tree.depth + 1 : undefined}>
                <Show when={props.tree}>{(row) => <TreeIndent row={row()} onToggle={props.onToggle} />}</Show>
                <span class="files-icon-box"><TypeIcon model={props.model} entry={props.entry} cssPx={16} glyphClass="files-icon" /></span>
                <Show when={props.entry.is_symlink}>
                    <i class="fa fa-share files-link-mark" aria-label={t("filesRows.link")} />
                </Show>
                <Show when={props.touch}>
                    {(touch) => (
                        <span
                            class="files-touch"
                            style={touch().color ? { "background-color": fit(touch().color) } : undefined}
                            {...tip(touchTip(props.entry.is_dir, touch()))}
                            aria-label={t("filesRows.changedBy", { agent: touch().agentName })}
                        />
                    )}
                </Show>
                <Show when={props.renaming} fallback={<span class="files-name" classList={{ "files-name--found": !!props.where }}>{props.tree?.label ?? labelOf(props.entry.name)}</span>}>
                    <RenameInput model={props.model} entry={props.entry} onDone={props.onRenameDone} />
                </Show>
                <Show when={props.where}>
                    <span class="files-where" {...tip(props.where)}>{props.where}</span>
                </Show>
                <Show when={props.entry.error}>
                    <i class="fa fa-triangle-exclamation files-entry-error" aria-label={props.entry.error} />
                </Show>
                <Show when={props.git && props.git !== "ignored" && gitMarks()[props.git]}>
                    {(mark) => (
                        <span class={`files-git files-git-${props.git}`} {...tip(mark().title)} aria-label={mark().title}>
                            {mark().letter}
                        </span>
                    )}
                </Show>
                <Show when={props.inColumn && props.entry.is_dir && !props.entry.is_symlink}>
                    <i class="fa fa-chevron-right files-column-arrow" aria-hidden="true" />
                </Show>
            </div>
            <Show when={!props.inColumn}>
                <FileRowDetails entry={props.entry} />
            </Show>
        </div>
    );
}

/** A details row's modified, size and kind cells. */
function FileRowDetails(props: { entry: FsEntry }): JSX.Element {
    return (
        <>
            <div class="files-cell files-col-modified" role="gridcell">
                {formatModified(props.entry.mtime)}
            </div>
            <div class="files-cell files-col-size" role="gridcell">
                {props.entry.is_dir || props.entry.size == null ? "" : formatBytes(props.entry.size)}
            </div>
            <div class="files-cell files-col-kind" role="gridcell">
                {kindOf(props.entry)}
            </div>
        </>
    );
}

/** One tile of the grid view: a thumbnail for an image, else a big icon,
 *  and the name below it. Same handlers as a details row. */
export function GridTile(props: {
    model: FilesModel;
    entry: FsEntry;
    index: number;
    left: number;
    top: number;
    selected: boolean;
    focused: boolean;
    renaming: boolean;
    git?: FsGitState;
    touch?: Touch;
    dropTarget: boolean;
    onClick: (e: MouseEvent) => void;
    onOpen: () => void;
    onContextMenu: (e: MouseEvent) => void;
    onDragStart: (e: DragEvent) => void;
    onPointerDown?: (e: PointerEvent) => void;
    onDragOver: () => void;
    onDragEnd: () => void;
    onRenameDone: () => void;
}): JSX.Element {
    const fit = useFitToPane();
    const path = () => props.model.pathOf(props.entry.name);
    // Thumbnails read through this computer's media stream: none for a host's
    // files, which would show whatever is at that path here.
    const local = () => !props.model.connection() && !props.model.root();
    const [thumb, setThumb] = createSignal<string | undefined>(local() ? cachedThumbnail(path(), props.entry.mtime) : undefined);
    createEffect(
        on(
            () => [path(), props.entry.mtime, props.entry.size] as const,
            ([p, mtime, size]) => {
                if (!local() || !hasThumbnail(props.entry.name, size)) {
                    setThumb(undefined);
                    return;
                }
                const hit = cachedThumbnail(p, mtime);
                setThumb(hit);
                if (hit) return;
                // Scrolled past before it was made: stop asking for it.
                const gone = new AbortController();
                onCleanup(() => gone.abort());
                void thumbnail(p, mtime, gone.signal).then((url) => {
                    if (!gone.signal.aborted && url) setThumb(url);
                });
            }
        )
    );
    return (
        <div
            id={`files-${props.model.blockId}-row-${props.index}`}
            class="files-tile"
            data-name={props.entry.name}
            classList={{
                "files-row-selected": props.selected,
                "files-row-focused": props.focused,
                "files-row-hidden": props.entry.hidden,
                "files-row-ignored": props.git === "ignored",
                "files-row-droptarget": props.dropTarget,
            }}
            role="gridcell"
            aria-selected={props.selected}
            style={{ left: `${props.left}px`, top: `${props.top}px` }}
            onClick={props.onClick}
            onDblClick={props.onOpen}
            onContextMenu={props.onContextMenu}
            draggable={!props.renaming}
            onPointerDown={props.onPointerDown}
            onDragStart={props.onDragStart}
            onDragOver={props.onDragOver}
            onDragEnd={props.onDragEnd}
            {...tip(props.entry.name)}
        >
            <div class="files-tile-art">
                <Show
                    when={thumb()}
                    fallback={<TypeIcon model={props.model} entry={props.entry} cssPx={48} glyphClass="files-tile-icon" />}
                >
                    {(src) => <img class="files-tile-thumb" src={src()} alt="" draggable={false} />}
                </Show>
                <Show when={props.touch}>
                    {(touch) => (
                        <span
                            class="files-touch files-tile-touch"
                            style={touch().color ? { "background-color": fit(touch().color) } : undefined}
                            {...tip(t("filesRows.touched", { agent: touch().agentName, when: formatModified(touch().at), tool: touch().tool }), { label: true })}
                        />
                    )}
                </Show>
                <Show when={props.git && props.git !== "ignored" && gitMarks()[props.git]}>
                    {(mark) => <span class={`files-git files-tile-git files-git-${props.git}`} {...tip(mark().title)}>{mark().letter}</span>}
                </Show>
            </div>
            <Show when={props.renaming} fallback={<div class="files-tile-name">{props.entry.name}</div>}>
                <RenameInput model={props.model} entry={props.entry} onDone={props.onRenameDone} />
            </Show>
        </div>
    );
}

function RenameInput(props: { model: FilesModel; entry: FsEntry; onDone: () => void }): JSX.Element {
    let input: HTMLInputElement | undefined;
    const [problem, setProblem] = createSignal<string | null>(null);
    let busy = false;
    // Enter or Escape unmounts the input, and its removal can fire blur,
    // which must not commit a second time (ReAgent on #4201).
    let finished = false;
    // Scrolled out of the window, the row (and this box) unmounts: leave
    // rename mode with it, or the list's keyboard would wait on a box that
    // isn't there.
    onCleanup(() => {
        if (!finished && props.model.renaming() === props.entry.name) props.model.setRenaming(null);
    });
    onMount(() => {
        input?.focus();
        input?.setSelectionRange(0, stemLength(labelOf(props.entry.name), props.entry.is_dir));
    });
    /** Enter commits and stays in the box on a problem, so it can be fixed.
     *  Leaving the box (blur) commits too, but on a problem it cancels: with
     *  the focus gone, the list's keys would otherwise wait on a box nobody
     *  is typing in (ReAgent on #4201). */
    const finish = async (commit: boolean, leaving = false): Promise<void> => {
        if (busy || finished) return;
        const value = input?.value ?? labelOf(props.entry.name);
        if (commit && value !== labelOf(props.entry.name)) {
            const why = nameProblem(value, windowsNames());
            if (why && !leaving) {
                setProblem(why);
                return;
            }
            if (!why) {
                busy = true;
                const ok = await props.model.rename(props.entry.name, value);
                busy = false;
                if (!ok && !leaving) return;
            }
        }
        finished = true;
        props.model.setRenaming(null);
        props.onDone();
    };
    return (
        <span class="files-rename">
            <input
                ref={input}
                class="files-rename-input" data-raw-text-field="the inline rename in a file row: it sits in the row's own line and commits or cancels on Enter, Escape or blur, not a form field"
                value={labelOf(props.entry.name)}
                spellcheck={false}
                aria-label={t("filesRows.newNameFor", { name: labelOf(props.entry.name) })}
                aria-invalid={problem() != null}
                onClick={(e) => e.stopPropagation()}
                onDblClick={(e) => e.stopPropagation()}
                onInput={() => setProblem(null)}
                onKeyDown={(e) => {
                    e.stopPropagation();
                    if (e.key === "Enter") void finish(true);
                    else if (e.key === "Escape") void finish(false);
                }}
                onBlur={() => {
                    // The window losing focus (Alt+Tab) blurs the box but
                    // leaves it the active element: the user hasn't left the
                    // rename, so keep it open for when they come back.
                    if (document.activeElement === input) return;
                    void finish(true, true);
                }}
            />
            <Show when={problem()}>
                <span class="files-rename-problem" role="alert">
                    {problem()}
                </span>
            </Show>
        </span>
    );
}
