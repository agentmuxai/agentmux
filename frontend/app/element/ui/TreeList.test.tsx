// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import { placesIn, TreeList, type TreeListRow } from "./TreeList";

afterEach(cleanup);

const row = (id: string, depth: number, expanded?: boolean): TreeListRow<string> => ({ id, label: id, depth, expanded, data: id });

describe("placesIn", () => {
    it("numbers each row among the rows of its parent, and counts them", () => {
        const places = placesIn([
            { id: "a", depth: 0 },
            { id: "a/x", depth: 1 },
            { id: "a/y", depth: 1 },
            { id: "a/y/z", depth: 2 },
            { id: "a/w", depth: 1 },
            { id: "b", depth: 0 },
        ]);
        expect(places.get("a")).toEqual({ pos: 1, size: 2 });
        expect(places.get("b")).toEqual({ pos: 2, size: 2 });
        expect(places.get("a/x")).toEqual({ pos: 1, size: 3 });
        expect(places.get("a/w")).toEqual({ pos: 3, size: 3 });
        expect(places.get("a/y/z")).toEqual({ pos: 1, size: 1 });
    });

    it("starts a new group when a folder is left and another opened at the same depth", () => {
        const places = placesIn([
            { id: "a", depth: 0 },
            { id: "a/x", depth: 1 },
            { id: "b", depth: 0 },
            { id: "b/y", depth: 1 },
            { id: "b/z", depth: 1 },
        ]);
        expect(places.get("a/x")).toEqual({ pos: 1, size: 1 });
        expect(places.get("b/z")).toEqual({ pos: 2, size: 2 });
    });
});

describe("TreeList", () => {
    const draw = (rows: () => TreeListRow<string>[], extra: Record<string, unknown> = {}) =>
        render(() => (
            <TreeList
                label="Things"
                rows={rows()}
                tabStop="a/x"
                isSelected={(id) => id === "b"}
                renderRow={(r) => <span class="body">{r().data}</span>}
                {...extra}
            />
        ));

    it("is a tree of treeitems with their level, place and state, and one row in the Tab order", () => {
        const { getByRole, getAllByRole } = draw(() => [row("a", 0, true), row("a/x", 1), row("b", 0, false)]);
        expect(getByRole("tree").getAttribute("aria-label")).toBe("Things");
        const items = getAllByRole("treeitem");
        expect(items.map((i) => i.getAttribute("aria-level"))).toEqual(["1", "2", "1"]);
        expect(items.map((i) => i.getAttribute("aria-posinset"))).toEqual(["1", "1", "2"]);
        expect(items.map((i) => i.getAttribute("aria-setsize"))).toEqual(["2", "1", "2"]);
        expect(items.map((i) => i.getAttribute("aria-expanded"))).toEqual(["true", null, "false"]);
        expect(items.map((i) => i.getAttribute("tabindex"))).toEqual(["-1", "0", "-1"]);
        expect(items.map((i) => i.getAttribute("aria-selected"))).toEqual([null, null, "true"]);
        expect(items[1].textContent).toBe("a/x");
    });

    it("carries each row's id in the attribute the host names", () => {
        const { getAllByRole } = draw(() => [row("a", 0)], { idAttr: "data-path" });
        expect(getAllByRole("treeitem")[0].getAttribute("data-path")).toBe("a");
    });

    it("keeps an item (and the focus on it) when the rows around it change", () => {
        const [rows, setRows] = createSignal([row("a", 0, false), row("b", 0)]);
        const { getAllByRole } = draw(rows);
        const b = getAllByRole("treeitem")[1];
        b.focus();
        setRows([row("a", 0, true), row("a/x", 1), row("b", 0)]);
        const items = getAllByRole("treeitem");
        expect(items).toHaveLength(3);
        expect(items[2]).toBe(b);
        expect(items[0].getAttribute("aria-expanded")).toBe("true");
        expect(document.activeElement).toBe(b);
    });

    it("draws what renderAfter gives right after its row's item, outside it", () => {
        const { container } = draw(() => [row("a", 0, true), row("a/x", 1)], {
            renderAfter: (r: () => TreeListRow<string>) => (r().id === "a" ? <div class="after">loading</div> : null),
        });
        const tree = container.querySelector("[role=tree]")!;
        expect([...tree.children].map((c) => c.className || c.getAttribute("role"))).toEqual(["treeitem", "after", "treeitem"]);
    });

    it("tells the host when an item mounts and unmounts", () => {
        const registerItem = vi.fn();
        const [rows, setRows] = createSignal([row("a", 0), row("b", 0)]);
        draw(rows, { registerItem });
        expect(registerItem.mock.calls.map((c) => [c[0], c[2]])).toEqual([
            ["a", true],
            ["b", true],
        ]);
        setRows([row("a", 0)]);
        expect(registerItem.mock.calls.map((c) => [c[0], c[2]])).toContainEqual(["b", false]);
    });
});
