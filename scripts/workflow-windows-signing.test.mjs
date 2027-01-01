// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

// build-windows.yml signs a release's Windows files with the company's Azure Artifact Signing, in a job of its own.
// The rules that keep that safe, as a test: only that job holds the environment and asks Azure for a token; it runs only
// scripts from the workflow's own revision; it checks what it signs before it opens an Azure session; every action in
// it is pinned by commit and none writes a cache; and no identifier of the signing account is written in the file.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const source = readFileSync(join(ROOT, ".github/workflows/build-windows.yml"), "utf8").replace(/\r\n/g, "\n");

/** The text of one job: from its `  name:` line to the next job. */
function jobText(job) {
    const out = [];
    let inJobs = false;
    let inJob = false;
    for (const line of source.split("\n")) {
        if (/^jobs:\s*$/.test(line)) {
            inJobs = true;
            continue;
        }
        if (!inJobs) continue;
        if (/^ {2}[A-Za-z0-9_-]+:\s*$/.test(line)) inJob = line.trim() === `${job}:`;
        if (inJob) out.push(line);
    }
    return out.join("\n");
}

/** The steps of one job: each is the text from its `      - ` line to the next one. */
function stepsOf(job) {
    const steps = [];
    let inSteps = false;
    for (const line of jobText(job).split("\n")) {
        if (/^ {4}steps:\s*$/.test(line)) {
            inSteps = true;
            continue;
        }
        if (!inSteps) continue;
        if (/^ {6}- /.test(line)) steps.push([line]);
        else if (steps.length > 0) steps.at(-1).push(line);
    }
    return steps.map((s) => s.join("\n"));
}

const code = (text) =>
    text
        .split("\n")
        .filter((l) => !/^\s*#/.test(l))
        .join("\n");

const SIGN = code(jobText("sign"));
const indexOfStep = (job, re) => stepsOf(job).findIndex((s) => re.test(s));

describe("build-windows.yml signs in a job of its own", () => {
    it("has the build job and the sign job", () => {
        const names = [...source.matchAll(/^ {2}([A-Za-z0-9_-]+):\s*$/gm)].map((m) => m[1]);
        expect(names.filter((n) => jobText(n).includes("runs-on:"))).toEqual(["build", "sign"]);
    });

    it("gives the sign job the release-signing environment and the Azure token, and nothing else", () => {
        const sign = jobText("sign");
        expect(sign).toMatch(/^ {4}environment: release-signing\s*$/m);
        expect(sign).toMatch(/^ {4}permissions:\n {6}contents: read\n {6}id-token: write(\s|$)/m);
        expect(jobText("build")).not.toMatch(/^ {4}environment:/m);
    });

    it("runs only for a signed run, after the build job", () => {
        const sign = jobText("sign");
        expect(sign).toMatch(/^ {4}needs: build\s*$/m);
        expect(sign).toMatch(/^ {4}if: \$\{\{ needs\.build\.outputs\.signing == 'true' \}\}\s*$/m);
    });

    it("decides a run is signed only for a release tag, or for a dispatch on main that asks for a sign test", () => {
        const mode = stepsOf("build").find((s) => /id: mode/.test(s));
        expect(mode).toMatch(/\[ "\$REF_TYPE" = "tag" \]/);
        expect(mode).toMatch(/\[ "\$EVENT" = "workflow_dispatch" \] && \[ "\$RUN_REF" = "refs\/heads\/main" \] && \[ "\$SIGN_TEST" = "true" \]/);
        // After the gate, which proves the commit is main's.
        expect(indexOfStep("build", /id: mode/)).toBeGreaterThan(indexOfStep("build", /name: The code to be built is main's/));
    });

    it("checks the same again from what the sign job sees itself", () => {
        const check = stepsOf("sign")[0];
        expect(check).toMatch(/name: The run is a release tag, or a sign test on main/);
        expect(check).toMatch(/\[ "\$BUILT_SHA" = "\$RUN_SHA" \]/);
        expect(check).toMatch(/\[ "\$RUN_REF" = "refs\/heads\/main" \]/);
    });

    it("builds no installer in the build job of a signed run, and makes the signed files in the sign job", () => {
        const install = stepsOf("build").find((s) => /name: Build installer/.test(s));
        expect(install).toMatch(/if: steps\.mode\.outputs\.signing != 'true'/);
        const uploads = stepsOf("build").filter((s) => /uses: actions\/upload-artifact/.test(s));
        const named = (name) => uploads.find((s) => s.includes(`name: ${name}\n`));
        expect(named("windows-portable")).toMatch(/if: steps\.mode\.outputs\.signing != 'true'/);
        expect(named("windows-installer")).toMatch(/if: steps\.mode\.outputs\.signing != 'true'/);
        expect(named("windows-portable-unsigned")).toMatch(/if: steps\.mode\.outputs\.signing == 'true'/);
        expect(SIGN).toMatch(/name: windows-portable\n/);
        expect(SIGN).toMatch(/name: windows-installer\n/);
    });
});

describe("the unsigned portable is never named like a package", () => {
    // The release downloads every artifact of the run and its collector stops on a package file in an artifact that does not make
    // it (scripts/release-collect-files.sh; v0.60.55 stopped on the unsigned portable, a .7z). The intermediate carries `.unsigned`.
    it("is uploaded as <name>.7z.unsigned, and the sign job reads it by that name", () => {
        const upload = stepsOf("build").find((s) => /name: windows-portable-unsigned\n/.test(s));
        expect(upload).toMatch(/path: \$\{\{ runner\.temp \}\}\/unsigned\/agentmux-\*-x64-portable\.7z\.unsigned\n/);
        const stage = stepsOf("build").find((s) => /id: portable/.test(s));
        expect(stage).toMatch(/cp "\$\{files\[0\]\}" "\$RUNNER_TEMP\/unsigned\/\$\(basename "\$\{files\[0\]\}"\)\.unsigned"/);
        const check = stepsOf("sign").find((s) => /name: The portable is the one the build job made/.test(s));
        expect(check).toMatch(/sha256sum < "\$WORK\/in\/\$NAME\.unsigned"/);
        const unpack = stepsOf("sign").find((s) => /name: Unpack the portable/.test(s));
        expect(unpack).toMatch(/"\$WORK\/in\/\$PORTABLE_NAME\.unsigned"/);
    });

    it("is the only artifact of a signed run that holds the portable before it is signed, and no .7z is uploaded from the build job of a signed run", () => {
        const uploads = stepsOf("build").filter((s) => /uses: actions\/upload-artifact/.test(s));
        for (const s of uploads.filter((u) => /steps\.mode\.outputs\.signing == 'true'/.test(u))) {
            expect(s, "a signed run's build uploads no package-named file").not.toMatch(/path:.*\.(7z|exe|msix)\s*$/m);
        }
    });
});

describe("the sign job runs nothing from the built commit", () => {
    it("takes its scripts from the revision of this file, read from the identity token (workflow_sha is the caller's)", () => {
        const fetch = stepsOf("sign").find((s) => /name: Fetch the signing scripts from the workflow revision/.test(s));
        expect(fetch).toMatch(/ref: \$\{\{ steps\.identity\.outputs\.sha \}\}/);
        expect(SIGN).not.toMatch(/github\.workflow_sha/);
        const identity = stepsOf("sign").find((s) => /id: identity/.test(s));
        expect(identity).toMatch(/job_workflow_sha/);
        expect(identity).toMatch(/build-windows\.yml@refs\/heads\/main/);
        expect(identity).toMatch(/environment:release-signing/);
        expect(indexOfStep("sign", /id: identity/)).toBeLessThan(indexOfStep("sign", /name: Fetch the signing scripts/));
        expect(fetch).toMatch(/path: \.ci-helper/);
        // The signed revision is retried twice after transient network failures; the built commit is never checked out here.
        const checkouts = stepsOf("sign").filter((s) => /actions\/checkout@/.test(s));
        expect(checkouts).toHaveLength(3);
        for (const checkout of checkouts) {
            expect(checkout).toContain("ref: ${{ steps.identity.outputs.sha }}");
            expect(checkout).toContain("path: .ci-helper");
        }
        expect(SIGN.match(/run: sleep 60/g)).toHaveLength(2);
    });

    it("runs a script only from that checkout", () => {
        const runs = SIGN.split("\n").filter((l) => /(^|\s)(bash|pwsh|&)\s+["']?(\$env:GITHUB_WORKSPACE\\)?\.?[A-Za-z.\\/_-]*(\.sh|\.ps1)/.test(l));
        expect(runs.length).toBeGreaterThan(0);
        for (const line of runs) expect(line, line).toMatch(/\.ci-helper/);
    });

    it("pins every action by commit", () => {
        for (const m of SIGN.matchAll(/uses: ([^\s@]+)@(\S+)/g)) expect(m[2], m[1]).toMatch(/^[0-9a-f]{40}$/);
    });

    it("writes no cache: no cache action, and the signing action's own cache is off", () => {
        expect(SIGN).not.toMatch(/actions\/cache|rust-cache/);
        expect(SIGN.match(/cache-dependencies: false/g)).toHaveLength(2);
    });
});

describe("the sign job checks what it signs before it holds an Azure session", () => {
    const at = (re) => indexOfStep("sign", re);

    it("checks the portable against the digest the build job named, unpacks it, and lists the files, then logs in", () => {
        const digest = at(/name: The portable is the one the build job made/);
        const unpack = at(/name: Unpack the portable/);
        const list = at(/name: List the files to sign/);
        const login = at(/uses: azure\/login@/);
        const sign = at(/name: Sign the binaries/);
        for (const i of [digest, unpack, list, login, sign]) expect(i).toBeGreaterThan(-1);
        expect(digest).toBeLessThan(unpack);
        expect(unpack).toBeLessThan(list);
        expect(list).toBeLessThan(login);
        expect(login).toBeLessThan(sign);
        const check = stepsOf("sign")[digest];
        expect(check).toMatch(/WANT: \$\{\{ needs\.build\.outputs\.portable_sha256 \}\}/);
        expect(check).toMatch(/\[ "\$GOT" = "\$WANT" \]/);
    });

    it("verifies the signatures after signing and before it packs anything", () => {
        const sign = at(/name: Sign the binaries/);
        const verify = at(/name: Every file is signed by us, valid and timestamped/);
        const pack = at(/name: Pack the signed portable/);
        expect(sign).toBeLessThan(verify);
        expect(verify).toBeLessThan(pack);
        const installerSign = at(/name: Sign the installer/);
        const installerVerify = at(/name: The installer is signed by us, valid and timestamped/);
        expect(at(/name: Build the installer from the signed portable/)).toBeLessThan(installerSign);
        expect(installerSign).toBeLessThan(installerVerify);
        const upload = stepsOf("sign").findIndex((s) => /uses: actions\/upload-artifact/.test(s) && /name: windows-portable\n/.test(s));
        expect(upload).toBeGreaterThan(installerVerify);
    });

    it("uses the identity the environment holds, with an RFC 3161 timestamp, and signs the installer with the same profile", () => {
        for (const v of ["AZURE_CLIENT_ID", "AZURE_TENANT_ID", "ARTIFACT_SIGNING_ENDPOINT", "ARTIFACT_SIGNING_ACCOUNT", "ARTIFACT_SIGNING_PROFILE"]) {
            expect(SIGN, v).toMatch(new RegExp(`vars\\.${v}`));
        }
        expect(SIGN.match(/timestamp-rfc3161: http:\/\/timestamp\.acs\.microsoft\.com/g)).toHaveLength(2);
        expect(SIGN).not.toMatch(/azure-client-secret|client-secret|AZURE_CLIENT_SECRET/);
    });
});

describe("what the file does not say", () => {
    it("names no tenant, client, account or profile: those are the environment's variables", () => {
        expect(source).not.toMatch(/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/i);
        // The endpoint's host is the environment's variable too; no account or profile name is written here either (they are
        // read as vars.* and the test above checks that).
        expect(source).not.toMatch(/\.codesigning\.azure\.net/);
        expect(source).not.toMatch(/(signing-account-name|certificate-profile-name): (?!\$\{\{ vars\.)/);
    });
});
