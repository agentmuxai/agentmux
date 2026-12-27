// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";
import { takeTitle, giveTitleBack } from "@/app/element/title-tooltip";
import { RowHead } from "./swarm-row-head";
import { SwarmSeatPill } from "./swarm-seats";

afterEach(cleanup);

/** jsdom lays nothing out: say how wide an element's words and box are. */
function size(el: Element, words: number, box: number): void {
    Object.defineProperty(el, "scrollWidth", { configurable: true, value: words });
    Object.defineProperty(el, "clientWidth", { configurable: true, value: box });
}

function row() {
    const { container } = render(() => (
        <RowHead>
            <span class="swarm-agent-label">Oak</span>
            <span class="ui-tag" title="Why it is limited">Privacy: limited</span>
            <span data-testid="wrap">
                <span class="ui-tag">MuxAPI only</span>
            </span>
            <span class="swarm-quiet" data-hover-tip="Quiet since noon">quiet 22 min</span>
        </RowHead>
    ));
    const [tag, plain] = container.querySelectorAll<HTMLElement>(".ui-tag");
    return { tag, plain, note: container.querySelector<HTMLElement>(".swarm-quiet")! };
}

describe("a tag cut on a Fleet row's line", () => {
    it("says its full words first in its tooltip, once, and loses them when whole again", () => {
        const { tag } = row();
        size(tag, 120, 60);
        fireEvent.pointerOver(tag);
        fireEvent.pointerOver(tag);
        expect(tag.title).toBe("Privacy: limited\nWhy it is limited");
        size(tag, 60, 60);
        fireEvent.pointerOver(tag);
        expect(tag.title).toBe("Why it is limited");
    });

    it("is read before the shared tooltip takes the title, and survives its giving it back", () => {
        const { tag } = row();
        size(tag, 120, 60);
        for (let hover = 0; hover < 2; hover++) {
            fireEvent.pointerOver(tag);
            expect(takeTitle(tag)).toBe("Privacy: limited\nWhy it is limited");
            fireEvent.pointerOver(tag);
            expect(takeTitle(tag)).toBe("Privacy: limited\nWhy it is limited");
            giveTitleBack(tag);
        }
    });

    it("gives a tag with no tooltip of its own one", () => {
        const { plain } = row();
        size(plain, 120, 60);
        fireEvent.pointerOver(plain);
        expect(plain.title).toBe("MuxAPI only");
    });

    it("does the same for a plain note's tip", () => {
        const { note } = row();
        size(note, 120, 60);
        fireEvent.pointerOver(note);
        expect(note.getAttribute("data-hover-tip")).toBe("quiet 22 min\nQuiet since noon");
    });

    it("does not count a tag's screen-reader word as cut, or say it", () => {
        const { tag } = row();
        tag.innerHTML = '<span class="ui-tag-sr">Seat </span>Privacy: limited';
        size(tag.querySelector(".ui-tag-sr")!, 30, 1);
        fireEvent.pointerOver(tag);
        expect(tag.title).toBe("Why it is limited");
        tag.removeAttribute("title");
        size(tag, 120, 60);
        fireEvent.pointerOver(tag);
        expect(tag.title).toBe("Privacy: limited");
    });

    it("says the words once when the tooltip already starts with them", () => {
        const { tag } = row();
        tag.title = "Privacy: limited, set for this computer";
        size(tag, 120, 60);
        fireEvent.pointerOver(tag);
        expect(tag.title).toBe("Privacy: limited, set for this computer");
    });

    it("does the same for a state that is itself a tag", () => {
        const { container } = render(() => (
            <RowHead status={<span class="ui-pill">stopped</span>}>
                <span class="swarm-agent-label">Birch</span>
            </RowHead>
        ));
        const pill = container.querySelector<HTMLElement>(".ui-pill")!;
        size(pill, 60, 30);
        fireEvent.pointerOver(pill);
        expect(pill.title).toBe("stopped");
    });

    it("gives the words to the tag under the pointer when two share a wrapper", () => {
        const { container } = render(() => (
            <RowHead>
                <SwarmSeatPill seat={{ role: "platform_tester", steward: true, qualifier: null, lead: null, area: null }} />
            </RowHead>
        ));
        const [seat, steward] = container.querySelectorAll<HTMLElement>(".ui-tag");
        const before = seat.title;
        size(steward, 60, 30);
        fireEvent.pointerOver(steward);
        expect(steward.title).toBe("Steward");
        expect(seat.title).toBe(before);
    });

    it("leaves a whole one alone", () => {
        const { tag, plain } = row();
        fireEvent.pointerOver(tag);
        fireEvent.pointerOver(plain);
        expect([tag.title, plain.title]).toEqual(["Why it is limited", ""]);
    });
});
