// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { bundleProblems, dataProblems, readDenylist, scanBundleDir, scanDataDir } from "./verify.mjs";

describe("the demo privacy scan", () => {
    it("accepts invented acme/demo hosts and the demo email domain", () => {
        const text = 'fetch("https://demo.example/acme-web/pull/142"); fetch("http://127.0.0.1:4710/shop.html"); // dev@acme.example';
        expect(dataProblems(text, "seed.ts")).toEqual([]);
        expect(dataProblems('const v = __AGENTMUX_VERSION__;', "fake-transport.ts")).toEqual([]);
    });

    it("catches a real host, email, machine path, secret shape and deny-listed term", () => {
        const text = [
            "https://real-company.com/x",
            "alice@real-company.com",
            "C:\\Users\\alice\\project",
            "ghp_abcdefghijklmnopqrstuvwxyz",
            "this mentions ExampleInternal",
        ].join("\n");
        const problems = dataProblems(text, "seed.ts", ["exampleinternal"]);
        const all = problems.join("\n");
        expect(all).toMatch(/non-demo host real-company\.com/);
        expect(all).toMatch(/non-demo email alice@real-company\.com/);
        expect(all).toMatch(/machine path or user folder/);
        expect(all).toMatch(/secret-shaped value/);
        expect(all).toMatch(/deny-listed term/);
    });

    it("flags source maps and machine paths in a built bundle", () => {
        expect(bundleProblems("console.log(1)", "assets/app.js")).toEqual([]);
        expect(bundleProblems("x", "assets/app.js.map").join("\n")).toMatch(/source map shipped/);
        expect(bundleProblems('const p="/home/alice/secret";', "assets/app.js").join("\n")).toMatch(/machine path/);
        // An upstream licence URL's `/Home/...` is case-sensitive and not a user folder.
        expect(bundleProblems("https://example.invalid/Home/tablebases-1", "licenses/CREDITS.html")).toEqual([]);
    });

    it("scans data files (skipping tests) and a bundle directory, and reads deny lists", () => {
        const root = fs.mkdtempSync(path.join(os.tmpdir(), "demo-privacy-"));
        try {
            const data = path.join(root, "data");
            const bundle = path.join(root, "bundle");
            fs.mkdirSync(data);
            fs.mkdirSync(path.join(bundle, "assets"), { recursive: true });
            fs.writeFileSync(path.join(data, "story.ts"), 'const url = "https://demo.example/acme-web";');
            fs.writeFileSync(path.join(data, "story.test.ts"), 'const url = "https://real-site.com";');
            fs.writeFileSync(path.join(bundle, "index.html"), '<script src="/demo/assets/app.js"></script>');
            fs.writeFileSync(path.join(bundle, "assets", "app.js"), "console.log('ok');");
            const deny = path.join(root, "deny.txt");
            fs.writeFileSync(deny, "# local terms\nsecretname\n");
            expect(scanDataDir(data, readDenylist(deny))).toEqual({ files: 1, problems: [] });
            expect(scanBundleDir(bundle, readDenylist(deny))).toEqual({ files: 2, problems: [] });
            fs.writeFileSync(path.join(bundle, "assets", "app.js.map"), "{}");
            expect(scanBundleDir(bundle, []).problems.join("\n")).toMatch(/source map shipped/);
            expect(() => readDenylist(path.join(root, "missing-deny.txt"))).toThrow(/deny list not found/);
        } finally {
            fs.rmSync(root, { recursive: true, force: true });
        }
    });
});
