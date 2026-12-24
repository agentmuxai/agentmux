// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

// The release rehearsal (docs/specs/SPEC_ROBUST_CI_AND_RELEASE_2026_12_03.md item 8): release-flatten.sh, which the release's
// sign-release and publish jobs and the rehearsal all run, and release-rehearse-manifest.sh, the rehearsal's manifest step.
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, "..");
const FLATTEN = join(HERE, "release-flatten.sh");
const REHEARSE = join(HERE, "release-rehearse-manifest.sh");
const dirs = [];
afterEach(() => {
    for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

const sha = (s) => createHash("sha256").update(s).digest("hex");
function tree(files) {
    const root = mkdtempSync(join(tmpdir(), "rehearsal-"));
    dirs.push(root);
    const src = join(root, "release-artifacts");
    mkdirSync(src, { recursive: true });
    for (const f of files) {
        mkdirSync(dirname(join(src, f)), { recursive: true });
        writeFileSync(join(src, f), f);
    }
    return { root, src, out: join(root, "dist-flat") };
}
const flatten = ({ src, out }, env = {}) => {
    const r = spawnSync("bash", [FLATTEN, src, out], { encoding: "utf8", env: { ...process.env, MACOS_DMG_SHA256: "", ...env } });
    return { status: r.status, text: `${r.stdout}${r.stderr}`, files: existsSync(out) ? readdirSync(out).sort() : [] };
};
const have = (cmd) => spawnSync(cmd, ["-V"], { encoding: "utf8" }).error === undefined || spawnSync(cmd, ["version"], { encoding: "utf8" }).error === undefined;
const hasEd25519 = have("openssl") && spawnSync("openssl", ["genpkey", "-algorithm", "ed25519"], { stdio: "ignore" }).status === 0;
const keySkipReason = !have("openssl") ? "needs openssl" : !hasEd25519 ? "needs an openssl with ed25519" : !have("ssh-keygen") ? "needs ssh-keygen" : null;

const PORTABLE = "windows-portable/agentmux-0.1.0-x64-portable.7z";
const DMG = "macos-dmg/AgentMux_0.1.0_arm64.dmg";

describe("release-flatten.sh", () => {
    it("collects the package files and the install scripts, and no .dmg when none was reported", () => {
        const r = flatten(tree([PORTABLE, "linux-deb/agentmux_0.1.0_amd64.deb", "release-manifest/manifest.json"]));
        expect(r.status).toBe(0);
        expect(r.files).toEqual(["agentmux-0.1.0-x64-portable.7z", "agentmux-install.ps1", "agentmux-install.sh", "agentmux_0.1.0_amd64.deb"]);
    });

    it("takes the DMG from macos-dmg when it is the one build-macos.yml reported", () => {
        const t = tree([PORTABLE, DMG]);
        const r = flatten(t, { MACOS_DMG_SHA256: sha(DMG) });
        expect(r.status).toBe(0);
        expect(r.files).toContain("AgentMux_0.1.0_arm64.dmg");
    });

    it("stops on a DMG that is not the one reported, and on a reported DMG that is not there", () => {
        const wrong = flatten(tree([PORTABLE, DMG]), { MACOS_DMG_SHA256: sha("another file") });
        expect(wrong.status).toBe(1);
        expect(wrong.text).toContain("the macOS DMG is not the one build-macos.yml published");
        const missing = flatten(tree([PORTABLE]), { MACOS_DMG_SHA256: sha(DMG) });
        expect(missing.status).toBe(1);
        const unreported = flatten(tree([PORTABLE, DMG]), { MACOS_DMG_SHA256: "" });
        expect(unreported.status).toBe(1);
    });

    it("stops on a .dmg in any other artifact, even when the right one is there", () => {
        const r = flatten(tree([PORTABLE, DMG, "windows-installer/evil.dmg"]), { MACOS_DMG_SHA256: sha(DMG) });
        expect(r.status).toBe(1);
        expect(r.text).toContain("a .dmg came in an artifact other than macos-dmg");
    });

    it("stops on a package file in an artifact that does not make it (the collect script's rule)", () => {
        const r = flatten(tree([PORTABLE, "suite-trace/agentmux-0.1.0-x64-portable.7z"]));
        expect(r.status).toBe(1);
    });

    it("refuses missing arguments", () => {
        const r = spawnSync("bash", [FLATTEN], { encoding: "utf8" });
        expect(r.status).toBe(1);
    });
});

describe("release-rehearse-manifest.sh", () => {
    const rehearse = (files, tag, work) => spawnSync("bash", [REHEARSE, files, tag, work], { encoding: "utf8" });

    it("builds a manifest over the files, signs it with a key made on the spot and verifies what the app checks", (ctx) => {
        if (keySkipReason) ctx.skip(keySkipReason);
        const t = tree([PORTABLE, "linux-deb/agentmux_0.1.0_amd64.deb"]);
        expect(flatten(t).status).toBe(0);
        const work = join(t.root, "work");
        const r = rehearse(t.out, "v0.60.60", work);
        expect(`${r.stdout}${r.stderr}`).toContain("verified v0.60.60");
        expect(r.status).toBe(0);
        const names = readdirSync(join(work, "manifest")).sort();
        expect(names).toEqual(["AgentMux-0.60.60-envelope.json", "AgentMux-0.60.60-envelope.json.sig", "AgentMux-0.60.60-envelope.json.sshsig", "AgentMux-0.60.60-manifest.json"]);
        const manifest = JSON.parse(readFileSync(join(work, "manifest", "AgentMux-0.60.60-manifest.json"), "utf8"));
        expect(manifest.files.map((f) => f.name).sort()).toEqual(readdirSync(t.out).sort());
        // the key is thrown away
        expect(existsSync(join(work, "key.pem"))).toBe(false);
    });

    it("stops on a file the manifest cannot name", (ctx) => {
        if (keySkipReason) ctx.skip(keySkipReason);
        const t = tree([PORTABLE]);
        flatten(t);
        writeFileSync(join(t.out, "bad name with spaces.7z"), "x");
        const r = rehearse(t.out, "v0.60.60", join(t.root, "work"));
        expect(r.status).not.toBe(0);
    });

    it("refuses a tag that is not a release tag, and a folder that is not there", () => {
        const t = tree([PORTABLE]);
        expect(rehearse(t.src, "main", join(t.root, "w")).status).toBe(1);
        expect(rehearse(join(t.root, "nope"), "v0.60.60", join(t.root, "w")).status).toBe(1);
    });
});

describe("release-rehearsal.yml", () => {
    const wf = readFileSync(join(ROOT, ".github/workflows/release-rehearsal.yml"), "utf8").replace(/\r\n/g, "\n");
    const core = readFileSync(join(ROOT, ".github/workflows/release-core.yml"), "utf8").replace(/\r\n/g, "\n");

    it("is a dispatch only, with an owner, from main, with no credential and no way to write or publish", () => {
        expect(wf).toMatch(/^# owner: \S/m);
        expect(wf).toMatch(/on:\n {2}workflow_dispatch:/);
        expect(wf).not.toMatch(/schedule:|pull_request|push:/);
        expect(wf).toMatch(/permissions:\n {2}contents: read\n {2}actions: read\n/);
        expect(wf).not.toMatch(/: write|secrets\.|id-token|environment:|vars\./);
        expect(wf).toContain("if: ${{ github.ref == 'refs/heads/main' }}");
        expect(wf).toMatch(/ref: main\n/);
        expect(wf).not.toMatch(/gh release|upload-artifact|gh api/);
    });

    it("hands the run id to the shell through env, after a shape check, never in script text", () => {
        expect(wf).toMatch(/RUN_ID: \$\{\{ inputs\.run_id \}\}/);
        expect(wf).toContain('[[ "$RUN_ID" =~ ^[0-9]{1,20}$ ]]');
        const runs = [...wf.matchAll(/run: \|\n((?: {10}.*\n|\n)+)/g)].map((m) => m[1]);
        for (const r of runs) expect(r).not.toContain("${{");
    });

    it("reads the DMG's digest only when a macos-dmg artifact is there: its steps run under pipefail, where a find of a missing folder would stop the step", () => {
        const step = wf.slice(wf.indexOf("The release's flatten step"));
        expect(step).toContain("set -euo pipefail");
        expect(step).toMatch(/if \[ -d release-artifacts\/macos-dmg \]; then\n\s+MACOS_DMG_SHA256=/);
        expect(wf).not.toContain("2> /dev/null");
    });

    it("pins its actions by commit", () => {
        const uses = [...wf.matchAll(/uses: (\S+)/g)].map((m) => m[1]);
        expect(uses.length).toBeGreaterThan(0);
        for (const u of uses) expect(u).toMatch(/^actions\/[a-z-]+@[0-9a-f]{40}$/);
    });

    it("runs the very scripts the release runs, so it cannot drift from it", () => {
        expect(wf).toContain("bash scripts/release-flatten.sh release-artifacts dist-flat");
        expect(wf).toContain("scripts/release-rehearse-manifest.sh dist-flat");
        // sign-release, the upgrade rehearsal and publish all flatten with the script, and none has its own copy of the steps
        expect(core.split("bash scripts/release-flatten.sh release-artifacts dist-flat")).toHaveLength(4);
        expect(core).not.toContain("release-collect-files.sh release-artifacts");
    });
});
