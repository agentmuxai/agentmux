// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { CONFIG_DIR, configHash, gate, loadHosts, loadProducts, loadProfiles, plan, productProblems, refusal } from "./config.mjs";

const product = (over = {}) => ({
    id: "demo",
    name: "Demo",
    adapter: "demo",
    client: "desktop",
    kind: "desktop",
    platforms: ["windows", "macos", "linux"],
    include: "measure",
    pin: "latest",
    publish: false,
    terms: { status: "allowed", reviewedOn: "2026-12-07", sources: ["https://example.com/terms"] },
    ...over,
});
const withTerms = (t) => product({ terms: { sources: [], reviewedOn: "2026-12-07", ...t } });

let dir;
beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "bench-config-"));
});
afterEach(() => rmSync(dir, { recursive: true, force: true }));

describe("the shipped configuration", () => {
    const products = loadProducts();
    const byId = Object.fromEntries(products.map((p) => [p.id, p]));

    it("is well formed, and every product has its terms recorded", () => {
        expect(products.length).toBeGreaterThan(10);
        for (const p of products) expect(productProblems(p), p.id).toEqual([]);
    });
    it("cannot run Factory or Conductor (terms restrict), and cannot run Grok Build until its terms are read", () => {
        for (const id of ["factory-desktop", "conductor", "grok-build-desktop"]) {
            expect(refusal(byId[id], "run"), id).toMatch(/terms/);
            expect(() => gate(byId[id], "run")).toThrow();
        }
    });
    it("clears no product for publication yet", () => {
        for (const p of products) expect(p.publish, p.id).toBe(false);
        for (const p of products) expect(refusal(p, "publish"), p.id).not.toBeNull();
    });
    it("lets AgentMux run, and keeps the desktop apps that take no mock endpoint load-and-idle only", () => {
        expect(refusal(byId.agentmux, "run")).toBeNull();
        for (const id of ["codex-desktop", "claude-desktop", "grok-build-desktop"]) expect(byId[id].include).toBe("load-and-idle-only");
    });
    it("lists desktop apps only (the benchmark's scope)", () => {
        for (const p of products) expect(p.kind, p.id).toBe("desktop");
    });
    it("holds no quotation of a clause", () => {
        for (const p of products) for (const c of p.terms.conditions ?? []) expect(c).not.toMatch(/["“”]/);
    });
    it("has the monthly and full profiles, the monthly one without the first runs and the growth run", () => {
        const profiles = loadProfiles();
        expect(profiles.monthly).toMatchObject({ first: 0, growth: false, capMinutes: 120 });
        expect(profiles.full).toMatchObject({ first: 2, growth: true });
    });
    it("loads the example hosts file", () => {
        expect(loadHosts(join(CONFIG_DIR, "hosts.example.json")).map((h) => h.os).sort()).toEqual(["linux", "macos", "windows"]);
    });
});

describe("productProblems", () => {
    it("accepts a well formed product", () => expect(productProblems(product())).toEqual([]));
    it("rejects an unknown status, a missing reviewedOn, and conditions that quote", () => {
        expect(productProblems(withTerms({ status: "maybe" }))[0]).toMatch(/terms.status/);
        expect(productProblems(product({ terms: { status: "allowed", sources: [] } }))[0]).toMatch(/reviewedOn/);
        expect(productProblems(withTerms({ status: "allowed-with-conditions", conditions: ["it says \"no benchmarks\""] }))[0]).toMatch(/quotation/);
        expect(productProblems(withTerms({ status: "allowed-with-conditions" }))[0]).toMatch(/needs its conditions/);
    });
    it("rejects an unread product that carries a review date, and a publish flag on a product that may not run", () => {
        expect(productProblems(withTerms({ status: "unread" }))[0]).toMatch(/no reviewedOn/);
        expect(productProblems(product({ publish: true, terms: { status: "restricted", reviewedOn: "2026-12-07", sources: [] } }))[0]).toMatch(/publish needs/);
    });
    it("rejects a bad id, an adapter name that could leave the folder, and an excluded product without a reason", () => {
        expect(productProblems(product({ id: "Bad Id" }))[0]).toMatch(/id must/);
        expect(productProblems(product({ adapter: "../x" }))[0]).toMatch(/adapter must/);
        expect(productProblems(product({ include: "excluded" }))[0]).toMatch(/needs its reason/);
    });
});

describe("the gate", () => {
    it("lets an allowed product run, and publish only when its flag was set by a person", () => {
        expect(gate(product(), "run").id).toBe("demo");
        expect(() => gate(product(), "publish")).toThrow(/not cleared for publication/);
        expect(gate(product({ publish: true }), "publish").id).toBe("demo");
    });
    it("refuses an unread or restricted product for any purpose, and an excluded one", () => {
        expect(() => gate(withTerms({ status: "unread", reviewedOn: null }), "run")).toThrow(/not been read/);
        expect(() => gate(withTerms({ status: "restricted" }), "run")).toThrow(/restrict benchmarking/);
        expect(() => gate(product({ include: "excluded", reason: "left out" }), "run")).toThrow(/excluded \(left out\)/);
    });
});

describe("plan", () => {
    it("runs what the platform and the terms allow and names every product it skips", () => {
        const products = [product({ id: "a" }), product({ id: "b", platforms: ["macos"] }), withTerms({ status: "unread", reviewedOn: null }), product({ id: "c", include: "excluded", reason: "r" })];
        products[2].id = "u";
        const { run, skipped } = plan(products, "windows");
        expect(run.map((p) => p.id)).toEqual(["a"]);
        expect(skipped.map((s) => s.id)).toEqual(["b", "u", "c"]);
        expect(skipped[0].reason).toMatch(/not available natively on windows/);
    });
});

describe("loading", () => {
    it("names every problem, and a repeated id", () => {
        const path = join(dir, "products.json");
        writeFileSync(path, JSON.stringify({ products: [product({ id: "x", kind: "tablet" }), product({ id: "y" }), product({ id: "y" })] }));
        expect(() => loadProducts(path)).toThrow(/kind must be[\s\S]*y: appears more than once/);
    });
    it("refuses a products file with no products array, so the terms gate never has nothing to check", () => {
        const path = join(dir, "products.json");
        writeFileSync(path, JSON.stringify({}));
        expect(() => loadProducts(path)).toThrow(/products must be an array/);
        writeFileSync(path, JSON.stringify({ products: {} }));
        expect(() => loadProducts(path)).toThrow(/products must be an array/);
    });
    it("checks a profile's growthMinutes: a whole number, and required when growth is on", () => {
        const path = join(dir, "profiles.json");
        const profile = (o = {}) => ({ first: 0, cold: 5, warm: 10, memoryPasses: 1, growth: false, capMinutes: 120, ...o });
        const load = (o) => {
            writeFileSync(path, JSON.stringify({ profiles: { p: profile(o) } }));
            return loadProfiles(path);
        };
        expect(() => load({ growth: true })).toThrow(/profile p: growthMinutes is required when growth is true/);
        expect(() => load({ growth: true, growthMinutes: -1 })).toThrow(/profile p: growthMinutes must be a whole number/);
        expect(() => load({ growth: true, growthMinutes: 1.5 })).toThrow(/profile p: growthMinutes must be a whole number/);
        expect(() => load({ growth: false, growthMinutes: "60" })).toThrow(/profile p: growthMinutes must be a whole number/);
        expect(load({ growth: true, growthMinutes: 60 }).p.growthMinutes).toBe(60);
        expect(load({ growth: false }).p.growth).toBe(false);
    });
    it("checks the hosts file: ids, os, custodian, repeats", () => {
        const path = join(dir, "hosts.json");
        const host = (o = {}) => ({ id: "h1", os: "linux", custodian: "someone", ...o });
        writeFileSync(path, JSON.stringify({ hosts: [host(), host()] }));
        expect(() => loadHosts(path)).toThrow(/more than once/);
        writeFileSync(path, JSON.stringify({ hosts: [host({ os: "plan9" })] }));
        expect(() => loadHosts(path)).toThrow(/os must be/);
        writeFileSync(path, JSON.stringify({ hosts: [host({ custodian: "" })] }));
        expect(() => loadHosts(path)).toThrow(/custodian is required/);
    });
    it("hashes the configuration by content, so a change shows in every later run", () => {
        const a = join(dir, "a.json");
        writeFileSync(a, JSON.stringify({ x: 1 }));
        const h1 = configHash(a);
        writeFileSync(a, JSON.stringify({ x: 2 }));
        expect(configHash(a)).not.toBe(h1);
        expect(h1).toMatch(/^[0-9a-f]{16}$/);
    });
});
