#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Package the landing live demo as the release asset the landing unpacks:
// agentmux-demo-<version>.tar.gz with index.html at the archive root.
//
//   node scripts/package-demo.mjs --version <x.y.z> [--out <file>] [--skip-build]
//
// Without --skip-build it builds dist/demo from this commit first and checks the bundle.

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import zlib from "node:zlib";
import { isMain } from "./lib/is-main.mjs";
import { verifyDemoBundle } from "./lib/demo-bundle.mjs";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

export function parsePackageArgs(argv, root = ROOT) {
    const opts = { version: "", out: "", skipBuild: false };
    for (let i = 0; i < argv.length; i++) {
        const arg = argv[i];
        if (arg === "--version" || arg === "--out") {
            const value = argv[++i];
            if (!value || value.startsWith("--")) throw new Error(`${arg} needs a value`);
            if (arg === "--version") opts.version = value.replace(/^v/, "");
            else opts.out = value;
        } else if (arg === "--skip-build") {
            opts.skipBuild = true;
        } else {
            throw new Error(`unknown argument ${arg}`);
        }
    }
    if (!/^\d+\.\d+\.\d+$/.test(opts.version)) throw new Error("--version <x.y.z> is required");
    opts.out = path.resolve(root, opts.out || `dist/agentmux-demo-${opts.version}.tar.gz`);
    return opts;
}

function walkFiles(dir) {
    const out = [];
    const visit = (current) => {
        for (const name of fs.readdirSync(current).sort()) {
            const full = path.join(current, name);
            if (fs.statSync(full).isDirectory()) visit(full);
            else if (fs.statSync(full).isFile()) out.push({ full, rel: path.relative(dir, full).replaceAll("\\", "/") });
        }
    };
    visit(dir);
    return out.sort((a, b) => (a.rel < b.rel ? -1 : a.rel > b.rel ? 1 : 0));
}

function tarHeader(name, size) {
    const header = Buffer.alloc(512, 0);
    let prefix = "";
    let short = name;
    if (name.length > 100) {
        const at = name.lastIndexOf("/", 156);
        if (at <= 0 || at > 155 || name.length - at - 1 > 100) throw new Error(`archive path too long: ${name}`);
        prefix = name.slice(0, at);
        short = name.slice(at + 1);
    }
    header.write(short, 0, 100, "ascii");
    header.write("0000644\0", 100, 8, "ascii");
    header.write("0000000\0", 108, 8, "ascii");
    header.write("0000000\0", 116, 8, "ascii");
    header.write(`${size.toString(8).padStart(11, "0")}\0`, 124, 12, "ascii");
    header.write("00000000000\0", 136, 12, "ascii");
    header.write("        ", 148, 8, "ascii");
    header.write("0", 156, 1, "ascii");
    header.write("ustar\0", 257, 6, "ascii");
    header.write("00", 263, 2, "ascii");
    if (prefix) header.write(prefix, 345, 155, "ascii");
    let sum = 0;
    for (const byte of header) sum += byte;
    header.write(`${sum.toString(8).padStart(6, "0")}\0 `, 148, 8, "ascii");
    return header;
}

/** A deterministic tar.gz with every entry of `demoDir` at the archive root. */
export function tarGzDir(dir) {
    const chunks = [];
    for (const { full, rel } of walkFiles(dir)) {
        const data = fs.readFileSync(full);
        chunks.push(tarHeader(rel, data.length), data);
        const pad = (512 - (data.length % 512)) % 512;
        if (pad) chunks.push(Buffer.alloc(pad, 0));
    }
    chunks.push(Buffer.alloc(1024, 0));
    return zlib.gzipSync(Buffer.concat(chunks), { level: 9 });
}

/** Make the tar.gz with index.html at the archive root and return its facts. */
export function packDemo(demoDir, outFile) {
    const checked = verifyDemoBundle(demoDir);
    if (!fs.existsSync(path.join(demoDir, "index.html"))) throw new Error(`${demoDir} has no index.html`);
    const archive = tarGzDir(demoDir);
    fs.mkdirSync(path.dirname(outFile), { recursive: true });
    fs.writeFileSync(outFile, archive);
    return { files: checked.files, size: archive.length, sha256: createHash("sha256").update(archive).digest("hex") };
}

function main(argv = process.argv.slice(2)) {
    let opts;
    try {
        opts = parsePackageArgs(argv);
    } catch (err) {
        console.error(`[package-demo] ${err.message}`);
        console.error("usage: node scripts/package-demo.mjs --version <x.y.z> [--out <file>] [--skip-build]");
        process.exit(2);
    }
    const demoDir = path.join(ROOT, "dist", "demo");
    if (!opts.skipBuild) {
        const build = spawnSync(process.execPath, [path.join(ROOT, "scripts", "build-demo.mjs")], {
            cwd: ROOT,
            stdio: "inherit",
        });
        if (build.status !== 0) process.exit(build.status ?? 1);
    }
    try {
        const packed = packDemo(demoDir, opts.out);
        console.log(
            `[package-demo] ${path.relative(ROOT, opts.out)}: ${packed.files} files, ${packed.size} bytes, sha256 ${packed.sha256}`
        );
    } catch (err) {
        console.error(`[package-demo] ${err.message}`);
        process.exit(1);
    }
}

if (isMain(import.meta.url)) main();
