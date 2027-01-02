// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { assertAdapter } from "../core/adapter.mjs";
import { gate, loadProducts } from "../core/config.mjs";
import wave, { createWaveAdapter, macProgram, windowsCandidates } from "./wave.mjs";

const ENV = { LOCALAPPDATA: "C:\\Users\\u\\AppData\\Local", ProgramFiles: "C:\\Program Files", PATH: "x" };
const EXE = "C:\\Users\\u\\AppData\\Local\\Programs\\waveterm\\Wave.exe";

describe("the Wave adapter", () => {
    it("is complete, may be run, and is not cleared for publication", () => {
        expect(() => assertAdapter(wave, "wave")).not.toThrow();
        const product = loadProducts().find((p) => p.id === "wave");
        expect(gate(product, "run")).toBe(product);
        expect(() => gate(product, "publish")).toThrow(/not cleared for publication/);
    });
    it("finds the installer's folder on Windows and the program inside a macOS app", async () => {
        expect(windowsCandidates(ENV)[0]).toBe(EXE);
        expect(macProgram("/Applications/Wave.app").replace(/\\/g, "/")).toBe("/Applications/Wave.app/Contents/MacOS/Wave");
    });
    it("adds only the switch that lets it quit without asking, so a run never leaves it behind", async () => {
        const s = await createWaveAdapter({ env: ENV, exists: (p) => p === EXE }).settings({ driver: { os: "windows" } });
        expect(s.env).toEqual({ ...ENV, WAVETERM_NOCONFIRMQUIT: "1" });
    });
});
