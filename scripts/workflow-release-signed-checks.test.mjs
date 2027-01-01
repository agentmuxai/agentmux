// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A release publishes only programs that are signed by us (the operator's direction, 2026-12-04: the Headless programs too). Two
// jobs of release-core.yml read every program of every Windows and macOS package before the manifest is signed: they hold no
// secret and no identity token, and `sign-release` and `publish` wait for them (scripts/release-publish-needs.test.mjs). This
// reads those jobs, runs the macOS script with stand-ins for the Apple tools, and (where PowerShell is installed) runs the
// Windows audit on folders whose programs are not signed.
import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const core = readFileSync(join(ROOT, ".github/workflows/release-core.yml"), "utf8").replace(/\r\n/g, "\n");

function job(name) {
    const start = core.indexOf(`\n  ${name}:\n`);
    expect(start, `job ${name}`).toBeGreaterThan(-1);
    const rest = core.slice(start + 1);
    const next = rest.slice(1).search(/\n {2}(#|[a-z][a-z0-9-]*:)/);
    return next === -1 ? rest : rest.slice(0, next + 1);
}

describe("release-core.yml: the Headless Windows programs are signed by the release", () => {
    it("asks the server package to sign the Windows programs, with no switch", () => {
        const call = job("build-server-package");
        expect(call).toMatch(/\n {6}sign-windows: true\n/);
    });
});

describe("release-core.yml: the jobs that check every program is signed", () => {
    for (const name of ["check-signed-windows", "check-signed-macos"]) {
        describe(name, () => {
            const text = job(name);

            it("holds nothing: a read-only token, no environment, no secret, no identity token", () => {
                expect(text).toMatch(/permissions:\n {6}contents: read\n/);
                expect(text).not.toMatch(/id-token:|environment:|secrets\./);
                expect(text).not.toMatch(/(contents|packages|actions|issues|pull-requests): write/);
            });

            it("runs after the builds it checks, whatever else was cancelled, and takes the scripts from the released commit", () => {
                expect(text).toMatch(/needs: \[gate, build-(windows|macos), build-server-package\]/);
                expect(text).toContain("needs.build-server-package.result == 'success'");
                expect(text).toMatch(/!cancelled\(\)/);
                expect(text).toMatch(/ref: \$\{\{ github\.sha \}\}/);
            });

            it("takes the packages from the artifacts the builds made, by name", () => {
                const names = [...text.matchAll(/^ {10}name: (\S+)$/gm)].map((m) => m[1]);
                expect(names).toContain(name === "check-signed-windows" ? "server-package-windows-x64" : "server-package-macos-arm64");
            });
        });
    }

    it("the Windows check reads the Headless zip, the installer and the portable with the audit, and never runs them", () => {
        const text = job("check-signed-windows");
        expect(text).toContain("name: windows-installer");
        expect(text).toContain("name: windows-portable");
        expect(text).toMatch(/-Action audit/);
        // a package that is missing, or twice there, stops the check instead of passing it
        expect(text).toContain("expected one Headless .zip");
        expect(text).toContain("expected one installer");
        expect(text).toContain("expected one portable");
    });

    it("the macOS check binds the DMG to the digest the build job gave, and the team to the repository's variable", () => {
        const text = job("check-signed-macos");
        expect(text).toContain("WANT_DMG_SHA256: ${{ needs.build-macos.outputs.dmg-sha256 }}");
        expect(text).toContain("EXPECTED_TEAM_ID: ${{ vars.APPLE_TEAM_ID }}");
        expect(text).toContain('[ "$(shasum -a 256 < "${dmgs[0]}" | cut -d\' \' -f1)" = "$WANT_DMG_SHA256" ]');
        expect(text).toContain("bash scripts/release-check-signed-macos.sh");
    });
});

// ── scripts/release-check-signed-macos.sh with stand-ins for codesign, spctl, xcrun, hdiutil and sleep ──────────────────────
const script = join(ROOT, "scripts/release-check-signed-macos.sh");

function stubs(dir, { codesign, spctl }) {
    const bin = join(dir, "stubs");
    mkdirSync(bin, { recursive: true });
    const stub = (n, body) => {
        writeFileSync(join(bin, n), `#!/bin/bash\n${body}\n`);
        chmodSync(join(bin, n), 0o755);
    };
    stub("codesign", codesign);
    stub("spctl", spctl);
    stub("sleep", "true");
    stub("xcrun", "true");
    stub("hdiutil", 'case "$1" in attach) mp=""; while [ $# -gt 0 ]; do [ "$1" = -mountpoint ] && mp="$2"; shift; done; mkdir -p "$mp/AgentMux.app" ;; esac');
    return bin;
}

// `$2` is the program's path: the server carries the fixed identifier, the others any
const signedAs = (srvId) => `case "$1" in -dvv|-dv) case "$2" in *agentmux-srv) id=${srvId} ;; *) id=agentmux ;; esac; printf 'Identifier=%s\\nAuthority=Developer ID Application: T\\nTeamIdentifier=ABCDE12345\\nCodeDirectory v=20500 flags=0x10000(runtime)\\n' "$id" >&2 ;; esac`;
const SIGNED = signedAs("ai.agentmux.srv");
const NOTARIZED = `echo "source=Notarized Developer ID"`;

function tarballOf(dir, programs) {
    const pkg = join(dir, "src", "agentmux-headless-9.9.9-macos-arm64");
    mkdirSync(join(pkg, "bin"), { recursive: true });
    for (const p of programs) writeFileSync(join(pkg, "bin", p), "x");
    const out = join(dir, "agentmux-headless-9.9.9-macos-arm64.tar.gz");
    const r = spawnSync("tar", ["-czf", out, "-C", join(dir, "src"), "agentmux-headless-9.9.9-macos-arm64"], { encoding: "utf8" });
    if (r.status !== 0) throw new Error(`tar: ${r.stderr}`);
    return out;
}

function run({ codesign = SIGNED, spctl = NOTARIZED, programs = ["agentmux", "agentmux-srv", "agentmux-mcp", "agentmux-bashwrap", "agentmux-tray"], team = "ABCDE12345", extra = [] } = {}) {
    const dir = mkdtempSync(join(tmpdir(), "check-signed-"));
    const bin = stubs(dir, { codesign, spctl });
    const tarball = tarballOf(dir, programs);
    const r = spawnSync("bash", [script, "--headless", tarball, ...extra], {
        cwd: dir,
        env: { ...process.env, PATH: `${bin}:${process.env.PATH}`, EXPECTED_TEAM_ID: team, TMPDIR: dir },
        encoding: "utf8",
        timeout: 20000,
    });
    return { status: r.status, out: `${r.stdout}${r.stderr}` };
}

const haveBash = process.platform !== "win32";

describe.skipIf(!haveBash)("scripts/release-check-signed-macos.sh", () => {
    it("passes when every program is signed by our team with the hardened runtime and notarized", () => {
        const r = run();
        expect(r.status, r.out).toBe(0);
        expect(r.out).toContain("signed by team ABCDE12345 and notarized");
    });

    // More than a pipe holds, with every line the checks look for first: a check that pipes this into `grep -q` is ended
    // by SIGPIPE before it has written it all, and read a signed program as unsigned (2026-12-22, by chance, with less).
    it("passes on a long answer whose matches are on its first lines", () => {
        const long = `${SIGNED}\ncase "$1" in -dvv|-dv) head -c 300000 /dev/zero | tr '\\0' x | fold -w 100 >&2 ;; esac`;
        const r = run({ codesign: long });
        expect(r.status, r.out.slice(0, 2000)).toBe(0);
    });

    it("fails, naming the program, when one has no Developer ID signature (the ad-hoc signature of an unsigned build)", () => {
        const r = run({ codesign: `case "$1" in -dvv|-dv) case "$2" in *agentmux-mcp) printf 'Signature=adhoc\\nTeamIdentifier=not set\\n' >&2 ;; *) printf 'Authority=Developer ID Application: T\\nTeamIdentifier=ABCDE12345\\nflags=0x10000(runtime)\\n' >&2 ;; esac ;; esac` });
        expect(r.status, r.out).toBe(1);
        expect(r.out).toMatch(/::error::.*agentmux-mcp is not signed with a Developer ID certificate/);
    });

    it("fails when the server's identifier is a per-build one: the Local Network grant would be lost on every upgrade", () => {
        const r = run({ codesign: signedAs("agentmux_srv-0c48d57e4cd097a1") });
        expect(r.status, r.out).toBe(1);
        expect(r.out).toMatch(/agentmux-srv does not carry the fixed identifier ai\.agentmux\.srv \(it has 'agentmux_srv-0c48d57e4cd097a1'\)/);
    });

    it("fails when a program is signed by another team", () => {
        const r = run({ team: "ZZZZZ99999" });
        expect(r.status, r.out).toBe(1);
        expect(r.out).toMatch(/is not signed by our team/);
    });

    it("fails when a program has no hardened runtime", () => {
        const r = run({ codesign: `case "$1" in -dvv|-dv) printf 'Authority=Developer ID Application: T\\nTeamIdentifier=ABCDE12345\\nflags=0x0(none)\\n' >&2 ;; esac` });
        expect(r.status, r.out).toBe(1);
        expect(r.out).toMatch(/not signed with the hardened runtime/);
    });

    it("fails when Gatekeeper does not read a program as notarized", () => {
        const r = run({ spctl: `echo "rejected" >&2; exit 3` });
        expect(r.status, r.out).toBe(1);
        expect(r.out).toMatch(/not a notarized Developer ID program to Gatekeeper after five tries/);
    });

    it("fails when the package has fewer than the five programs", () => {
        const r = run({ programs: ["agentmux", "agentmux-srv"] });
        expect(r.status, r.out).toBe(1);
        expect(r.out).toMatch(/has 2 programs in bin\/, not the five/);
    });

    it("needs a team id and something to check", () => {
        const dir = mkdtempSync(join(tmpdir(), "check-signed-"));
        const noTeam = spawnSync("bash", [script, "--headless", "x.tar.gz"], { cwd: dir, env: { ...process.env, EXPECTED_TEAM_ID: "" }, encoding: "utf8" });
        expect(noTeam.status).toBe(1);
        const nothing = spawnSync("bash", [script], { cwd: dir, env: { ...process.env, EXPECTED_TEAM_ID: "ABCDE12345" }, encoding: "utf8" });
        expect(nothing.status).toBe(2);
    });

    it("checks a DMG: its team, its ticket, its app and the app's notarization", () => {
        const okRun = run({ extra: ["--dmg", "AgentMux_9.9.9_arm64.dmg"] });
        expect(okRun.status, okRun.out).toBe(0);
        const bad = run({
            extra: ["--dmg", "AgentMux_9.9.9_arm64.dmg"],
            codesign: `case "$1" in -dvv) printf 'Authority=Developer ID Application: T\\nTeamIdentifier=ABCDE12345\\nflags=0x10000(runtime)\\n' >&2 ;; -dv) printf 'TeamIdentifier=OTHER00000\\n' >&2 ;; esac`,
        });
        expect(bad.status, bad.out).toBe(1);
        expect(bad.out).toMatch(/AgentMux_9\.9\.9_arm64\.dmg is not signed by our team/);
    });
});

// ── scripts/windows-signing.ps1 -Action audit, where PowerShell is installed ────────────────────────────────────────────────
const pwsh = spawnSync("pwsh", ["-NoProfile", "-Command", "$PSVersionTable.PSVersion.Major"], { encoding: "utf8" });
// Get-AuthenticodeSignature exists on Windows only: a Linux runner with pwsh cannot read a signature.
const havePwsh = pwsh.status === 0 && process.platform === "win32";

describe.skipIf(!havePwsh)("scripts/windows-signing.ps1: the audit and the Headless layout", () => {
    const ps1 = join(ROOT, "scripts/windows-signing.ps1");
    const audit = (dir, extra = []) => spawnSync("pwsh", ["-NoProfile", "-File", ps1, "-Action", "audit", "-Dir", dir, ...extra], { encoding: "utf8", timeout: 60000 });

    it("fails, naming each program, on a folder of programs that are not signed by us", () => {
        const dir = mkdtempSync(join(tmpdir(), "audit-"));
        mkdirSync(join(dir, "bin"));
        for (const p of ["agentmux", "agentmuxw"]) writeFileSync(join(dir, "bin", `${p}.exe`), "MZ not a program");
        const r = audit(dir, ["-Layout", "headless"]);
        expect(r.status).not.toBe(0);
        const out = `${r.stdout}${r.stderr}`;
        expect(out).toContain("::error::bin\\agentmux.exe");
        expect(out).toContain("::error::bin\\agentmuxw.exe");
    });

    it("fails on a folder with no program in it, and on one signed by someone else", () => {
        const empty = mkdtempSync(join(tmpdir(), "audit-"));
        expect(audit(empty).status).not.toBe(0);
        if (process.platform === "win32" && existsSync("C:/Windows/System32/notepad.exe")) {
            const other = mkdtempSync(join(tmpdir(), "audit-"));
            copyFileSync("C:/Windows/System32/notepad.exe", join(other, "notepad.exe"));
            const r = audit(other);
            expect(r.status).not.toBe(0);
            expect(`${r.stdout}${r.stderr}`).toMatch(/signed by 'CN=Microsoft Windows.*not 'AgentMux Corp'/);
        }
    });

    it("the Headless layout names the five programs a package cannot do without", () => {
        const src = readFileSync(ps1, "utf8");
        expect(src).toContain('@("agentmux", "agentmux-srv", "agentmux-mcp", "agentmux-bashwrap", "agentmux-tray")');
        expect(src).toContain('[ValidateSet("portable", "headless")][string]$Layout = "portable"');
    });
});

// The macOS job's own step, run as the runner runs it, with the check script replaced by one that prints what it was given: a
// package that is there must reach the script (a miscount of the arguments once stopped every release before any check ran).
describe.skipIf(process.platform === "win32")("release-core.yml: the macOS check step hands the package to the script", () => {
    const text = job("check-signed-macos");
    const at = text.indexOf("- name: Every macOS program is signed by our team and notarized");
    const body = text.slice(text.indexOf("run: |", at)).split("\n").slice(1).map((l) => l.replace(/^ {10}/, "")).join("\n");

    function runStep(files) {
        const dir = mkdtempSync(join(tmpdir(), "mac-step-"));
        mkdirSync(join(dir, "check/headless"), { recursive: true });
        mkdirSync(join(dir, "scripts"));
        writeFileSync(join(dir, "scripts/release-check-signed-macos.sh"), 'echo "ARGS: $*"\n');
        for (const f of files) writeFileSync(join(dir, "check/headless", f), "x");
        const r = spawnSync("bash", ["-c", body], { cwd: dir, env: { ...process.env, HAS_DMG: "false" }, encoding: "utf8" });
        return { status: r.status, out: `${r.stdout}${r.stderr}` };
    }

    it("passes the one package it finds", () => {
        const r = runStep(["agentmux-headless-9.9.9-macos-arm64.tar.gz"]);
        expect(r.status, r.out).toBe(0);
        expect(r.out).toContain("ARGS: --headless check/headless/agentmux-headless-9.9.9-macos-arm64.tar.gz");
    });

    it("stops when there is no package, or two", () => {
        expect(runStep([]).status).toBe(1);
        expect(runStep(["agentmux-headless-9.9.9-macos-arm64.tar.gz", "agentmux-headless-9.9.8-macos-arm64.tar.gz"]).status).toBe(1);
    });
});
