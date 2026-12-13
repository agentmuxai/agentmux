// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it } from "vitest";
import { ByKeyOf, shallowEqual, withUniqueKeys } from "./by-key";

afterEach(cleanup);

interface Row {
    id: string;
    text: string;
}

const rows = (texts: Record<string, string>): Row[] => Object.entries(texts).map(([id, text]) => ({ id, text }));

function Harness(props: { each: () => Row[] }) {
    return (
        <ul>
            <ByKeyOf each={props.each()} keyOf={(r) => r.id}>
                {(row) => <li data-id={row().id}>{row().text}</li>}
            </ByKeyOf>
        </ul>
    );
}

describe("withUniqueKeys", () => {
    it("keeps a key and numbers the repeats", () => {
        const keys = withUniqueKeys(["a", "b", "a", "a"], (x) => x).map(([k]) => k);
        expect(keys).toEqual(["a", "b", "a\u00001", "a\u00002"]);
    });
});

describe("ByKeyOf", () => {
    it("keeps an item's element while its object is made again, and shows what it now says", () => {
        const [each, setEach] = createSignal(rows({ a: "one", b: "two" }));
        const { container } = render(() => <Harness each={each} />);
        const [a, b] = [...container.querySelectorAll("li")];
        setEach(rows({ a: "one", b: "TWO" }));
        const after = [...container.querySelectorAll("li")];
        expect(after[0]).toBe(a);
        expect(after[1]).toBe(b);
        expect(b.textContent).toBe("TWO");
    });

    it("makes an element for an item that arrives and drops the one that leaves", () => {
        const [each, setEach] = createSignal(rows({ a: "one", b: "two" }));
        const { container } = render(() => <Harness each={each} />);
        const a = container.querySelector('[data-id="a"]');
        setEach(rows({ a: "one", c: "three" }));
        expect(container.querySelector('[data-id="a"]')).toBe(a);
        expect(container.querySelector('[data-id="b"]')).toBeNull();
        expect(container.querySelector('[data-id="c"]')?.textContent).toBe("three");
    });

    it("follows the order of the list and keeps the elements", () => {
        const [each, setEach] = createSignal(rows({ a: "one", b: "two", c: "three" }));
        const { container } = render(() => <Harness each={each} />);
        const [a, b, c] = [...container.querySelectorAll("li")];
        setEach(rows({ c: "three", a: "one", b: "two" }));
        expect([...container.querySelectorAll("li")]).toEqual([c, a, b]);
    });

    it("shows every item of a list that repeats a key", () => {
        const { container } = render(() => <Harness each={() => [{ id: "x", text: "One" }, { id: "x", text: "Two" }]} />);
        expect([...container.querySelectorAll("li")].map((l) => l.textContent)).toEqual(["One", "Two"]);
    });

    it("runs nothing again for an item that is the same by `same`, and runs what reads it for one that is not", () => {
        let reads = 0;
        const [each, setEach] = createSignal(rows({ a: "one" }));
        const { container } = render(() => (
            <ul>
                <ByKeyOf each={each()} keyOf={(r) => r.id} same={shallowEqual}>
                    {(row) => {
                        const text = () => {
                            reads++;
                            return row().text;
                        };
                        return <li>{text()}</li>;
                    }}
                </ByKeyOf>
            </ul>
        ));
        const first = reads;
        setEach(rows({ a: "one" }));
        setEach(rows({ a: "one" }));
        expect(reads).toBe(first);
        setEach(rows({ a: "two" }));
        expect(reads).toBeGreaterThan(first);
        expect(container.querySelector("li")?.textContent).toBe("two");
    });
});

describe("shallowEqual", () => {
    it("is true for the same values and false for a changed one or another set of fields", () => {
        expect(shallowEqual({ a: 1, b: "x" }, { a: 1, b: "x" })).toBe(true);
        expect(shallowEqual({ a: 1 }, { a: 2 })).toBe(false);
        expect(shallowEqual<Record<string, number>>({ a: 1 }, { a: 1, b: 2 })).toBe(false);
        expect(shallowEqual({ n: { x: 1 } }, { n: { x: 1 } })).toBe(false);
    });
});
