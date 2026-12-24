// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The macOS and Windows desktop packages build the server and the host with thin LTO (scripts/release-lto.sh). Nothing
// on screen says so when it is lost: the build is only slow, or runs out of memory. Set in a wider place it would reach
// Linux and the remote helpers, which keep Cargo.toml's full LTO.

import { spawnSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (...parts) => readFileSync(join(ROOT, ...parts), "utf8").replace(/\r\n/g, "\n");
const SETTING = "CARGO_PROFILE_RELEASE_LTO";

/** The lines of a script that name a build or the LTO switch, in order, comments left out. */
function steps(text) {
    return text
        .split("\n")
        .map((l) => l.trim())
        .filter((l) => /^(release_lto_begin|release_lto_end|build_srv|task (build:backend|build:host|bundle)|bash scripts\/build-remote-helpers\.sh.*)$/.test(l))
        .map((l) => (l.startsWith("bash scripts/build-remote-helpers.sh") ? "helpers" : l.replace(/^task /, "")))
        .map((l) => (l === "build_srv" ? "build:backend" : l));
}

describe("thin LTO in the desktop packages", () => {
    it("Windows: on for the server and the host, off for what is built after them", () => {
        expect(steps(read("scripts", "package.sh"))).toEqual(["release_lto_begin", "build:backend", "build:host", "release_lto_end", "bundle"]);
    });

    it("macOS: on for each piece built by itself and for both built together, never for the helpers", () => {
        const script = read("scripts", "package-macos.sh");
        const at = script.indexOf('case "$ONLY" in\n    srv)');
        const end = script.indexOf("\nesac\n", at);
        expect(at).toBeGreaterThan(0);
        const piece = (name) => {
            const from = script.indexOf(`\n    ${name})\n`, at);
            return steps(script.slice(from, script.indexOf("exit 0 ;;", from)));
        };
        expect(piece("srv")).toEqual(["release_lto_begin", "build:backend"]);
        expect(piece("host")).toEqual(["release_lto_begin", "build:host"]);
        expect(piece("helpers")).toEqual(["helpers"]);
        const together = steps(script.slice(end));
        expect(together.slice(0, 5)).toEqual(["release_lto_begin", "build:backend", "build:host", "release_lto_end", "bundle"]);
        expect(together.slice(5)).not.toContain("release_lto_begin");
    });

    it("nothing else asks for it: Linux, the helpers and Cargo.toml keep full LTO", () => {
        const others = [
            ["scripts", "package-linux.sh"],
            ["scripts", "build-remote-helpers.sh"],
            ...readdirSync(join(ROOT, ".github", "workflows"))
                .filter((f) => f.endsWith(".yml"))
                .map((f) => [".github", "workflows", f]),
        ];
        const asking = others.filter((p) => new RegExp(`${SETTING}|release-lto\\.sh`).test(read(...p))).map((p) => p.join("/"));
        expect(asking).toEqual([]);
        const release = read("Cargo.toml").split("[profile.release]\n")[1].split("\n[")[0];
        expect(release).toMatch(/^lto = true$/m);
    });
});

describe.skipIf(process.platform === "win32")("release-lto.sh", () => {
    /** What a build sees before, between and after the two calls. */
    function seen(env = {}) {
        const { [SETTING]: _, ...clean } = process.env;
        const show = `bash -c 'echo "=\${${SETTING}-unset}"'`;
        const r = spawnSync("bash", ["-euo", "pipefail", "-c", `. scripts/release-lto.sh; ${show}; release_lto_begin >/dev/null; ${show}; release_lto_end; ${show}`], {
            cwd: ROOT,
            env: { ...clean, ...env },
            encoding: "utf8",
        });
        expect(r.status, r.stderr).toBe(0);
        return r.stdout.trim().split("\n");
    }

    it("sets thin for what runs between begin and end only", () => {
        expect(seen()).toEqual(["=unset", "=thin", "=unset"]);
    });

    it("leaves a value the caller set alone", () => {
        expect(seen({ [SETTING]: "true" })).toEqual(["=true", "=true", "=true"]);
    });
});

describe.skipIf(process.platform === "win32")("the macOS server's own settings (build_srv in package-macos.sh)", () => {
    const UNITS = "CARGO_PROFILE_RELEASE_CODEGEN_UNITS";
    const SPEED = "CARGO_PROFILE_RELEASE_OPT_LEVEL";

    /** What the server's build sees, and what a build after it (the host) sees, as "units level". */
    function seen(env = {}) {
        const script = read("scripts", "package-macos.sh");
        const from = script.indexOf("\nbuild_srv() {\n");
        expect(from).toBeGreaterThan(0);
        const body = script.slice(from, script.indexOf("\n}\n", from) + 3);
        const { [UNITS]: _u, [SPEED]: _s, ...clean } = process.env;
        const task = `task() { bash -c 'echo "$1 \${${UNITS}-unset} \${${SPEED}-unset}"' _ "$1"; }`;
        const r = spawnSync("bash", ["-euo", "pipefail", "-c", `${task}\n${body}\nbuild_srv\ntask build:host`], {
            env: { ...clean, ...env },
            encoding: "utf8",
        });
        expect(r.status, r.stderr).toBe(0);
        return r.stdout.trim().split("\n");
    }

    it("16 units and optimised for speed, as the server packages, and nothing of it left for the host", () => {
        expect(seen()).toEqual(["build:backend 16 2", "build:host unset unset"]);
    });

    it("leaves a value the caller set alone", () => {
        expect(seen({ [UNITS]: "1", [SPEED]: "s" })).toEqual(["build:backend 1 s", "build:host 1 s"]);
    });

    it("is what the fast-release profile says", () => {
        const fast = read("Cargo.toml").split("[profile.fast-release]\n")[1].split("\n[")[0];
        expect(fast).toMatch(/^lto = "thin"/m);
        expect(fast).toMatch(/^codegen-units = 16\b/m);
        expect(fast).toMatch(/^opt-level = 2\b/m);
    });

    it("every server build of the script goes through it", () => {
        const script = read("scripts", "package-macos.sh");
        expect(script.match(/^\s*build_srv$/gm)).toHaveLength(2);
        expect(script.match(/^[^#\n]*\btask build:backend\b/gm)).toHaveLength(1);
    });
});
