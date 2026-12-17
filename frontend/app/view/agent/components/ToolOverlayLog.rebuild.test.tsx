// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A finished tool's result is built once. The streaming buffer hands each mounted tool a new node object when
 * anything about it changes (a flush, a timing field, its place in the document); the result below it must keep
 * the rows it already drew when nothing the result shows changed, not build every row again.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { ToolNode } from "../../../agent-model/types";
import { ToolOverlayLog } from "./ToolOverlayLog";

vi.mock("@/app/motion/motion", () => ({ shouldReduceMotion: () => false }));
vi.mock("@/app/store/global", () => ({
    getSettingsKeyAtom: () => () => undefined,
    isDev: () => false,
}));

afterEach(() => cleanup());

const file = Array.from({ length: 60 }, (_, i) => `const v${i} = ${i};`).join("\n");
const read = (over: Partial<ToolNode> = {}): ToolNode => ({
    type: "tool",
    id: "tc-read",
    tool: "Read",
    params: { file_path: "/tmp/a.ts" },
    status: "success",
    collapsed: false,
    summary: "Read /tmp/a.ts",
    result: { content: file } as any,
    ...over,
});

/** What the page is told for a change to the node: the rows it still has, and the writes. */
function change(next: (n: ToolNode) => ToolNode) {
    const [node, setNode] = createSignal<ToolNode>(read());
    const { container } = render(() => <ToolOverlayLog node={node()} />);
    const before = [...container.querySelectorAll(".agent-preview-line")];
    const mo = new MutationObserver(() => {});
    mo.observe(container, { childList: true, subtree: true, characterData: true, attributes: true });
    setNode(next);
    const records = mo.takeRecords().length;
    mo.disconnect();
    const after = [...container.querySelectorAll(".agent-preview-line")];
    return { rows: before.length, kept: after.filter((r, i) => r === before[i]).length, records };
}

describe("a finished Read's rows", () => {
    it("are not drawn again when the node is a new object with the same content", () => {
        const w = change((n) => ({ ...n }));
        expect(w.rows).toBe(60);
        expect(w.kept).toBe(60);
        expect(w.records).toBe(0);
    });

    it("are not drawn again when the finished tool gains the fields that come after its result", () => {
        const w = change((n) => ({
            ...n,
            duration: 2,
            collapsed: true,
            summary: "Read /tmp/a.ts (60 lines)",
            resultSource: { stream: "s", gen: "g", line: 7 },
        }));
        expect(w.rows).toBe(60);
        expect(w.kept).toBe(60);
        expect(w.records).toBe(0);
    });

    it("are not drawn again when the result is the same text in a new object", () => {
        const w = change((n) => ({ ...n, result: { content: file } as any, params: { file_path: "/tmp/a.ts" } }));
        expect(w.rows).toBe(60);
        expect(w.kept).toBe(60);
        expect(w.records).toBe(0);
    });

    it("are drawn again, with the new text, when the result changed", () => {
        const [node, setNode] = createSignal<ToolNode>(read());
        const { container } = render(() => <ToolOverlayLog node={node()} />);
        setNode((n) => ({ ...n, result: { content: `${file}\nconst last = 1;` } as any }));
        expect(container.querySelectorAll(".agent-preview-line").length).toBe(61);
        expect(container.textContent).toContain("const last = 1;");
    });
});
