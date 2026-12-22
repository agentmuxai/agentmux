// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import {
    applyDownloadUpdate,
    dismissDownload,
    interruptDownloads,
    MAX_ROWS,
    progressText,
    type DownloadRow,
    type DownloadUpdate,
} from "./downloads";

const upd = (over: Partial<DownloadUpdate>): DownloadUpdate => ({
    block_id: "blk",
    download_id: 1,
    name: "report.pdf",
    state: "running",
    received: 4_400_000,
    total: 18_000_000,
    ...over,
});

describe("applyDownloadUpdate", () => {
    it("adds a row for a new download and updates it in place", () => {
        let rows = applyDownloadUpdate([], upd({}));
        expect(rows).toHaveLength(1);
        expect(rows[0]).toMatchObject({ key: "1", id: 1, name: "report.pdf", state: "running" });
        rows = applyDownloadUpdate(rows, upd({ received: 9_000_000 }));
        expect(rows).toHaveLength(1);
        expect(rows[0].received).toBe(9_000_000);
        rows = applyDownloadUpdate(rows, upd({ download_id: 2, name: "b.zip" }));
        expect(rows.map((r) => r.key)).toEqual(["1", "2"]);
    });

    it("keeps the path for a done download and the reason for a failed one only", () => {
        const done = applyDownloadUpdate([], upd({ state: "done", path: "C:/Users/me/Downloads/report.pdf" }));
        expect(done[0].path).toBe("C:/Users/me/Downloads/report.pdf");
        const failed = applyDownloadUpdate([], upd({ state: "failed", reason: "The download failed: disk full." }));
        expect(failed[0].reason).toBe("The download failed: disk full.");
        expect(failed[0].path).toBeUndefined();
        const cancelled = applyDownloadUpdate(done, upd({ state: "cancelled" }));
        expect(cancelled[0].path).toBeUndefined();
        expect(cancelled[0].state).toBe("cancelled");
    });

    it("keeps a saved download's note, such as that it was saved without asking", () => {
        const note = "saved without asking: the Save As window could not open";
        const done = applyDownloadUpdate([], upd({ state: "done", path: "/d/report.pdf", reason: note }));
        expect(done[0].reason).toBe(note);
        expect(applyDownloadUpdate([], upd({ state: "done", path: "/d/report.pdf" }))[0].reason).toBeUndefined();
    });

    it("does not bring a finished row back with a late running update", () => {
        const done = applyDownloadUpdate([], upd({ state: "done", path: "/x/report.pdf" }));
        expect(applyDownloadUpdate(done, upd({ state: "running" }))).toBe(done);
    });

    it("shows the flood line once, tied to no download, and counts the skipped downloads", () => {
        const line = upd({
            download_id: null,
            state: "ignored",
            reason: "This page tried to start more downloads. Ignored.",
        });
        let rows = applyDownloadUpdate([], line);
        expect(rows[0].reason).toBe("1 download skipped: this page started too many at once.");
        for (let i = 0; i < 6; i++) rows = applyDownloadUpdate(rows, line);
        expect(rows).toHaveLength(1);
        expect(rows[0]).toMatchObject({ key: "ignored", id: null, state: "ignored", skipped: 7 });
        expect(rows[0].reason).toBe("7 downloads skipped: this page started too many at once.");
        // A download's own row does not change the count.
        rows = applyDownloadUpdate(rows, upd({ download_id: 4 }));
        expect(rows.find((r) => r.key === "ignored")?.skipped).toBe(7);
        // Once the line is hidden or folded, the next skip starts at one.
        rows = dismissDownload(rows, "ignored");
        expect(applyDownloadUpdate(rows, line).find((r) => r.key === "ignored")?.skipped).toBe(1);
    });

    it("keeps at most MAX_ROWS rows, dropping the oldest finished one and never a running one", () => {
        let rows: DownloadRow[] = [];
        // Row 1 keeps running while ten more start and are cancelled.
        rows = applyDownloadUpdate(rows, upd({ download_id: 1 }));
        for (let id = 2; id <= 11; id++) {
            rows = applyDownloadUpdate(rows, upd({ download_id: id, state: "cancelled" }));
        }
        expect(rows).toHaveLength(MAX_ROWS);
        expect(rows[0].key).toBe("1");
        expect(rows.map((r) => r.key)).toEqual(["1", "7", "8", "9", "10", "11"]);
        // Only running rows: none can go, so all stay.
        let running: DownloadRow[] = [];
        for (let id = 1; id <= MAX_ROWS + 2; id++) running = applyDownloadUpdate(running, upd({ download_id: id }));
        expect(running).toHaveLength(MAX_ROWS + 2);
    });

    it("ignores an update with no download id that isn't the flood line", () => {
        const rows: DownloadRow[] = [];
        expect(applyDownloadUpdate(rows, upd({ download_id: null }))).toBe(rows);
    });
});

describe("interruptDownloads", () => {
    it("turns only the running rows into interrupted rows", () => {
        let rows = applyDownloadUpdate([], upd({ download_id: 1 }));
        rows = applyDownloadUpdate(rows, upd({ download_id: 2, state: "done", path: "/d/b.pdf" }));
        const next = interruptDownloads(rows);
        expect(next.map((r) => r.state)).toEqual(["interrupted", "done"]);
        expect(next[1].path).toBe("/d/b.pdf");
        expect(interruptDownloads(next)).toBe(next);
    });
});

describe("dismissDownload", () => {
    it("removes only the named row", () => {
        let rows = applyDownloadUpdate([], upd({}));
        rows = applyDownloadUpdate(rows, upd({ download_id: 2 }));
        expect(dismissDownload(rows, "1").map((r) => r.key)).toEqual(["2"]);
        expect(dismissDownload(rows, "nope")).toHaveLength(2);
    });
});

describe("progress words", () => {
    it("says `of` only when the total is known", () => {
        const [row] = applyDownloadUpdate([], upd({ received: 4_404_019, total: 18_874_368 }));
        expect(progressText(row)).toBe("4.2 MB of 18.0 MB");
        const [unknown] = applyDownloadUpdate([], upd({ received: 4_404_019, total: -1 }));
        expect(progressText(unknown)).toBe("4.2 MB");
    });
});
