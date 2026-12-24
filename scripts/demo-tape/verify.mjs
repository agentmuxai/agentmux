#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The landing demo's privacy scan: the invented story data and the built bundle must carry no
// real host, user folder, email outside the demo domain, secret-shaped value, or local deny term.
// An optional deny list (one term per line) is read from --denylist or DEMO_PRIVACY_DENYLIST so
// the fleet's names never have to live in this public repository.
//
//   node scripts/demo-tape/verify.mjs [--bundle dist/demo] [--data frontend/demo-host] [--denylist <file>]

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { isMain } from "../lib/is-main.mjs";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");

const ALLOWED_HOST = /^(localhost|127\.0\.0\.1|\[::1\])$/i;
const ALLOWED_SUFFIX = /\.(example|test)$/i;
const ALLOWED_EMAIL_DOMAIN = /^(acme\.example|example\.(invalid|test))$/i;
const SECRET_SHAPE = /AKIA[0-9A-Z]{16}|ghp_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|sk-[A-Za-z0-9]{20,}|-----BEGIN [A-Z ]+PRIVATE KEY-----/;
// `/home/web_user` is Emscripten's virtual filesystem home in third-party fallback code, not a real user.
// Case-sensitive on purpose: a URL path such as `/Home/...` in the upstream Chromium credits is not a user folder.
const MACHINE_PATH = /[A-Za-z]:\\+Users|\/home\/(?!web_user\b)[a-z0-9_-]+|\/Users\/[A-Za-z0-9_-]+/;
const PRODUCT_PATH = /\.agentmux|AGENTMUX_/i;
const REAL_EMAIL = /[\w.+-]+@([\w-]+(?:\.[\w-]+)*\.[a-z]{2,})/gi;
const URL_IN_TEXT = /https?:\/\/([a-z0-9.-]+)/gi;

/** Read deny terms from a file (blank lines and # comments skipped). */
export function readDenylist(file) {
    if (!file) return [];
    if (!fs.existsSync(file)) throw new Error(`deny list not found: ${file}`);
    return fs
        .readFileSync(file, "utf8")
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter((line) => line && !line.startsWith("#"));
}

/** Problems in an invented story/data text. `deny` terms are matched case-insensitively. */
export function dataProblems(text, label, deny = []) {
    const problems = [];
    for (const match of text.matchAll(URL_IN_TEXT)) {
        const host = match[1];
        if (!ALLOWED_HOST.test(host) && !ALLOWED_SUFFIX.test(host)) {
            problems.push(`${label}: non-demo host ${host}`);
        }
    }
    for (const match of text.matchAll(REAL_EMAIL)) {
        if (!ALLOWED_EMAIL_DOMAIN.test(match[1])) problems.push(`${label}: non-demo email ${match[0]}`);
    }
    if (MACHINE_PATH.test(text)) problems.push(`${label}: machine path or user folder`);
    // The build-time version placeholder is public app code, not a private path.
    if (PRODUCT_PATH.test(text.replaceAll("__AGENTMUX_VERSION__", ""))) problems.push(`${label}: product-internal path or variable`);
    if (SECRET_SHAPE.test(text)) problems.push(`${label}: secret-shaped value`);
    const lower = text.toLowerCase();
    for (const term of deny) {
        if (term && lower.includes(term.toLowerCase())) problems.push(`${label}: deny-listed term`);
    }
    return problems;
}

/** Problems in the built bundle: no source maps, machine paths, secret shapes or local deny terms. */
export function bundleProblems(text, label, deny = []) {
    const problems = [];
    if (label.endsWith(".map")) problems.push(`${label}: source map shipped`);
    if (MACHINE_PATH.test(text)) problems.push(`${label}: machine path or user folder`);
    if (SECRET_SHAPE.test(text)) problems.push(`${label}: secret-shaped value`);
    const lower = text.toLowerCase();
    for (const term of deny) {
        if (term && lower.includes(term.toLowerCase())) problems.push(`${label}: deny-listed term`);
    }
    return problems;
}

function walk(dir) {
    const out = [];
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
        const full = path.join(dir, entry.name);
        if (entry.isDirectory()) out.push(...walk(full));
        else out.push(full);
    }
    return out;
}

/** Scan the demo host's non-test source files. */
export function scanDataDir(dir, deny = []) {
    const problems = [];
    let files = 0;
    for (const full of walk(dir)) {
        const rel = path.relative(ROOT, full).replaceAll("\\", "/");
        if (/\.test\.[cm]?[jt]sx?$/.test(rel)) continue;
        if (!/\.(ts|tsx|js|json)$/.test(rel)) continue;
        files += 1;
        problems.push(...dataProblems(fs.readFileSync(full, "utf8"), rel, deny));
    }
    return { files, problems };
}

/** Scan a built demo bundle's text files (and flag any .map). */
export function scanBundleDir(dir, deny = []) {
    const problems = [];
    let files = 0;
    if (!fs.existsSync(dir)) return { files, problems, missing: true };
    for (const full of walk(dir)) {
        const rel = path.relative(dir, full).replaceAll("\\", "/");
        files += 1;
        if (rel.endsWith(".map")) {
            problems.push(`${rel}: source map shipped`);
            continue;
        }
        if (!/\.(html|js|mjs|css|json|txt|svg)$/.test(rel)) continue;
        problems.push(...bundleProblems(fs.readFileSync(full, "utf8"), rel, deny));
    }
    return { files, problems };
}

export function parseArgs(argv) {
    const opts = { bundle: "dist/demo", data: "frontend/demo-host", denylist: process.env.DEMO_PRIVACY_DENYLIST ?? "" };
    for (let i = 0; i < argv.length; i++) {
        const arg = argv[i];
        if (arg === "--bundle" || arg === "--data" || arg === "--denylist") {
            const value = argv[++i];
            if (!value) throw new Error(`${arg} needs a path`);
            opts[arg.slice(2)] = value;
        } else {
            throw new Error(`unknown argument ${arg}`);
        }
    }
    return opts;
}

export function verifyDemo({ bundle, data, denylist }, root = ROOT) {
    const deny = readDenylist(denylist);
    const dataDir = path.resolve(root, data);
    const bundleDir = path.resolve(root, bundle);
    const dataScan = scanDataDir(dataDir, deny);
    const bundleScan = scanBundleDir(bundleDir, deny);
    const problems = [...dataScan.problems, ...bundleScan.problems];
    return { files: dataScan.files + bundleScan.files, problems, missingBundle: Boolean(bundleScan.missing), denylistTerms: deny.length };
}

function main(argv = process.argv.slice(2)) {
    let opts;
    try {
        opts = parseArgs(argv);
    } catch (err) {
        console.error(`[demo-verify] ${err.message}`);
        process.exit(2);
    }
    const result = verifyDemo(opts);
    if (result.problems.length) {
        console.error(`[demo-verify] ${result.problems.length} privacy problem(s):`);
        for (const problem of result.problems.slice(0, 40)) console.error(`  - ${problem}`);
        process.exit(1);
    }
    console.log(
        `[demo-verify] clean: ${result.files} file(s) scanned` +
            (result.missingBundle ? " (bundle not built yet, skipped)" : "") +
            `, ${result.denylistTerms} deny term(s)`
    );
}

if (isMain(import.meta.url)) main();
