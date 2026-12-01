// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Unit tests for check-instant-path.mjs: what it finds, what an afterPaint call and an allow marker hide.

import { describe, expect, it } from "vitest";
import { scan } from "./check-instant-path.mjs";

const kinds = (src) => scan(src).map((f) => f.what);

describe("check-instant-path", () => {
    it("finds a layout read, an await, a srv call and a fuzzy index in the path", () => {
        expect(kinds("const r = el.getBoundingClientRect();")).toEqual(["a layout read"]);
        expect(kinds("const h = list.offsetHeight;")).toEqual(["a layout read"]);
        expect(kinds("await load();")).toEqual(["an await"]);
        expect(kinds("RpcApi.ListAgentDefinitionsCommand(c);")).toEqual(["a srv call"]);
        expect(kinds("const f = new Fuse(items);")).toEqual(["a fuzzy index built"]);
    });

    it("lets an afterPaint step do all of it", () => {
        expect(kinds("afterPaint(() => {\n  const r = el.getBoundingClientRect();\n  void RpcApi.X(c);\n});")).toEqual([]);
    });

    it("lets an afterControlPaint step do all of it too, and finds a fire-and-forget call or a picture capture outside one", () => {
        expect(kinds("afterControlPaint(model, 'flush', () => void RpcApi.X(c));")).toEqual([]);
        expect(kinds("fireAndForget(() => close());")).toEqual(["a fire-and-forget call"]);
        expect(kinds("const url = await toPng(el);")).toEqual(["an await", "a picture capture"]);
    });

    it("looks again after the afterPaint call closes", () => {
        expect(kinds("afterPaint(() => run(a(b)));\nconst r = el.getBoundingClientRect();")).toEqual(["a layout read"]);
    });

    it("does not read comments", () => {
        expect(kinds("// getBoundingClientRect and await are named here\n/* RpcApi.X */")).toEqual([]);
    });

    it("lets a line opt out, on itself or on the line above, and no other", () => {
        expect(kinds("el.scrollIntoView(); // instant-path: allow the selection must be shown")).toEqual([]);
        expect(kinds("// instant-path: allow the selection must be shown\nel.scrollIntoView();")).toEqual([]);
        expect(kinds("// instant-path: allow the selection must be shown\nconst a = 1;\nel.scrollIntoView();")).toEqual(["a layout read"]);
    });

    it("reports the line", () => {
        expect(scan("const a = 1;\nconst r = el.getBoundingClientRect();")).toEqual([
            { line: 2, what: "a layout read", text: "const r = el.getBoundingClientRect();" },
        ]);
    });
});
