#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Move in test kit fixture generator (docs/specs/SPEC_MOVE_IN_TEST_KIT_2026_12_16.md).
//
// Usage:
//   node scripts/move-in-testkit/generate.mjs --platform <windows|macos|linux>
//       --persona <riley|alex> --home <target-home> --appdata <target-appdata>
//       --out <dir> [--seed <n>] [--overcap] [--self-check] [--scan-only]
//
// Builds a synthetic messy laptop fixture tree, ground-truth.json and checksums.json in <out> (which must
// be empty or absent). Files are written under <out>/home and <out>/appdata; staging copies them to the
// target paths recorded in ground-truth.json. Fixtures are synthetic only; planted values are constructed
// at run time and never written into the repository.

import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { buildFixtureDefinition, buildScanOnlyFixture, addOvercapFile } from "./lib/fixture.mjs";
import { buildGroundTruth, selfCheck as runSelfCheck, loadPersonaPlan } from "./lib/ground-truth.mjs";
import { PLATFORMS } from "./lib/platform.mjs";

export const DEFAULT_SEED = 20261216;

function parseArgs(argv) {
    const args = {
        platform: null,
        persona: null,
        home: null,
        appdata: null,
        out: null,
        seed: DEFAULT_SEED,
        overcap: false,
        selfCheck: false,
        scanOnly: false,
    };
    for (let i = 0; i < argv.length; i++) {
        const arg = argv[i];
        if (arg === "--overcap") args.overcap = true;
        else if (arg === "--self-check") args.selfCheck = true;
        else if (arg === "--scan-only") args.scanOnly = true;
        else if (arg === "--help" || arg === "-h") args.help = true;
        else if (arg.startsWith("--")) {
            const name = arg.slice(2);
            const value = argv[++i];
            if (value === undefined) throw new Error(`missing value for ${arg}`);
            if (name === "platform") args.platform = value;
            else if (name === "persona") args.persona = value;
            else if (name === "home") args.home = value;
            else if (name === "appdata") args.appdata = value;
            else if (name === "out") args.out = value;
            else if (name === "seed") {
                const n = Number(value);
                if (!Number.isFinite(n)) throw new Error(`--seed must be a number: ${value}`);
                args.seed = n;
            } else throw new Error(`unknown option ${arg}`);
        } else {
            throw new Error(`unexpected argument ${arg}`);
        }
    }
    return args;
}

function usage() {
    return [
        "Usage: node scripts/move-in-testkit/generate.mjs --platform <windows|macos|linux>",
        "  --persona <riley|alex> --home <target-home> --appdata <target-appdata> --out <dir>",
        "  [--seed <n>] [--overcap] [--self-check] [--scan-only]",
    ].join("\n");
}

export function generateFixture({
    platform,
    persona,
    seed = DEFAULT_SEED,
    home,
    appdata,
    out,
    overcap = false,
    selfCheck = false,
    scanOnly = false,
}) {
    if (!PLATFORMS.includes(platform)) throw new Error(`unknown platform: ${platform}`);
    if (!persona) throw new Error("--persona is required");
    if (!home || !appdata) throw new Error("--home and --appdata are required");
    if (!out) throw new Error("--out is required");
    const homePath = path.resolve(home);
    const appdataPath = path.resolve(appdata);
    const outPath = path.resolve(out);
    if (fs.existsSync(outPath)) {
        const entries = fs.readdirSync(outPath);
        if (entries.length > 0) throw new Error(`--out directory is not empty: ${outPath}`);
    }
    const ctx = scanOnly
        ? buildScanOnlyFixture({ platform, persona, seed, home: homePath, appdata: appdataPath })
        : buildFixtureDefinition({ platform, persona, seed, home: homePath, appdata: appdataPath });
    if (overcap && !scanOnly) addOvercapFile(ctx);
    const personaPlan = scanOnly ? { id: persona, name: persona, folders: { allowed: [], private: [], skipped: [], renames: [] }, variants: {} } : loadPersonaPlan(persona);
    const groundTruth = buildGroundTruth(ctx, { personaPlan });
    if (selfCheck) runSelfCheck(ctx, groundTruth);

    fs.mkdirSync(outPath, { recursive: true });
    for (const file of ctx.files.values()) {
        const dest = path.join(outPath, file.root, ...file.relPath.split("/"));
        fs.mkdirSync(path.dirname(dest), { recursive: true });
        if (file.sparseSize !== undefined) {
            const fd = fs.openSync(dest, "w");
            fs.ftruncateSync(fd, file.sparseSize);
            fs.closeSync(fd);
        } else {
            fs.writeFileSync(dest, file.data);
        }
    }
    fs.writeFileSync(path.join(outPath, "ground-truth.json"), JSON.stringify(groundTruth, null, 2) + "\n");
    fs.writeFileSync(
        path.join(outPath, "checksums.json"),
        JSON.stringify(
            {
                schemaVersion: 1,
                fixtureId: groundTruth.fixtureId,
                generatorVersion: groundTruth.generatorVersion,
                files: groundTruth.files,
            },
            null,
            2
        ) + "\n"
    );
    const totalBytes = groundTruth.files.reduce((sum, f) => sum + f.bytes, 0);
    const summary =
        `fixture ${groundTruth.fixtureId} files=${groundTruth.files.length} bytes=${totalBytes} ` +
        `sessions=${groundTruth.totals.sessions} parsed=${groundTruth.totals.parsed} ` +
        `duplicates=${groundTruth.totals.duplicates} failed=${groundTruth.totals.failed} planted=${groundTruth.plantedValues.length}`;
    return { groundTruth, summary, outPath };
}

export async function main(argv = process.argv.slice(2)) {
    let args;
    try {
        args = parseArgs(argv);
        if (args.help) {
            console.log(usage());
            return 0;
        }
        const result = generateFixture(args);
        console.log(result.summary);
        if (args.selfCheck) console.log("self-check ok");
        return 0;
    } catch (error) {
        console.error(`generate: ${error.message}`);
        if (args?.help === undefined) console.error(usage());
        return 1;
    }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
    process.exitCode = await main();
}
