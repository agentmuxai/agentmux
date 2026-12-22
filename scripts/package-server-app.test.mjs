// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// scripts/package-server.sh puts "AgentMux Headless.app" beside bin/ when it is given one for macOS (--app-dir), refuses it for
// another system and for a folder that is not an app, and makes the same package as before when it is not given.
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const script = join(ROOT, "scripts", "package-server.sh");

function fixture() {
    const dir = mkdtempSync(join(tmpdir(), "pack-app-"));
    const bin = join(dir, "bin");
    const web = join(dir, "web");
    const app = join(dir, "AgentMux Headless.app");
    mkdirSync(bin);
    mkdirSync(web);
    mkdirSync(join(app, "Contents", "MacOS"), { recursive: true });
    for (const p of ["agentmux", "agentmux-srv", "agentmux-mcp", "agentmux-bashwrap", "agentmux-tray"]) writeFileSync(join(bin, p), "x");
    writeFileSync(join(web, "index.html"), "<html>");
    writeFileSync(join(app, "Contents", "Info.plist"), "<plist/>");
    writeFileSync(join(app, "Contents", "MacOS", "agentmux-headless"), "stub");
    return { dir, bin, web, app, out: join(dir, "out") };
}

function pack(f, os, extra) {
    return spawnSync("bash", [script, "--os", os, "--arch", "arm64", "--bin-dir", f.bin, "--web-dir", f.web, "--out", f.out, "--version", "9.9.9", ...extra], { encoding: "utf8" });
}

function unpack(f) {
    const dest = join(f.dir, "unpacked");
    mkdirSync(dest);
    // Relative to the folder it runs in: GNU tar reads "C:\..." as a file on a host named C.
    const tarball = join("out", readdirSync(f.out).find((n) => n.endsWith(".tar.gz")));
    const r = spawnSync("tar", ["-xzf", tarball, "-C", "unpacked"], { cwd: f.dir, encoding: "utf8" });
    expect(r.status, r.stderr).toBe(0);
    return join(dest, readdirSync(dest)[0]);
}

describe("package-server.sh --app-dir", () => {
    it("puts the app beside bin/ for macOS, whole and under its own name", () => {
        const f = fixture();
        const r = pack(f, "macos", ["--app-dir", f.app]);
        expect(r.status, r.stderr).toBe(0);
        const top = unpack(f);
        expect(readFileSync(join(top, "AgentMux Headless.app", "Contents", "MacOS", "agentmux-headless"), "utf8")).toBe("stub");
        expect(existsSync(join(top, "AgentMux Headless.app", "Contents", "Info.plist"))).toBe(true);
        expect(existsSync(join(top, "bin", "agentmux-srv"))).toBe(true);
    });

    it("makes the package it always made when it is given no app", () => {
        const f = fixture();
        expect(pack(f, "macos", []).status).toBe(0);
        expect(existsSync(join(unpack(f), "AgentMux Headless.app"))).toBe(false);
    });

    it("refuses an app for another system, and a folder that is not an app", () => {
        const f = fixture();
        const other = pack(f, "linux", ["--app-dir", f.app]);
        expect(other.status).toBe(1);
        expect(other.stderr).toMatch(/--app-dir is for macOS only/);
        const notApp = pack(f, "macos", ["--app-dir", f.web]);
        expect(notApp.status).toBe(1);
        expect(notApp.stderr).toMatch(/must be the app folder/);
    });
});
