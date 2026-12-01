// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A folder's whole listing through `fs.list`, the one listing path (docs/specs/SPEC_FILE_BROWSER_PANE_2026_10_01.md
// section 12, phase 4): every page, folders first and then files, each alphabetical without regard to case: the order
// the Editor's old `listeditordir` answered in. A folder that cannot be listed throws, as that call did, so a caller
// cannot mistake a failed read for an empty folder.

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { FsEntry } from "@/types/rpc/FsEntry";

const PAGE = 5000;
/** A folder with more pages than this is not one a listing is wanted of: stop rather than loop. */
const MAX_PAGES = 200;

export interface DirListing {
    /** The canonical folder. */
    path: string;
    entries: FsEntry[];
}

/** Folders first; then by lower-cased name, by code unit (the order the Editor's old listing had). */
export function compareEntries(a: FsEntry, b: FsEntry): number {
    if (a.is_dir !== b.is_dir) return a.is_dir ? -1 : 1;
    const x = a.name.toLowerCase();
    const y = b.name.toLowerCase();
    return x < y ? -1 : x > y ? 1 : 0;
}

export async function listDir(path: string): Promise<DirListing> {
    const entries: FsEntry[] = [];
    let canonical = path;
    let cursor: string | undefined;
    for (let page = 0; page < MAX_PAGES; page++) {
        const res = await RpcApi.FsListCommand(TabRpcClient, { path, cursor, limit: PAGE });
        if (res.error) throw new Error(res.error.message);
        canonical = res.path;
        entries.push(...res.entries);
        cursor = res.cursor ?? undefined;
        if (!cursor) return { path: canonical, entries: entries.sort(compareEntries) };
    }
    throw new Error(`${path} has too many entries to list`);
}
