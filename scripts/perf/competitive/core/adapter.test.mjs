// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { ADAPTER_METHODS, assertAdapter, loadAdapter } from "./adapter.mjs";

const complete = () => Object.fromEntries(Object.keys(ADAPTER_METHODS).map((m) => [m, () => {}]));

let dir;
beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "bench-adapters-"));
});
afterEach(() => rmSync(dir, { recursive: true, force: true }));

describe("assertAdapter", () => {
    it("accepts an adapter with every method", () => {
        const a = complete();
        expect(assertAdapter(a)).toBe(a);
    });
    it("names every missing method", () => {
        const a = complete();
        delete a.ready;
        delete a.stop;
        a.launch = "not a function";
        expect(() => assertAdapter(a, "demo")).toThrow("demo lacks: launch, ready, stop");
        expect(() => assertAdapter(null)).toThrow(/not an object/);
    });
});

describe("loadAdapter", () => {
    it("loads a complete adapter file and refuses an incomplete one", async () => {
        const methods = Object.keys(ADAPTER_METHODS).map((m) => `${m}() {}`).join(",");
        writeFileSync(join(dir, "good.mjs"), `export default { ${methods} };`);
        writeFileSync(join(dir, "bad.mjs"), "export default { describe() {} };");
        expect(typeof (await loadAdapter("good", dir)).launch).toBe("function");
        await expect(loadAdapter("bad", dir)).rejects.toThrow(/lacks: /);
    });
    it("refuses a name that could reach another file, and a missing file", async () => {
        await expect(loadAdapter("../escape", dir)).rejects.toThrow(/not a plain name/);
        await expect(loadAdapter("absent", dir)).rejects.toThrow(/no adapter file absent.mjs/);
    });
});
