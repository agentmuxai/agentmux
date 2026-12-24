#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Refuses `producer | grep -q` in a shell that runs with pipefail. `grep -q` leaves at its first match; a producer that
// still has something to write is then ended by SIGPIPE, the pipeline is 141, and the line reads that as "no match".
// So a check fails a good build by chance, and one written the other way round (`if ... | grep -q bad; then exit 1`)
// lets a bad one through. Give grep its input without a pipeline instead:
//     grep -q PATTERN <<< "$value"          for a value
//     grep -q PATTERN <<< "$(command)"      for a command's output (assign it first if the command's failure matters)
//     grep -q PATTERN < <(command)          for output too large to hold
// A line that runs without pipefail although its file has it (a script handed to `sh -c`) says so with a
// `# quiet-grep: <why>` comment.
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

// a single `|`, then grep with -q (alone or bundled) or --quiet among its options
const PIPED = /(?<!\|)\|&?(?!\|)\s*(?:[ef])?grep\s+(?:(?:-[A-Za-z]+(?:\s+\d+)?|--(?!quiet)[a-z-]+(?:=\S+)?)\s+)*(?:-[A-Za-z]*q[A-Za-z]*|--quiet)(?=\s|;|\)|$)/;

/** The script runs with pipefail somewhere: it sets it, or a workflow step asks for `shell: bash` (which sets it). */
export function usesPipefail(path, text) {
    return /\bpipefail\b/.test(text) || (/\.ya?ml$/.test(path) && /^\s*shell:\s*bash\s*$/m.test(text));
}

/** The lines (1-based) on which a pipeline ends in a quiet grep. A pipeline carried over two lines counts. */
export function quietGrepPipes(text) {
    const lines = text.replace(/\r\n/g, "\n").split("\n");
    const found = [];
    for (let i = 0; i < lines.length; i++) {
        const line = lines[i].trim();
        if (line.startsWith("#") || /# quiet-grep: \S/.test(line)) continue;
        const carried = i > 0 && /(?<!\|)\|\s*\\?$/.test(lines[i - 1].trim()) && !lines[i - 1].trim().startsWith("#");
        // a YAML block scalar's `run: |` is not a pipe
        const before = carried && !/:\s*[|>][-+]?$/.test(lines[i - 1].trim()) ? "| " : "";
        if (PIPED.test(before + line)) found.push(i + 1);
    }
    return found;
}

function shellFiles(dir, wanted) {
    return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
        const path = join(dir, e.name);
        if (e.isDirectory()) return e.name === "node_modules" ? [] : shellFiles(path, wanted);
        return wanted.test(e.name) ? [path] : [];
    });
}

export function scan(root = ROOT) {
    const files = [...shellFiles(join(root, ".github", "workflows"), /\.ya?ml$/), ...shellFiles(join(root, "scripts"), /\.sh$/)];
    return files.sort().flatMap((path) => {
        const text = readFileSync(path, "utf8");
        const name = relative(root, path).replace(/\\/g, "/");
        return usesPipefail(name, text) ? quietGrepPipes(text).map((line) => `${name}:${line}`) : [];
    });
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
    const found = scan();
    if (found.length) {
        console.error(`ERROR: a pipeline ends in grep -q where pipefail is on (it can fail, or pass, by timing):\n  ${found.join("\n  ")}`);
        console.error('Use `grep -q PATTERN <<< "$value"` or `<<< "$(command)"` instead: see the top of scripts/check-quiet-grep-pipes.mjs.');
        process.exit(1);
    }
    console.log("check-quiet-grep-pipes: ok. No pipeline ends in grep -q where pipefail is on.");
}
