// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { expect, it, vi } from "vitest";

// Two panes: one holds an Audit tab and a Mind tab, the other one Audit tab.
const nodes = [
    { id: "left", blocks: ["audit-1", "mind-1"] },
    { id: "right", blocks: ["audit-2"] },
];
vi.mock("@/layout/index", () => ({
    getLayoutModelForStaticTab: () => ({ getNodeByBlockId: (id: string) => nodes.find((n) => n.blocks.includes(id)) }),
}));

import { startOpening } from "./history-opening";

it("a newer click in the same pane replaces an older one, from another of its tabs too", () => {
    const [first, second, third] = [startOpening("audit-1"), startOpening("audit-1"), startOpening("mind-1")];
    expect([first(), second(), third()]).toEqual([false, false, true]);
});

it("a click in another pane leaves the first one's alone", () => {
    const [left, right] = [startOpening("audit-1"), startOpening("audit-2")];
    expect([left(), right()]).toEqual([true, true]);
});

it("a block the layout does not hold counts for itself", () => {
    const [gone, other, again] = [startOpening("gone"), startOpening("audit-1"), startOpening("gone")];
    expect([gone(), other(), again()]).toEqual([false, true, true]);
});
