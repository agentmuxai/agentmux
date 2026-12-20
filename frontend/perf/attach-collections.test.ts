// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { pageGroup } from "./attach";
import { __clearCollections, readCollections, registerCollection } from "./attach-collections";

afterEach(() => __clearCollections());

describe("the page's collections", () => {
    it("lists what is registered, largest first, and leaves out a reader that throws", () => {
        registerCollection("small", () => ({ owners: 1, items: 3, largest_owner_items: 3 }));
        registerCollection("big", () => ({ owners: 4, items: 900.4, largest_owner_items: 500 }));
        registerCollection("broken", () => {
            throw new Error("MARKER_ERROR");
        });
        const out = readCollections();
        expect(out.map((c) => c.name)).toEqual(["big", "small"]);
        expect(out[0]).toEqual({ name: "big", owners: 4, items: 900, largest_owner_items: 500 });
        expect(JSON.stringify(out)).not.toContain("MARKER");
    });

    it("turns a count that is not a number, or is negative, into zero", () => {
        registerCollection("odd", () => ({ owners: Number.NaN, items: -5, largest_owner_items: Infinity }));
        expect(readCollections()).toEqual([{ name: "odd", owners: 0, items: 0, largest_owner_items: 0 }]);
    });

    it("is carried by the page group with the name cut to a plain word", () => {
        registerCollection("a name/with=odd chars", () => ({ owners: 1, items: 2, largest_owner_items: 2 }));
        const page = pageGroup() as { collections: { name: string; items: number }[] };
        expect(page.collections).toEqual([{ name: "a_name_with_odd_chars", owners: 1, items: 2, largest_owner_items: 2 }]);
    });
});
