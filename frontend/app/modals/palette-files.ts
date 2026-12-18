// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The palette's file entries (SPEC_COMMAND_PALETTE_REACH_ANYTHING_2026_12_18
 * Phase 2): the files under the folder an open Files pane is showing — names
 * and workspace-relative paths only, with the Files pane's own exclusions
 * (`.git`/`node_modules` never walked, hidden entries skipped), and no file
 * contents read or indexed. The folder named may itself be past the crawl's
 * entry cap; the snapshot is then the crawl's partial first entries, swapped
 * in whole when the crawl ends — never built per keystroke. Choosing a file
 * opens it in the Editor (a new window on Shift+Enter), through the same
 * opener a file link uses.
 *
 * With no local, unconfined Files pane open there are no file entries: the
 * palette indexes only a tree the person is already looking at.
 */

import { createEffect, createSignal, on, onMount } from "solid-js";
import { META_PATH } from "@/app/view/files/files-path";
import { crawlFolders, DEFAULT_CRAWL, whereOf } from "@/app/view/files/files-find";
import type { CommandEntry } from "@/app/store/command-registry";
import { RpcApi } from "@/app/store/rpc-api";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { FsEntry } from "@/types/rpc/FsEntry";

/**
 * The palette group crawled file entries list under. Distinct from "Files" — the Files pane's own
 * commands' category — so browsing can hold these entries back (and rank them) without touching
 * those commands; GROUP_NAMES displays both as "files".
 */
export const FILES_GROUP = "WorkspaceFiles";

const filesChanged = WpsEvent.FilesChanged;

/** The crawl's own bounds: the Files find's folder/time limits, with fewer entries than its index keeps. */
const PALETTE_CRAWL = { ...DEFAULT_CRAWL, maxEntries: 8_000 };

/** `root` and a crawl-relative path, joined as the listing calls take them (`/` separators). */
function joinPath(root: string, rel: string): string {
    return rel === "" ? root : `${root.replace(/\/+$/, "")}/${rel}`;
}

/** The last segment of a path (the file's own name; the root folder's name for a root-level file's detail). */
function baseOf(path: string): string {
    const trimmed = path.replace(/\/+$/, "");
    return trimmed.slice(Math.max(trimmed.lastIndexOf("/"), trimmed.lastIndexOf("\\")) + 1) || trimmed;
}

function entryFor(root: string, entry: FsEntry): CommandEntry {
    const rel = entry.name;
    const name = baseOf(rel);
    const dir = whereOf(rel);
    return {
        id: `file:${rel}`,
        label: name,
        category: FILES_GROUP,
        icon: "file-lines",
        detail: dir === "" ? baseOf(root) : dir,
        keywords: rel,
        // The opener loads on first use: the palette's own graph stays the listing only.
        execute: async (opts) => {
            const { openPathLink } = await import("@/app/element/link-destinations");
            await openPathLink(joinPath(root, rel), opts?.forceNew ? { floating: true } : {});
        },
    };
}

/** One entry per file in a crawl of `root` (folders are walked but not listed: the palette opens files). */
export function fileEntries(root: string, crawled: readonly FsEntry[]): CommandEntry[] {
    return crawled.filter((e) => !e.is_dir).map((e) => entryFor(root, e));
}

/**
 * The folder an open local Files pane is showing: the first block on screen whose view is Files,
 * unconfined (no root gate) and on this computer (no connection). Loaded on use only — the layout
 * graph is not the palette's to import statically.
 */
async function filesPaneRoot(): Promise<string | null> {
    const [{ getLayoutModelForStaticTab }, { effectiveStack }, { getObjectValue, makeORef }] = await Promise.all([
        import("@/layout/lib/layoutModelHooks"),
        import("@/layout/lib/stackMembers"),
        import("@/app/store/mos"),
    ]);
    const model = getLayoutModelForStaticTab();
    if (!model) return null;
    for (const leaf of model.leafs()) {
        const data = leaf.data;
        if (!data) continue;
        for (const id of effectiveStack(data)) {
            const meta = getObjectValue<Block>(makeORef("block", id))?.meta;
            if (meta?.view !== "files" || meta?.["connection"] || meta?.["files:root"]) continue;
            const path = meta?.[META_PATH];
            if (typeof path === "string" && path !== "") return path;
        }
    }
    return null;
}

/** One folder's entries for the crawl, paged like the Files pane's own find reads them. */
async function listFolder(root: string, rel: string): Promise<FsEntry[] | null> {
    const got: FsEntry[] = [];
    let cursor: string | undefined;
    try {
        for (;;) {
            const res = await RpcApi.FsListCommand(TabRpcClient, { path: joinPath(root, rel), cursor, limit: 5000 });
            if (res.error) return got.length > 0 ? got : null;
            got.push(...res.entries);
            cursor = res.cursor ?? undefined;
            if (!cursor || got.length >= 25_000) return got;
        }
    } catch {
        return got.length > 0 ? got : null;
    }
}

const [entries, setEntries] = createSignal<CommandEntry[]>([]);
let watching = false;
let runId = 0;
let scheduled: ReturnType<typeof setTimeout> | undefined;
/** The folder the current entries were crawled from (null: none, or none crawled yet). */
let crawledRoot: string | null = null;
/** The folder a crawl is in flight for, so re-showing the palette mid-crawl does not restart it. */
let crawlingRoot: string | null = null;

/** Crawls the Files pane's folder (when there is one) and swaps the entries in whole when it ends. */
async function refresh(knownRoot?: string): Promise<void> {
    const run = ++runId;
    const root = knownRoot ?? (await filesPaneRoot().catch(() => null));
    if (run !== runId) return;
    if (!root) {
        crawledRoot = null;
        crawlingRoot = null;
        setEntries([]);
        return;
    }
    crawlingRoot = root;
    const collected: FsEntry[] = [];
    await crawlFolders(
        (rel) => listFolder(root, rel),
        (batch) => collected.push(...batch),
        () => run !== runId,
        false,
        PALETTE_CRAWL,
    );
    if (run === runId) {
        crawledRoot = root;
        crawlingRoot = null;
        setEntries(fileEntries(root, collected));
    }
}

/**
 * Crawls again only when the folder the Files pane shows has changed since the last crawl: a Files
 * pane opened (or navigated) while the palette was hidden is picked up at the next showing, while an
 * unchanged folder relies on the change events that maintain it. The palette mounts at startup,
 * usually before any Files pane exists, so the mount-time crawl alone would list nothing, forever.
 */
async function ensureFresh(): Promise<void> {
    const root = await filesPaneRoot().catch(() => null);
    if (root === crawledRoot || root === crawlingRoot) return;
    void refresh(root ?? undefined);
}

/** Another crawl after a quiet moment: file changes arrive in bursts a folder at a time. */
function scheduleRefresh(): void {
    if (scheduled) clearTimeout(scheduled);
    scheduled = setTimeout(() => {
        scheduled = undefined;
        void refresh();
    }, 1000);
}

/** The palette's file entries, following the Files pane's folder. Call inside a component, with whether the palette is shown. */
export function usePaletteFiles(live: () => boolean): () => CommandEntry[] {
    onMount(() => {
        if (watching) return;
        watching = true;
        void refresh();
        onMuxEvent(filesChanged, scheduleRefresh);
    });
    // Shown again: the Files pane's folder may have appeared or moved while the palette was hidden.
    createEffect(
        on(
            live,
            (isLive) => {
                if (isLive) void ensureFresh();
            },
            { defer: true },
        ),
    );
    return entries;
}
