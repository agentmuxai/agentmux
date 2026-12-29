// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// check-kani-run.mjs: a Kani run that passed must also have checked every proof.
//
// `cargo kani` passes when a proof module is no longer compiled in, and when a `kani::cover!` can't be reached (the proof may
// then be about no input at all). Both fail here.
//
//   node scripts/check-kani-run.mjs <log of cargo kani> [crate folder]          run by .github/workflows/kani-proofs.yml

import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

/** The number of `#[kani::proof]` functions in one Rust file. */
export function proofsIn(text) {
    return (text.match(/^\s*#\[kani::proof\]/gm) ?? []).length;
}

/** Every Rust file under `dir` that holds a proof, with how many. */
export function proofFiles(dir) {
    return readdirSync(dir, { recursive: true, withFileTypes: true })
        .filter((e) => e.isFile() && e.name.endsWith(".rs"))
        .map((e) => join(e.parentPath, e.name))
        .map((file) => ({ file, proofs: proofsIn(readFileSync(file, "utf8")) }))
        .filter((f) => f.proofs > 0);
}

/** What is wrong with a run that should have checked `written` proofs; empty when nothing is. */
export function problems(log, written) {
    const total = log.match(/Complete - (\d+) successfully verified harnesses, (\d+) failures, (\d+) total/);
    if (!total) return ["the log has no summary of a finished run"];
    const [verified, failures, checked] = total.slice(1).map(Number);
    const found = [];
    if (failures > 0) found.push(`${failures} of ${checked} proofs failed`);
    if (checked !== written) found.push(`${written} proofs are in the source, ${checked} were checked`);
    if (verified + failures !== checked) found.push(`the summary doesn't add up: ${total[0]}`);
    let proof = "?";
    for (const line of log.split(/\r?\n/)) {
        proof = line.match(/Checking harness (\S+?)\.\.\.$/)?.[1] ?? proof;
        const cover = line.match(/\*\* (\d+) of (\d+) cover properties satisfied/);
        if (cover && cover[1] !== cover[2]) found.push(`${proof} reached ${cover[1]} of the ${cover[2]} cases it says it covers`);
    }
    return found;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
    const [log, crate = "crates/srv-core/src"] = process.argv.slice(2);
    const written = proofFiles(crate).reduce((sum, f) => sum + f.proofs, 0);
    const found = problems(readFileSync(log, "utf8"), written);
    for (const line of found) console.error(`::error::${line}`);
    if (found.length > 0) process.exit(1);
    console.log(`All ${written} proofs in ${crate} were checked, and each reached every case it says it covers.`);
}
