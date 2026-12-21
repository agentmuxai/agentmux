#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The landing demo bundle: the same app as the web build, with
// frontend/demo-host chosen as its host module. Output is dist/demo, built for
// base /demo/ with no source maps, the demo page head (noindex and CSP), and
// the unused PDF/font assets pruned.
//
//   node scripts/build-demo.mjs [--out <dir>]     default: dist/demo
//
// The production Vite build needs about a 6 GB heap and does not run on narko.

import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { injectDemoHead, pruneDemoBundle, rebaseDemoHtml, verifyDemoBundle } from "./lib/demo-bundle.mjs";

const host = os.hostname().toLowerCase();
if (host.includes("narko") && process.env.SPIKE_ALLOW_NARKO !== "1") {
    console.error("[build-demo] refusing to build on narko. Run this on gamerlove.");
    process.exit(2);
}

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const outFlag = process.argv.indexOf("--out");
if (outFlag > 0 && !process.argv[outFlag + 1]) {
    console.error("usage: node scripts/build-demo.mjs [--out <dir>]");
    process.exit(2);
}
const outDir = path.resolve(root, outFlag > 0 ? process.argv[outFlag + 1] : "dist/demo");

const vite = path.join(root, "node_modules", "vite", "bin", "vite.js");
const result = spawnSync(process.execPath, [vite, "build", "--mode", "production", "--config", "vite.config.ts", "--outDir", outDir, "--emptyOutDir"], {
    cwd: root,
    stdio: "inherit",
    env: {
        ...process.env,
        NODE_OPTIONS: process.env.NODE_OPTIONS ?? "--max-old-space-size=6144",
        AGENTMUX_DEMO: "1",
        VITE_DEMO: "1",
        AGENTMUX_HOST_MODULE: path.join(root, "frontend", "demo-host", "demo-host-module.ts"),
        VITE_MUXBUS_CLIENT_ID: process.env.VITE_MUXBUS_CLIENT_ID ?? "agentmux-web-unset",
    },
});
if (result.status !== 0) process.exit(result.status ?? 1);
const indexPath = path.join(outDir, "index.html");
const html = fs.readFileSync(indexPath, "utf8");
fs.writeFileSync(indexPath, injectDemoHead(rebaseDemoHtml(html)));
const removed = pruneDemoBundle(outDir);
const checked = verifyDemoBundle(outDir);
console.log(`[build-demo] built ${outDir}: ${checked.files} files, pruned ${removed.length} unused file(s)`);
