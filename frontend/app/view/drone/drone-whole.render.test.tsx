// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The words under a box that cannot show its own: an id (an app event such as "agent.turn_ended") can break after its
// dots and underscores, so a narrow pane does not split one of its words.

import { render } from "@solidjs/testing-library";
import { describe, expect, it } from "vitest";

import { Whole, WholeSelect } from "./drone-whole";

describe("the words under a box", () => {
    it("lets a chosen id break after a dot or an underscore, and nowhere else by itself", () => {
        const { container } = render(() => (
            <WholeSelect value="agent.turn_ended" onChange={() => {}} options={[{ value: "agent.turn_ended", label: "agent.turn_ended" }]} />
        ));
        const words = container.querySelector(".drone-whole")!;
        expect(words.textContent).toBe("agent.\u200Bturn_\u200Bended");
        expect(words.classList.contains("drone-whole--long")).toBe(true);
    });

    it("leaves ordinary words as they are, and says nothing for an empty choice", () => {
        const { container } = render(() => (
            <>
                <Whole text="Skip it" />
                <Whole text="" />
            </>
        ));
        expect([...container.querySelectorAll(".drone-whole")].map((w) => w.textContent)).toEqual(["Skip it"]);
    });
});
