#!/usr/bin/env node
// check-closed-docs-folders.mjs — CI gate: no file in the docs/ folders that are closed in this repository.
//
// Reports, retrospectives, incident write-ups, research, plans and status notes are working documents. They are
// not kept in this public repository, so their folders under docs/ stay empty. A runbook that users or
// contributors need goes in docs/debug/; a design goes in docs/specs/.
//
// Whole-tree, not changed-files: nothing tracked is in a closed folder, so it can't fail a change that did not
// add the file.
//
// Usage:
//   node scripts/check-closed-docs-folders.mjs
import { execFileSync } from "node:child_process";

const CLOSED = ["analysis", "investigations", "plans", "research"];

// `icase`: `docs/Reports/` is the same folder on Windows and macOS.
const found = execFileSync("git", ["ls-files", "-z", "--", ...CLOSED.map((d) => `:(icase)docs/${d}/`)], {
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
})
    .split("\0")
    .filter(Boolean);

if (found.length) {
    console.error("");
    console.error("These files are in a docs/ folder that is closed in this repository:");
    console.error("");
    for (const p of found) console.error(`  ${p}`);
    console.error("");
    console.error("Reports, retrospectives, incident write-ups, research, plans and status notes are not");
    console.error("kept in this public repository. Take the file out of this change and keep it in a private");
    console.error("repository. A runbook users or contributors need goes in docs/debug/; a design goes in");
    console.error("docs/specs/.");
    console.error("");
    process.exit(1);
}

console.error(`check-closed-docs-folders: ok (${CLOSED.length} folders, all empty)`);
