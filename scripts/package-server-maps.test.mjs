// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// scripts/package-server.sh --strip-maps leaves the web UI's source maps out of the Headless package and keeps them in the folder
// it was given (the release packs them into the platform's maps archive from there); without the flag the package is as it was.
// build-server-package.yml packs the maps before it strips them, and the release takes that archive from its own artifact.
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const script = join(ROOT, "scripts", "package-server.sh");
const workflow = readFileSync(join(ROOT, ".github", "workflows", "build-server-package.yml"), "utf8").replace(/\r\n/g, "\n");

function fixture() {
    const dir = mkdtempSync(join(tmpdir(), "pack-maps-"));
    const bin = join(dir, "bin");
    const web = join(dir, "web");
    mkdirSync(bin);
    mkdirSync(join(web, "assets"), { recursive: true });
    for (const p of ["agentmux", "agentmux-srv", "agentmux-mcp", "agentmux-bashwrap", "agentmux-tray"]) writeFileSync(join(bin, p), "x");
    writeFileSync(join(web, "index.html"), "<html>");
    writeFileSync(join(web, "assets", "index-abc.js"), "//# sourceMappingURL=index-abc.js.map\n");
    writeFileSync(join(web, "assets", "index-abc.js.map"), "{}");
    return { dir, bin, web, out: join(dir, "out") };
}

function packed(f, extra) {
    const r = spawnSync("bash", [script, "--os", "linux", "--arch", "x64", "--bin-dir", f.bin, "--web-dir", f.web, "--out", f.out, "--version", "9.9.9", ...extra], { encoding: "utf8" });
    expect(r.status, r.stderr).toBe(0);
    const dest = join(f.dir, "unpacked");
    mkdirSync(dest);
    const tarball = join("out", readdirSync(f.out).find((n) => n.endsWith(".tar.gz")));
    expect(spawnSync("tar", ["-xzf", tarball, "-C", "unpacked"], { cwd: f.dir }).status).toBe(0);
    return join(dest, readdirSync(dest)[0], "web");
}

describe("package-server.sh --strip-maps", () => {
    it("leaves the maps out of the package and the chunks and page in", () => {
        const f = fixture();
        const web = packed(f, ["--strip-maps"]);
        expect(existsSync(join(web, "assets", "index-abc.js.map"))).toBe(false);
        expect(existsSync(join(web, "assets", "index-abc.js"))).toBe(true);
        expect(existsSync(join(web, "index.html"))).toBe(true);
    });

    it("never touches the folder it was given", () => {
        const f = fixture();
        packed(f, ["--strip-maps"]);
        expect(existsSync(join(f.web, "assets", "index-abc.js.map"))).toBe(true);
    });

    it("keeps the maps when it is not asked to strip them", () => {
        const f = fixture();
        expect(existsSync(join(packed(f, []), "assets", "index-abc.js.map"))).toBe(true);
    });
});

describe("build-server-package.yml: the maps go to their own archive before the package drops them", () => {
    it("packs each leg's maps right after the web UI is built, from that build, and uploads the archive as its own artifact", () => {
        const build = workflow.indexOf("- name: Build the web UI");
        const pack = workflow.indexOf("- name: Pack the web UI's source maps");
        expect(build).toBeGreaterThan(0);
        expect(pack).toBeGreaterThan(build);
        expect(workflow).toContain('bash scripts/pack-frontend-maps.sh "headless-${{ matrix.os }}-${{ matrix.arch }}" "$version" dist-maps dist/web');
        expect(workflow).toContain("name: server-web-maps-${{ matrix.os }}-${{ matrix.arch }}");
        expect(workflow).toContain("path: dist-maps/AgentMux_*_headless-*-frontend-maps.tar.xz");
    });

    it("both packings (the unsigned legs' and the signed macOS one) strip the maps", () => {
        const calls = [...workflow.matchAll(/bash scripts\/package-server\.sh [^\n]*\\\n[^\n]*/g)].map((m) => m[0]);
        expect(calls).toHaveLength(2);
        for (const c of calls) expect(c).toContain("--strip-maps");
    });
});
