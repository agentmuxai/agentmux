// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import type { VaultActivity } from "@/types/rpc/VaultActivity";
import { batchOf, groupBatches } from "./vault-activity-batches";

function makeActivity(
    entry_id: string,
    action: string,
    refs: string[],
    over: Partial<VaultActivity> = {}
): VaultActivity {
    return {
        at: 1000,
        entry_id,
        entry_label: entry_id,
        actor: "agent-1",
        action,
        target: "vault",
        outcome: "ok",
        seq: 1,
        version: 1,
        actor_kind: "agent",
        host: "host-1",
        reason: "testing",
        refs,
        is_use: false,
        ...over,
    };
}

describe("vault-activity-batches", () => {
    describe("batchOf", () => {
        it("returns empty string when refs array is empty", () => {
            const act = makeActivity("e-1", "created", []);
            expect(batchOf(act)).toBe("");
        });

        it("returns empty string when no ref starts with 'batch:'", () => {
            const act = makeActivity("e-1", "created", ["task:500", "pr:10"]);
            expect(batchOf(act)).toBe("");
        });

        it("extracts batch identifier when ref starts with 'batch:'", () => {
            const act = makeActivity("e-1", "created", ["batch:b-123"]);
            expect(batchOf(act)).toBe("b-123");
        });

        it("extracts batch identifier from among other references", () => {
            const act = makeActivity("e-1", "created", ["task:1", "batch:b-456", "tag:v1"]);
            expect(batchOf(act)).toBe("b-456");
        });
    });

    describe("groupBatches", () => {
        it("returns empty array for empty input", () => {
            expect(groupBatches([])).toEqual([]);
        });

        it("returns non-batch rows as individual ungrouped lines", () => {
            const row1 = makeActivity("e-1", "created", []);
            const row2 = makeActivity("e-2", "updated", ["task:42"]);

            const result = groupBatches([row1, row2]);
            expect(result).toEqual([
                { row: row1, batch: "", items: [] },
                { row: row2, batch: "", items: [] },
            ]);
        });

        it("folds batch item rows under the batch's own import line in oldest-first order", () => {
            // Rows arrive newest-first: head, item3 (newest), item2, item1 (oldest)
            const head = makeActivity("batch-entry", "imported a batch", ["batch:b-1"], { seq: 4, at: 400 });
            const item3 = makeActivity("s-3", "imported", ["batch:b-1"], { seq: 3, at: 300 });
            const item2 = makeActivity("s-2", "imported", ["batch:b-1"], { seq: 2, at: 200 });
            const item1 = makeActivity("s-1", "imported", ["batch:b-1"], { seq: 1, at: 100 });

            const rows = [head, item3, item2, item1];
            const result = groupBatches(rows);

            expect(result.length).toBe(1);
            expect(result[0].row).toBe(head);
            expect(result[0].batch).toBe("b-1");
            // Folded items must be ordered oldest-first (item1, item2, item3)
            expect(result[0].items).toEqual([item1, item2, item3]);
        });

        it("leaves orphan batch rows as individual lines when batch head is not in rows", () => {
            const item1 = makeActivity("s-1", "imported", ["batch:b-older"]);
            const item2 = makeActivity("s-2", "imported", ["batch:b-older"]);

            const result = groupBatches([item1, item2]);
            expect(result).toEqual([
                { row: item1, batch: "", items: [] },
                { row: item2, batch: "", items: [] },
            ]);
        });

        it("handles interleaved batch and non-batch rows across multiple batches", () => {
            const headA = makeActivity("bA", "imported a batch", ["batch:bA"]);
            const itemA1 = makeActivity("sA1", "imported", ["batch:bA"]);
            const standalone = makeActivity("e-other", "deleted", []);
            const headB = makeActivity("bB", "imported a batch", ["batch:bB"]);
            const itemB1 = makeActivity("sB1", "imported", ["batch:bB"]);

            const rows = [headA, itemA1, standalone, headB, itemB1];
            const result = groupBatches(rows);

            expect(result.length).toBe(3);
            expect(result[0].batch).toBe("bA");
            expect(result[0].row).toBe(headA);
            expect(result[0].items).toEqual([itemA1]);

            expect(result[1].batch).toBe("");
            expect(result[1].row).toBe(standalone);
            expect(result[1].items).toEqual([]);

            expect(result[2].batch).toBe("bB");
            expect(result[2].row).toBe(headB);
            expect(result[2].items).toEqual([itemB1]);
        });

        it("ignores subsequent duplicate head rows for the same batch", () => {
            const head1 = makeActivity("b1", "imported a batch", ["batch:b1"], { seq: 10 });
            const head2 = makeActivity("b1-dup", "imported a batch", ["batch:b1"], { seq: 9 });
            const item = makeActivity("s1", "imported", ["batch:b1"], { seq: 8 });

            const result = groupBatches([head1, head2, item]);
            expect(result.length).toBe(1);
            expect(result[0].row).toBe(head1);
            expect(result[0].items).toEqual([item, head2]);
        });
    });
});
