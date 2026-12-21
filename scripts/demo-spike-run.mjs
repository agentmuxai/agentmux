#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Serves dist/demo and dumps two headless pages: ?mode=empty, then
// ?mode=seed&tour=1. Writes the spike JSON and the gzipped sizes next to the
// bundle. Does not run on narko.
//
//   node scripts/demo-spike-run.mjs [--dir dist/demo]

import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath } from "node:url";
import { demoTourProblems } from "./lib/demo-bundle.mjs";

const host = os.hostname().toLowerCase();
if (host.includes("narko") && process.env.SPIKE_ALLOW_NARKO !== "1") {
    console.error("[demo-spike] refusing to run on narko. Run this on gamerlove.");
    process.exit(2);
}

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const dirFlag = process.argv.indexOf("--dir");
const demoDir = path.resolve(root, dirFlag > 0 ? process.argv[dirFlag + 1] : "dist/demo");
if (!fs.existsSync(path.join(demoDir, "index.html"))) {
    console.error(`[demo-spike] no index.html in ${demoDir}. Build it with scripts/build-demo.mjs first.`);
    process.exit(2);
}

const DEMO_BASE = "/demo/";

const MIME = {
    ".html": "text/html; charset=utf-8",
    ".js": "text/javascript",
    ".mjs": "text/javascript",
    ".css": "text/css",
    ".json": "application/json",
    ".svg": "image/svg+xml",
    ".png": "image/png",
    ".woff2": "font/woff2",
    ".wasm": "application/wasm",
    ".map": "application/json",
};

function serve(dir) {
    return new Promise((resolve) => {
        const server = http.createServer((req, res) => {
            const url = new URL(req.url ?? "/", "http://127.0.0.1");
            const pathname = decodeURIComponent(url.pathname);
            if (pathname === "/" || pathname === "/demo") {
                res.writeHead(302, { Location: DEMO_BASE });
                res.end();
                return;
            }
            if (!pathname.startsWith(DEMO_BASE)) {
                res.writeHead(404);
                res.end("not found");
                return;
            }
            const rel = pathname.slice(DEMO_BASE.length) || "index.html";
            const file = path.normalize(path.join(dir, rel));
            const inside = file === dir || file.startsWith(dir + path.sep);
            if (!inside || !fs.existsSync(file) || fs.statSync(file).isDirectory()) {
                res.writeHead(404);
                res.end("not found");
                return;
            }
            res.writeHead(200, { "Content-Type": MIME[path.extname(file)] ?? "application/octet-stream" });
            fs.createReadStream(file).pipe(res);
        });
        server.listen(0, "127.0.0.1", () => {
            const addr = server.address();
            resolve({ server, port: typeof addr === "object" && addr ? addr.port : 0 });
        });
    });
}

function findChrome() {
    if (process.env.CHROME && fs.existsSync(process.env.CHROME)) return process.env.CHROME;
    const candidates = [
        "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
        "C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe",
        "/usr/bin/google-chrome",
        "/usr/bin/google-chrome-stable",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    ];
    return candidates.find((candidate) => fs.existsSync(candidate)) ?? "chrome";
}

function dump(chrome, url, budgetMs) {
    return new Promise((resolve, reject) => {
        const child = spawn(chrome, [
            "--headless=new",
            "--disable-gpu",
            "--no-sandbox",
            "--disable-dev-shm-usage",
            `--virtual-time-budget=${budgetMs}`,
            "--timeout=180000",
            "--dump-dom",
            url,
        ], { stdio: ["ignore", "pipe", "pipe"] });
        let out = "";
        let err = "";
        child.stdout.on("data", (chunk) => {
            out += chunk;
        });
        child.stderr.on("data", (chunk) => {
            err += chunk;
        });
        child.on("error", reject);
        child.on("close", (code) => {
            if (!out.includes("demo-spike-report")) {
                reject(new Error(`chrome exit ${code}, no report.\n${err.slice(-2000)}`));
                return;
            }
            resolve(out);
        });
    });
}

function reportFrom(dom) {
    const match = dom.match(/<pre id="demo-spike-report">([\s\S]*?)<\/pre>/);
    if (!match) throw new Error("the dump has no demo-spike-report");
    const text = match[1]
        .replace(/&lt;/g, "<")
        .replace(/&gt;/g, ">")
        .replace(/&quot;/g, '"')
        .replace(/&#39;/g, "'")
        .replace(/&amp;/g, "&");
    return JSON.parse(text);
}

function gzipLen(file) {
    return zlib.gzipSync(fs.readFileSync(file), { level: 9 }).length;
}

function walk(dir) {
    const files = [];
    for (const name of fs.readdirSync(dir)) {
        const full = path.join(dir, name);
        if (fs.statSync(full).isDirectory()) files.push(...walk(full));
        else files.push(full);
    }
    return files;
}

function sizes(dir, bootNames) {
    const files = walk(dir);
    const rows = files.map((file) => {
        const rel = path.relative(dir, file).replaceAll("\\", "/");
        const gz = gzipLen(file);
        return { rel, gz, map: rel.endsWith(".map"), js: rel.endsWith(".js"), css: rel.endsWith(".css") };
    });
    const sum = (pred) => rows.filter(pred).reduce((n, row) => n + row.gz, 0);
    const boot = new Set(bootNames);
    const other = rows
        .filter((row) => !row.map && !row.js && !row.css)
        .sort((a, b) => b.gz - a.gz)
        .map((row) => ({ rel: row.rel, gz: row.gz }));
    return {
        gzipTotal: sum((row) => !row.map),
        gzipJs: sum((row) => row.js),
        gzipCss: sum((row) => row.css),
        gzipOther: sum((row) => !row.map && !row.js && !row.css),
        gzipMaps: sum((row) => row.map),
        gzipBoot: sum((row) => !row.map && boot.has(row.rel)),
        files: rows.length,
        otherCount: other.length,
        otherFiles: other,
    };
}

function bootFiles(resources) {
    const names = new Set();
    for (const resource of resources ?? []) {
        try {
            let pathname = new URL(resource).pathname;
            if (pathname.startsWith(DEMO_BASE)) pathname = pathname.slice(DEMO_BASE.length);
            pathname = pathname.replace(/^\//, "");
            if (pathname) names.add(decodeURIComponent(pathname));
        } catch {
            // A resource that is not a URL is not a file in the bundle.
        }
    }
    return [...names];
}

const { server, port } = await serve(demoDir);
const chrome = findChrome();
try {
    const emptyDom = await dump(chrome, `http://127.0.0.1:${port}${DEMO_BASE}?mode=empty`, 30000);
    const tourDom = await dump(chrome, `http://127.0.0.1:${port}${DEMO_BASE}?mode=seed&tour=1`, 90000);
    const empty = reportFrom(emptyDom);
    const tour = reportFrom(tourDom);
    const boot = bootFiles(tour.bootResources);
    const measured = sizes(demoDir, boot);
    const out = { measured, bootFiles: boot, empty: slim(empty), tour: slim(tour) };
    const outFile = path.join(demoDir, "spike-report.json");
    fs.writeFileSync(outFile, JSON.stringify(out, null, 2));
    console.log(`[demo-spike] wrote ${outFile}`);
    const { otherFiles, ...sizeSummary } = measured;
    console.log(JSON.stringify({
        measured: sizeSummary,
        otherTop: otherFiles.slice(0, 30),
        bootFiles: boot,
        emptyMarker: empty.marker,
        tourMarker: tour.marker,
        distinct: tour.distinct,
        views: tour.views,
    }, null, 2));
    const problems = demoTourProblems(tour);
    if (problems.length) {
        console.error(`[demo-spike] tour gate failed:\n- ${problems.join("\n- ")}`);
        process.exitCode = 1;
    }
} finally {
    server.close();
}

/** Drop the per-call resource list from the saved copy of a run; the sizes already used it. */
function slim(report) {
    const { resources, ...rest } = report;
    return { ...rest, resourceCount: Array.isArray(resources) ? resources.length : 0 };
}
