// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Guards where a release build gets debug line tables: in the Windows release build alone, whose PDBs
// scripts/pack-windows-symbols.sh keeps so that a minidump of a wedged srv names its functions. Asked for in
// Cargo.toml's [profile.release] it reaches every platform, and under full LTO with one codegen unit macOS and
// Linux carry the debug info through the whole link only to strip it (the macOS release build took 5 hours where
// it had taken about 90 minutes). Nothing on screen says so when it happens: the build is only slow.

import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const repoRoot = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (...parts) => readFileSync(join(repoRoot, ...parts), "utf8");

const SETTING = "CARGO_PROFILE_RELEASE_DEBUG";

/** The lines of one section of Cargo.toml, comments left out. */
function section(name) {
    const lines = read("Cargo.toml").split(/\r?\n/);
    const start = lines.findIndex((l) => l.trim() === `[${name}]`);
    if (start < 0) throw new Error(`no [${name}] in Cargo.toml`);
    const body = [];
    for (const line of lines.slice(start + 1)) {
        if (line.startsWith("[")) break;
        if (line.trim() && !line.trim().startsWith("#")) body.push(line.trim());
    }
    return body;
}

/** The line number of the first line of `text` that is exactly `wanted` once trimmed. */
function lineOf(text, wanted) {
    const at = text.split(/\r?\n/).findIndex((l) => l.trim() === wanted);
    if (at < 0) throw new Error(`no line "${wanted}"`);
    return at;
}

describe("release debug line tables: the Windows release build only", () => {
    it("the release profile asks for no debug info, so no platform pays for it by default", () => {
        const release = section("profile.release");
        expect(release.filter((l) => /^debug\b/.test(l))).toEqual([]);
        // What the release profile is otherwise: the settings that make debug info expensive to carry.
        expect(release).toContain("lto = true");
        expect(release).toContain("codegen-units = 1");
        expect(release).toContain("strip = true");
    });

    it("the Windows release packager asks for them around the two builds whose PDBs it packs", () => {
        const packager = read("scripts", "package.sh");
        const set = lineOf(packager, `export ${SETTING}=line-tables-only`);
        const srv = lineOf(packager, "task build:backend");
        const host = lineOf(packager, "task build:host");
        const pack = lineOf(packager, 'bash scripts/pack-windows-symbols.sh "$VERSION" "$OUTDIR"');
        const cleared = lineOf(packager, `unset ${SETTING}`);
        const bundle = lineOf(packager, "task bundle");

        expect(set).toBeLessThan(srv);
        expect(srv).toBeLessThan(host);
        expect(host).toBeLessThan(cleared);
        expect(host).toBeLessThan(pack);
        // Cleared before anything else is built, so the remote helpers for other platforms keep the profile.
        expect(cleared).toBeLessThan(bundle);
    });

    it("it is a release that gets them, and a value the caller set is left alone", () => {
        const packager = read("scripts", "package.sh").split(/\r?\n/);
        const set = packager.findIndex((l) => l.trim() === `export ${SETTING}=line-tables-only`);
        expect(packager[set - 1].trim()).toBe(`if [ "\${STRIP_MAPS:-0}" = "1" ] && [ -z "\${${SETTING}:-}" ]; then`);
    });

    it("nothing that builds for macOS or Linux asks for them", () => {
        const others = [
            ["scripts", "package-macos.sh"],
            ["scripts", "package-linux.sh"],
            ["scripts", "build-remote-helpers.sh"],
            ["Taskfile.yml"],
            ...readdirSync(join(repoRoot, ".github", "workflows"))
                .filter((f) => f.endsWith(".yml"))
                .map((f) => [".github", "workflows", f]),
        ];
        const asking = others.filter((parts) => read(...parts).includes(SETTING)).map((parts) => parts.join("/"));
        expect(asking).toEqual([]);
    });
});
