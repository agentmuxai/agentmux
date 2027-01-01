// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The downloads a browser pane's page started, as the strip under the address
// bar shows them (docs/specs/SPEC_BROWSER_PANE_DOWNLOADS_2026_10_14.md §5).
// Plain data and functions, so the states are tested without a pane. The host
// sends `pane-download-update` to the window that owns the pane; nothing in
// here comes from the page.

import { formatBytes } from "@/util/format-bytes";

export type DownloadState = "running" | "done" | "failed" | "cancelled" | "interrupted";

/** The host's `pane-download-update` payload (crates/cef/src/client/downloads.rs). */
export type DownloadUpdate = {
    block_id: string;
    /** null for the "ignored" line, which is about no one download. */
    download_id: number | null;
    name?: string;
    state: DownloadState | "ignored";
    received?: number;
    /** -1 when the server didn't say. */
    total?: number;
    /** Done only: the file the user chose, from the host. */
    path?: string;
    /** Failed, or the "ignored" line: words to show. */
    reason?: string;
};

export type DownloadRow = {
    /** The host's download id, or "ignored" for the flood line. */
    key: string;
    id: number | null;
    name: string;
    state: DownloadState | "ignored";
    received: number;
    total: number;
    path?: string;
    reason?: string;
    /** The "ignored" line only: how many downloads it stands for. */
    skipped?: number;
};

/** How long a finished or cancelled download's row stays in the strip before it folds away. */
export const DONE_ROW_MS = 20_000;

/** The most rows the strip keeps: past it the oldest row that is no longer running goes, so a burst of
 *  downloads can't stack rows until they take the page's room. A running row is never dropped. */
export const MAX_ROWS = 6;

function capRows(rows: DownloadRow[]): DownloadRow[] {
    let out = rows;
    while (out.length > MAX_ROWS) {
        const oldest = out.findIndex((r) => r.state !== "running");
        if (oldest < 0) break;
        out = out.filter((_, i) => i !== oldest);
    }
    return out;
}

/** The key of the one line that says downloads were skipped; it folds away like a finished row. */
export const IGNORED_KEY = "ignored";

/** What the skipped-downloads line says: how many of the page's downloads were not asked about. */
function skippedLine(count: number): string {
    return `${count} ${count === 1 ? "download" : "downloads"} skipped: this page started too many at once.`;
}

/** The row a host update makes or changes; every row not named stays as it was. */
export function applyDownloadUpdate(rows: DownloadRow[], u: DownloadUpdate): DownloadRow[] {
    if (u.state === "ignored") {
        // The host sends one update per download it skipped, so the line counts them.
        const skipped = (rows.find((r) => r.key === IGNORED_KEY)?.skipped ?? 0) + 1;
        const row: DownloadRow = {
            key: IGNORED_KEY,
            id: null,
            name: "",
            state: "ignored",
            received: 0,
            total: -1,
            reason: skippedLine(skipped),
            skipped,
        };
        return rows.some((r) => r.key === IGNORED_KEY)
            ? rows.map((r) => (r.key === IGNORED_KEY ? row : r))
            : [...rows, row];
    }
    if (u.download_id == null) return rows;
    const key = String(u.download_id);
    const prev = rows.find((r) => r.key === key);
    // A late "running" after a final state (events can arrive out of order)
    // must not bring a finished row back to life.
    if (prev && prev.state !== "running" && u.state === "running") return rows;
    const row: DownloadRow = {
        key,
        id: u.download_id,
        name: u.name || prev?.name || "download",
        state: u.state,
        received: u.received ?? prev?.received ?? 0,
        total: u.total ?? prev?.total ?? -1,
        path: u.state === "done" ? u.path : undefined,
        // A failed download says why; a saved one may carry a note (it was saved without asking).
        reason: u.state === "failed" || u.state === "done" ? u.reason : undefined,
    };
    return prev ? rows.map((r) => (r.key === key ? row : r)) : capRows([...rows, row]);
}

export function dismissDownload(rows: DownloadRow[], key: string): DownloadRow[] {
    return rows.filter((r) => r.key !== key);
}

/** Its page was closed, so the host stopped sending updates: no running row can finish now. */
export function interruptDownloads(rows: DownloadRow[]): DownloadRow[] {
    if (!rows.some((r) => r.state === "running")) return rows;
    return rows.map((r) => (r.state === "running" ? { ...r, state: "interrupted" } : r));
}

/** The most past downloads the pane's Downloads menu keeps; the oldest go first. */
export const PAST_MAX = 30;

const isFinal = (state: DownloadRow["state"] | undefined): boolean =>
    state === "done" || state === "failed" || state === "cancelled";

/** The row a host update just finished, or null when it finished nothing: a progress update, the flood line, a
 *  repeat of an end already seen, or a Save As dialog the person cancelled (a "cancelled" with no row before it).
 *  `before` is the rows ahead of the update and `after` the rows once it was applied. */
export function justFinished(before: DownloadRow[], after: DownloadRow[], u: DownloadUpdate): DownloadRow | null {
    if (u.download_id == null || !isFinal(u.state as DownloadRow["state"])) return null;
    const key = String(u.download_id);
    const prev = before.find((r) => r.key === key);
    if (isFinal(prev?.state)) return null;
    // Cancelled with nothing seen before it: the person closed the Save As dialog, so no download ever started and
    // there is nothing to look up later.
    if (u.state === "cancelled" && !prev) return null;
    const row = after.find((r) => r.key === key);
    return row && isFinal(row.state) ? row : null;
}

/** `past` with `row` first, as a line of its own: the strip's row is hidden after a while, but this one stays, so
 *  its key is a number the pane counts up (the host's id repeats when a pane changes profile). */
export function rememberPast(past: DownloadRow[], row: DownloadRow, seq: number): DownloadRow[] {
    return [{ ...row, key: `past-${seq}` }, ...past].slice(0, PAST_MAX);
}

/** The most characters of a file name a Downloads menu line shows. The menu is as wide as its widest line, and a
 *  long name made it wider than a narrow pane and squeezed the size to "3...". */
export const MENU_NAME_MAX = 22;

/** `name` cut to `max` characters with an ellipsis in the middle of the stem, keeping the extension, so the
 *  kind of file still shows: `a-very-long-download-name.pdf` becomes `a-very-long-downl….pdf`. */
export function shortName(name: string, max = MENU_NAME_MAX): string {
    if (name.length <= max) return name;
    const ext = /\.[A-Za-z0-9]{1,8}$/.exec(name)?.[0] ?? "";
    const head = Math.max(1, max - ext.length - 1);
    return `${name.slice(0, head)}…${ext}`;
}

/** What a past download's line says after its name: the size saved, `cancelled`, or why it failed. */
export function pastStatus(row: DownloadRow): string {
    if (row.state === "done") return row.reason ?? (row.total > 0 ? formatBytes(row.total) : formatBytes(row.received));
    if (row.state === "cancelled") return "cancelled";
    if (row.state === "interrupted") return "interrupted";
    return row.reason ?? "failed";
}

/** The progress words: `4.2 MB of 18.0 MB`, or `4.2 MB` when the total is unknown. */
export function progressText(row: DownloadRow): string {
    if (row.total > 0) return `${formatBytes(row.received)} of ${formatBytes(row.total)}`;
    return formatBytes(row.received);
}
