// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import zlib from "node:zlib";
import { describe, expect, it } from "vitest";
import { packDemo, parsePackageArgs } from "../package-demo.mjs";

function tarNames(gz) {
    const tar = zlib.gunzipSync(gz);
    const names = [];
    for (let offset = 0; offset + 512 <= tar.length; ) {
        const header = tar.subarray(offset, offset + 512);
        if (header.every((b) => b === 0)) break;
        const name = header.subarray(0, 100).toString("utf8").replace(/\0.*$/, "");
        const prefix = header.subarray(345, 500).toString("utf8").replace(/\0.*$/, "");
        const size = parseInt(header.subarray(124, 136).toString("ascii").replace(/\0.*$/, ""), 8);
        names.push(prefix ? `${prefix}/${name}` : name);
        offset += 512 + Math.ceil(size / 512) * 512;
    }
    return names;
}

describe("the landing demo release asset", () => {
    it("parses the version and default asset name", () => {
        const opts = parsePackageArgs(["--version", "v0.60.90"], process.cwd());
        expect(opts.version).toBe("0.60.90");
        expect(opts.out).toBe(path.resolve(process.cwd(), "dist/agentmux-demo-0.60.90.tar.gz"));
        expect(() => parsePackageArgs([], process.cwd())).toThrow(/--version/);
        expect(() => parsePackageArgs(["--out"], process.cwd())).toThrow(/needs a value/);
    });

    it("packs a verified bundle with index.html at the archive root", () => {
        const root = fs.mkdtempSync(path.join(os.tmpdir(), "demo-pkg-"));
        try {
            const demo = path.join(root, "demo");
            fs.mkdirSync(path.join(demo, "assets"), { recursive: true });
            const html =
                '<html><head><meta name="robots" content="noindex"><meta http-equiv="Content-Security-Policy" content="default-src \'self\'; connect-src \'none\'"><script src="/demo/assets/app.js"></script></head><body></body></html>';
            fs.writeFileSync(path.join(demo, "index.html"), html);
            fs.writeFileSync(path.join(demo, "assets", "app.js"), "console.log(1);");
            const out = path.join(root, "agentmux-demo-1.2.3.tar.gz");
            const packed = packDemo(demo, out);
            expect(packed.files).toBe(2);
            expect(fs.existsSync(out)).toBe(true);
            const names = tarNames(fs.readFileSync(out));
            expect(names).toContain("index.html");
            expect(names).toContain("assets/app.js");
            expect(names.every((n) => !n.startsWith("./") && !n.startsWith("demo/"))).toBe(true);
        } finally {
            fs.rmSync(root, { recursive: true, force: true });
        }
    });
});
