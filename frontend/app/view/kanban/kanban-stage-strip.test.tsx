// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The counted stage strip (kanban-stage-strip.tsx): stages in flow order with the counts srv answered,
// a stage summing the sources it takes, the oldest wait shown, and a click picking the stage.

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

import { KanbanStageStrip, stageTotals } from "./kanban-stage-strip";
import type { KanbanStage } from "./kanban-stages";
import type { KanbanStageCounts } from "./kanban-types";

const NOW = 10_000_000;

function stage(id: string, name: string, takes: KanbanStage["takes"]): KanbanStage {
    return { id, name, colour: "muted", takes } as KanbanStage;
}

const STAGES = [stage("backlog", "Backlog", ["backlog"]), stage("done-ish", "Done-ish", ["merged", "released"]), stage("review", "Review", ["review"])];

function counts(): KanbanStageCounts {
    return {
        board: "main",
        now: NOW,
        stages: [
            { stage: "backlog", count: 4, held: 1, oldest_updated_at: NOW - 7_200_000, median_tokens: 1200 },
            { stage: "merged", count: 2, held: 0, oldest_updated_at: NOW - 60_000, median_tokens: null },
            { stage: "released", count: 3, held: 0, oldest_updated_at: null, median_tokens: 900 },
            { stage: "review", count: 1, held: 0, oldest_updated_at: NOW - 3_600_000, median_tokens: null },
        ],
    };
}

afterEach(cleanup);

describe("stageTotals", () => {
    it("sums the sources a stage takes and keeps the oldest", () => {
        expect(stageTotals(counts(), STAGES[1])).toEqual({ count: 5, held: 0, oldestUpdatedAt: NOW - 60_000 });
        expect(stageTotals(counts(), STAGES[0])).toEqual({ count: 4, held: 1, oldestUpdatedAt: NOW - 7_200_000 });
    });

    it("is zeros with no counts answer", () => {
        expect(stageTotals(null, STAGES[0])).toEqual({ count: 0, held: 0, oldestUpdatedAt: null });
    });
});

describe("KanbanStageStrip", () => {
    it("shows each stage's count and oldest wait, and picks on click", () => {
        const onPick = vi.fn();
        render(() => <KanbanStageStrip stages={STAGES} counts={counts()} now={NOW} onPick={onPick} />);
        expect(screen.getByText("Backlog")).toBeInTheDocument();
        expect(screen.getByText("Done-ish")).toBeInTheDocument();
        // The oldest wait of the summed stage is its merged source's (1m), not released's empty one.
        expect(screen.getByText("oldest 2h")).toBeInTheDocument();
        expect(screen.getByText("oldest 1m")).toBeInTheDocument();
        expect(screen.getByText("oldest 1h")).toBeInTheDocument();
        fireEvent.click(screen.getByRole("button", { name: /Review:/ }));
        expect(onPick).toHaveBeenCalledWith("review");
    });

    it("marks the focused stage pressed", () => {
        render(() => <KanbanStageStrip stages={STAGES} counts={counts()} now={NOW} focusedId="review" onPick={() => undefined} />);
        expect(screen.getByRole("button", { name: /Review:/ })).toHaveAttribute("aria-pressed", "true");
        expect(screen.getByRole("button", { name: /Backlog:/ })).toHaveAttribute("aria-pressed", "false");
    });

    it("shows zeros and no waits before counts land", () => {
        render(() => <KanbanStageStrip stages={STAGES} counts={null} now={NOW} onPick={() => undefined} />);
        expect(screen.queryByText(/oldest/)).toBeNull();
        expect(screen.getAllByText("0")).toHaveLength(3);
    });
});
