// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// "Done means" on the Kanban (SPEC_KANBAN_DONE_MEANS_2026_12_22.md §4): the count, the list, the confirm before accepting
// past an unmet point, and how the New task box is read.

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

import { AcceptButton, DonePills, DoneSection, parseDoneWhen, waitingWords } from "./kanban-done";
import type { KanbanCardDone, KanbanDonePoint, KanbanTask } from "./kanban-types";

afterEach(cleanup);

function point(id: number, over: Partial<KanbanDonePoint> = {}): KanbanDonePoint {
    return { id, kind: "evidence", text: `point ${id}`, standing: "met", evidence: "", by: "", ...over };
}

function done(points: KanbanDonePoint[], over: Partial<KanbanCardDone> = {}): KanbanCardDone {
    const met = points.filter((p) => p.standing === "met").length;
    return { points, met, waiting: false, unanswered: false, holder_changed: false, rounds: 0, sent_back: "", ...over };
}

function task(d: KanbanCardDone | null, id = "t1"): KanbanTask {
    const prs = [{ repo: "o/r", number: 41, url: "https://github.com/o/r/pull/41", state: "open" }];
    return { id, title: "t", card: { num: 12, repo: "o/r", done: d, prs } } as unknown as KanbanTask;
}

describe("done means on the card", () => {
    it("says nothing for a card without points", () => {
        const view = render(() => (
            <>
                <DonePills task={task(null)} />
                <DoneSection task={task(null)} />
            </>
        ));
        expect(view.container.textContent).toBe("");
    });

    it("counts the points met and says when a check is all it waits on", () => {
        const d = done([point(1), point(2, { kind: "merged", standing: "waiting" })], { waiting: true });
        const view = render(() => <DonePills task={task(d)} />);
        expect(view.container.textContent).toContain("done 1/2");
        expect(view.container.textContent).toContain("waiting: merge");
    });

    it("says no waiting while something else is unmet", () => {
        const d = done([point(1, { standing: "unanswered" }), point(2, { kind: "checks", standing: "waiting" })]);
        expect(waitingWords(d)).toBeNull();
    });

    it("lists each point, a holder's words as a claim and a check as what was read", () => {
        const d = done(
            [
                point(1, { evidence: "the empty-run test", by: "sable" }),
                point(2, { kind: "merged", text: "Pull request merged", standing: "waiting" }),
                point(3, { standing: "failed", evidence: "still files a card", by: "rev" }),
            ],
            { rounds: 1, sent_back: "point 3: still files a card", holder_changed: true }
        );
        const view = render(() => <DoneSection task={task(d)} />);
        const text = view.container.textContent ?? "";
        expect(text).toContain("1 of 3");
        expect(text).toContain("holder says: the empty-run test");
        expect(text).toContain("waiting: merge (#41)");
        expect(text).toContain("rev says it is not met: still files a card");
        expect(text).toContain("Sent back (1 of 3): point 3: still files a card");
        expect(text).toContain("The holder changed these points.");
    });

    it("draws a point that is neither met nor failed as an empty outline", () => {
        const d = done([
            point(1),
            point(2, { standing: "unanswered" }),
            point(3, { kind: "merged", standing: "waiting" }),
            point(4, { standing: "failed" }),
        ]);
        const view = render(() => <DoneSection task={task(d)} />);
        expect([...view.container.querySelectorAll("li > i")].map((i) => i.className)).toEqual([
            "fa-solid fa-square-check",
            "fa-regular fa-square",
            "fa-regular fa-square",
            "fa-solid fa-square-xmark",
        ]);
    });
});

describe("accepting past an unmet point", () => {
    it("accepts at once when every point is met", () => {
        const accept = vi.fn();
        const view = render(() => <AcceptButton task={task(done([point(1)]))} label="Accept" busy={false} onAccept={accept} />);
        fireEvent.click(view.getByText("Accept"));
        expect(accept).toHaveBeenCalledTimes(1);
    });

    it("asks in the card, naming the points, and accepts only on the yes", async () => {
        const accept = vi.fn();
        const d = done([point(1), point(2, { text: "tried in a test build", standing: "unanswered" })]);
        const view = render(() => <AcceptButton task={task(d)} label="Accept" busy={false} onAccept={accept} />);
        fireEvent.click(view.getByText("Accept"));
        expect(accept).not.toHaveBeenCalled();
        expect(view.getByRole("group").textContent).toContain("tried in a test build");
        // Accepting permits nothing, so the panel asks by its title alone.
        expect(view.getByRole("group", { name: "Accept with points not met?" }).textContent).not.toContain("Allow?");
        fireEvent.click(view.getByText("Keep in review"));
        expect(view.queryByRole("group")).toBeNull();
        fireEvent.click(view.getByText("Accept"));
        fireEvent.click(view.getByText("Accept anyway"));
        await vi.waitFor(() => expect(accept).toHaveBeenCalledTimes(1));
    });
});

describe("the New task box", () => {
    it("reads one point per line, and the two checks by their words", () => {
        expect(parseDoneWhen("  A run that matches nothing files no card \n\nPull request merged.\nchecks pass")).toEqual([
            "A run that matches nothing files no card",
            { check: "merged" },
            { check: "checks" },
        ]);
        expect(parseDoneWhen("  \n ")).toEqual([]);
    });
});
