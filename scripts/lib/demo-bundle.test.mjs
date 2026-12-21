// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import {
    demoContentSecurityPolicy,
    injectDemoHead,
    isPrunedDemoFile,
    verifyDemoBundle,
} from "./demo-bundle.mjs";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

describe("the demo bundle's page head", () => {
    it("adds noindex and the CSP before any script, once", () => {
        const html = '<!doctype html><html><head><meta charset="UTF-8" /><script type="module" src="/demo/assets/app.js"></script></head><body></body></html>';
        const once = injectDemoHead(html);
        expect(once).toContain('<meta name="robots" content="noindex">');
        expect(once).toContain('http-equiv="Content-Security-Policy"');
        expect(once).toContain("connect-src &#39;none&#39;".replaceAll("&#39;", "'"));
        expect(once).toContain("default-src 'self'");
        expect(once.indexOf("Content-Security-Policy")).toBeLessThan(once.indexOf("assets/app.js"));
        expect(injectDemoHead(once)).toBe(once);
        expect(demoContentSecurityPolicy()).toContain("connect-src 'none'");
    });
});

describe("the demo bundle's pruned files", () => {
    it("drops PDF workers, bcmaps, the symbols font, TTF/Type1 fonts and source maps", () => {
        for (const rel of [
            "assets/pdf.worker.min-abc.mjs",
            "assets/UniJIS-UCS2-H-abc.bcmap",
            "fonts/hacknerdmono-symbols.woff2",
            "assets/LiberationSans-Regular-abc.ttf",
            "assets/FoxitSerif-abc.pfb",
            "assets/app.js.map",
        ]) {
            expect(isPrunedDemoFile(rel), rel).toBe(true);
        }
        for (const rel of [
            "assets/app.js",
            "assets/app.css",
            "fonts/inter-variable.woff2",
            "fontawesome/webfonts/fa-solid-900.woff2",
            "licenses/THIRD_PARTY_NOTICES.txt",
            "index.html",
        ]) {
            expect(isPrunedDemoFile(rel), rel).toBe(false);
        }
    });

    it("refuses a bundle with a map or a missing head meta", () => {
        const dir = fs.mkdtempSync(path.join(os.tmpdir(), "demo-bundle-"));
        try {
            fs.writeFileSync(path.join(dir, "index.html"), '<html><head></head><body><script src="/demo/assets/app.js"></script></body></html>');
            expect(() => verifyDemoBundle(dir)).toThrow(/noindex/);
            const html = injectDemoHead(fs.readFileSync(path.join(dir, "index.html"), "utf8"));
            fs.writeFileSync(path.join(dir, "index.html"), html);
            expect(verifyDemoBundle(dir).files).toBe(1);
            fs.writeFileSync(path.join(dir, "app.js.map"), "{}");
            expect(() => verifyDemoBundle(dir)).toThrow(/source maps/);
        } finally {
            fs.rmSync(dir, { recursive: true, force: true });
        }
    });
});
