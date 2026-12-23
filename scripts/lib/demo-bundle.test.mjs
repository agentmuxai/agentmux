// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import {
    demoContentSecurityPolicy,
    demoTourProblems,
    injectDemoHead,
    isPrunedDemoFile,
    rebaseDemoHtml,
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

    it("moves root-relative favicon and public links under /demo/", () => {
        const html = '<head><link rel="icon" href="/favicon.svg" /><script src="/demo/early-boot.js"></script></head>';
        expect(rebaseDemoHtml(html)).toBe(
            '<head><link rel="icon" href="/demo/favicon.svg" /><script src="/demo/early-boot.js"></script></head>'
        );
        expect(rebaseDemoHtml(rebaseDemoHtml(html))).toBe(rebaseDemoHtml(html));
    });
});

describe("the demo tour gate", () => {
    it("passes a booted tour with all views, the banner, no errors and a count under the limit", () => {
        expect(
            demoTourProblems({
                marker: "booted",
                distinct: 103,
                errors: [],
                banner: "DEMO DATA — preview only",
                views: [{ label: "Agent", opened: true }],
                interactions: {
                    questionOptions: ["Stripe", "PayPal", "Manual test double"],
                    answered: true,
                    cardMoved: true,
                },
            })
        ).toEqual([]);
    });

    it("names a missing banner, an error, a closed view and too many commands", () => {
        const problems = demoTourProblems({
            marker: "failed",
            distinct: 151,
            errors: ["blocked request: connect-src https://example.com"],
            banner: null,
            views: [{ label: "Swarm", opened: false }],
            interactions: { questionOptions: ["Stripe"], answered: false, cardMoved: false },
        });
        expect(problems.join("\n")).toMatch(/did not boot/);
        expect(problems.join("\n")).toMatch(/blocked request/);
        expect(problems.join("\n")).toMatch(/banner is missing/);
        expect(problems.join("\n")).toMatch(/view did not open: Swarm/);
        expect(problems.join("\n")).toMatch(/exceed the limit 150/);
        expect(problems.join("\n")).toMatch(/did not offer three options/);
        expect(problems.join("\n")).toMatch(/question was not answered/);
        expect(problems.join("\n")).toMatch(/named Kanban card did not move/);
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
            fs.writeFileSync(
                path.join(dir, "index.html"),
                html.replace("</head>", '<link rel="icon" href="/favicon.svg" /></head>')
            );
            expect(() => verifyDemoBundle(dir)).toThrow(/root URLs/);
            fs.writeFileSync(path.join(dir, "index.html"), html);
            fs.writeFileSync(path.join(dir, "app.js.map"), "{}");
            expect(() => verifyDemoBundle(dir)).toThrow(/source maps/);
        } finally {
            fs.rmSync(dir, { recursive: true, force: true });
        }
    });
});
