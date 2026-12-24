// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// build-server-package.yml signs the server package's macOS programs in one job, `sign-macos`, which holds the identity
// token the Apple role accepts. The programs come from the `package` job, which runs the built commit's code, and go on to
// `pack-macos`, which runs the repository's packing script. Like build-macos.yml's signing job (see
// workflow-macos-signing-split.test.mjs), `sign-macos` runs in the `apple-signing` environment, checks what it receives
// against a digest that came by job output before anything reads it, holds nothing until then, and calls its tools by
// absolute path. This reads the jobs and steps by indentation and fails when a change loosens any of that.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const source = readFileSync(join(ROOT, ".github/workflows/build-server-package.yml"), "utf8").replace(/\r\n/g, "\n");

function jobText(job) {
    const out = [];
    let inJob = false;
    let inJobs = false;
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

const names = (job) => stepsOf(job).map((s) => (/- name: (.*)/.exec(s) ?? [])[1] ?? (/- uses: (\S+)/.exec(s) ?? [])[1] ?? "");

describe("build-server-package.yml: the signing job", () => {
    it("is one of two jobs with the identity token and in an environment, the other being the Windows signing", () => {
        expect(source.match(/id-token: write/g)).toHaveLength(2);
        expect(jobText("sign-macos")).toMatch(/id-token: write/);
        expect(jobText("sign-windows")).toMatch(/id-token: write/);
        expect(source.match(/^ {4}environment:/gm)).toHaveLength(2);
        expect(jobText("sign-macos")).toMatch(/^ {4}environment: apple-signing\s*$/m);
        expect(jobText("sign-windows")).toMatch(/^ {4}environment: release-signing\s*$/m);
    });

    it("accepts the apple-signing environment's token, and only main and v* tags", () => {
        const text = code(jobText("sign-macos"));
        expect(text).toMatch(/repo:\$\{GITHUB_REPOSITORY\}:environment:apple-signing/);
        expect(text).toMatch(/refs\/heads\/main\|refs\/tags\/v\*/);
        expect(text).not.toMatch(/ref:refs\/heads\/main"\|/);
    });

    it("checks the programs against the build job's digest before the identity token, the role, the secret and the keychain", () => {
        const n = names("sign-macos");
        const at = (re) => n.findIndex((x) => re.test(x));
        const digest = at(/^The programs are the ones the build job made/);
        expect(digest).toBeGreaterThan(-1);
        for (const later of [at(/^The identity token/), at(/configure-aws-credentials/), at(/^Fetch the Apple signing secrets/), at(/^Import the Developer ID/)]) {
            expect(later).toBeGreaterThan(digest);
        }
        const step = stepsOf("sign-macos")[digest];
        expect(step).toMatch(/WANT: \$\{\{ needs\.package\.outputs\[format\('programs_\{0\}_\{1\}', matrix\.os, matrix\.arch\)\] \}\}/);
        expect(step).toMatch(/\[ "\$\(programs_digest programs\)" = "\$WANT" \]/);
    });

    it("has no repository code: no checkout, no repository script, no package manager", () => {
        const text = code(jobText("sign-macos"));
        expect(text).not.toMatch(/actions\/checkout/);
        expect(text).not.toMatch(/\bbash scripts\/|\bnode scripts\/|\bnpm\b|\bcargo\b/);
    });

    it("calls its tools by absolute path", () => {
        const text = code(jobText("sign-macos"));
        expect(text).not.toMatch(/(^|[\s(;|&`])(security|codesign|xcrun|rm|mv|uuidgen|ditto|shasum|jq|curl|awk|base64|chmod|grep|mkdir|cut|find|wc|tr)\s+[-+\w"'$]/m);
    });

    it("pins every third-party action by commit", () => {
        for (const step of stepsOf("sign-macos")) {
            const uses = /^\s*(?:- )?uses: (\S+)/m.exec(step);
            if (uses) expect(uses[1], uses[1]).toMatch(/@[0-9a-f]{40}$/);
        }
    });
});

describe("build-server-package.yml: the hand-offs are bound", () => {
    it("`package` reports one digest per macOS leg, from the step that names it", () => {
        const text = jobText("package");
        expect(text).toMatch(/programs_macos_arm64: \$\{\{ steps\.programs_digest\.outputs\.programs_macos_arm64 \}\}/);
        expect(text).toMatch(/programs_macos_x64: \$\{\{ steps\.programs_digest\.outputs\.programs_macos_x64 \}\}/);
        const step = stepsOf("package").find((s) => /id: programs_digest/.test(s));
        expect(step).toMatch(/programs_\$\{LEG\}=\$\(programs_digest target\/fast-release\)/);
        // the digest is named before the programs are uploaded
        const n = names("package");
        expect(n.findIndex((x) => /^Name the digest of the unsigned programs/.test(x))).toBeLessThan(
            n.findIndex((x) => /^Keep the unsigned programs/.test(x)),
        );
    });

    it("`sign-macos` hands on no digest of the signed programs (the runner drops an output that may hold a secret), and `pack-macos` binds them to our team's Developer ID before it packs", () => {
        expect(jobText("sign-macos")).not.toMatch(/signed_(arm64|x64)/);
        const n = names("sign-macos");
        expect(n.findIndex((x) => /upload-artifact/.test(x))).toBeGreaterThan(n.findIndex((x) => /^Notarize the programs/.test(x)));
        const pack = names("pack-macos");
        const check = pack.findIndex((x) => /^The programs are signed by our team/.test(x));
        expect(check).toBeGreaterThan(-1);
        expect(check).toBeLessThan(pack.findIndex((x) => /^Pack/.test(x)));
        const step = stepsOf("pack-macos")[check];
        expect(step).toContain("TEAM: ${{ vars.APPLE_TEAM_ID }}");
        expect(step).toMatch(/\[ "\$\(find signed -mindepth 1 \| wc -l \| tr -d ' '\)" = 5 \]/);
        expect(step).toContain("certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] =");
        expect(step).toContain("identifier \"ai.agentmux.srv\" and ");
        expect(step).toMatch(/codesign --verify --strict -R "=\$req" "\$f"/);
        expect(step).toMatch(/\[ -f "\$f" \] && \[ ! -L "\$f" \]/);
    });

    it("hashes each file on stdin, as the repository's hash gate asks", () => {
        for (const line of source.split("\n")) {
            if (/shasum -a 256 /.test(line) && !/^\s*#/.test(line)) expect(line, line).toMatch(/shasum -a 256 (< |\|)|shasum -a 256$/);
        }
    });
});

describe("build-server-package.yml: what a signing run builds", () => {
    it("the plan names the commit of the run for a run that signs, and the checkouts take it from the plan", () => {
        const plan = stepsOf("plan").find((s) => /id: sign/.test(s));
        expect(plan).toMatch(/if \[ "\$allowed" = true \]; then build_target="\$RUN_SHA"; else build_target="\$\{BUILD_REF:-\$RUN_SHA\}"; fi/);
        expect(plan).toMatch(/echo "build_target=\$build_target" >> "\$GITHUB_OUTPUT"/);
        expect(jobText("plan")).toMatch(/build_target: \$\{\{ steps\.sign\.outputs\.build_target \}\}/);
        for (const job of ["package", "pack-macos"]) {
            const checkout = stepsOf(job).find((s) => /actions\/checkout/.test(s));
            expect(checkout, job).toMatch(/ref: \$\{\{ needs\.plan\.outputs\.build_target \}\}/);
        }
        expect(code(source)).not.toMatch(/ref: \$\{\{ inputs\.ref/);
    });
});

describe("build-server-package.yml: a dispatch can ask for signing, on main only, and uploads nothing to a release", () => {
    it("has a boolean `sign` input on the dispatch, off by default", () => {
        expect(source).toMatch(/workflow_dispatch:[\s\S]*?\n {6}sign:\n[\s\S]*?type: boolean\n {8}default: false/);
    });

    it("the plan signs a dispatch only for a run on main building ref main, and a call only for main or a tag at its own commit", () => {
        const plan = stepsOf("plan").find((s) => /id: sign/.test(s));
        // a call from release.yml's own dispatch has the caller's event: the run of this file itself is told by workflow_ref
        expect(plan).toMatch(/WORKFLOW_REF: \$\{\{ github\.workflow_ref \}\}/);
        expect(plan).toMatch(/"\$REPO"\/\.github\/workflows\/build-server-package\.yml@\*\) direct=true/);
        expect(plan).toMatch(/\[ "\$direct" = true \]/);
        expect(code(plan)).not.toMatch(/event_name|EVENT/);
        expect(plan).toMatch(/\[ "\$RUN_REF" = refs\/heads\/main \] && \[ "\$BUILD_REF" = main \]/);
        expect(plan).toMatch(/\[ "\$BUILD_REF" = "\$RUN_SHA" \]/);
    });

    it("each platform signs only when the run may sign and its own switch is on", () => {
        const plan = stepsOf("plan").find((s) => /id: sign/.test(s));
        expect(plan).toMatch(/if \[ "\$allowed" = true \] && \[ "\$WANT_MACOS" = true \]; then sign=true; fi/);
        expect(plan).toMatch(/if \[ "\$allowed" = true \] && \[ "\$WANT_WINDOWS" = true \]; then sign_windows=true; fi/);
        expect(plan).toMatch(/WANT_MACOS: \$\{\{ inputs\.sign \}\}/);
        expect(plan).toMatch(/WANT_WINDOWS: \$\{\{ inputs\.sign-windows \}\}/);
        expect(jobText("plan")).toMatch(/sign_windows: \$\{\{ steps\.sign\.outputs\.sign_windows \}\}/);
    });

    it("has a boolean `sign-windows` input on the call and on the dispatch, off by default", () => {
        expect(source).toMatch(/workflow_call:[\s\S]*?\n {6}sign-windows:\n[\s\S]*?type: boolean\n {8}default: false/);
        expect(source).toMatch(/workflow_dispatch:[\s\S]*?\n {6}sign-windows:\n[\s\S]*?type: boolean\n {8}default: false/);
    });

    it("the signing job refuses a dispatch that is not on main, whatever the plan said", () => {
        const identity = stepsOf("sign-macos").find((s) => /The identity token names build-server-package\.yml on main/.test(s));
        expect(identity).toMatch(/jq -r \.workflow_ref\)" in\n\s+"\$\{GITHUB_REPOSITORY\}"\/\.github\/workflows\/build-server-package\.yml@\*\)\n\s+\[ "\$REF" = refs\/heads\/main \] \|\|/);
        expect(code(identity)).not.toMatch(/\.event_name/);
    });

    it("never uploads to a release", () => {
        expect(code(source)).not.toMatch(/gh release|release upload|release create|softprops\/action-gh-release/);
        expect(code(source)).not.toMatch(/contents: write/);
    });
});

// The step that checks the packed programs runs here with stand-ins for codesign, spctl and sleep: what it does when Apple's
// answer is "notarized", "rejected", or only comes late.
describe("build-server-package.yml: the packed programs must read as notarized", () => {
    const step = stepsOf("pack-macos").find((x) => /Check the signatures of the packed programs/.test(x));
    const script = step
        .split("\n")
        .slice(step.split("\n").findIndex((l) => /^\s+run: \|/.test(l)) + 1)
        .map((l) => l.replace(/^ {10}/, ""))
        .join("\n");

    // `spctl` answers by the file name; `late` answers "rejected" the first `n` times it is asked about a program
    function run(spctlBody) {
        const dir = mkdtempSync(join(tmpdir(), "pack-check-"));
        const bin = join(dir, "stubs");
        mkdirSync(bin);
        const stub = (name, body) => {
            writeFileSync(join(bin, name), `#!/bin/bash\n${body}\n`);
            chmodSync(join(bin, name), 0o755);
        };
        stub("codesign", `case "$1" in -dvv) printf 'Identifier=x\\nAuthority=Developer ID Application: T\\nTeamIdentifier=ABCDE12345\\nCodeDirectory v=20500 flags=0x10000(runtime)\\n' >&2 ;; esac`);
        stub("sleep", "true");
        stub("spctl", spctlBody);
        mkdirSync(join(dir, "unpacked/pkg/bin"), { recursive: true });
        for (const p of ["agentmux", "agentmux-srv", "agentmux-mcp", "agentmux-bashwrap", "agentmux-tray"]) writeFileSync(join(dir, "unpacked/pkg/bin", p), "x");
        const r = spawnSync("bash", ["-c", script], { cwd: dir, env: { ...process.env, PATH: `${bin}:${process.env.PATH}`, COUNT_DIR: dir }, encoding: "utf8" });
        return { status: r.status, out: `${r.stdout}${r.stderr}` };
    }

    it("asks the assessment that works for a bare program, not the one for app bundles", () => {
        expect(code(step)).toMatch(/spctl -a -vvv -t open --context context:primary-signature "\$f"/);
        expect(code(step)).not.toMatch(/-t exec/);
    });

    it("passes when every program reads as a notarized Developer ID program", () => {
        const r = run(`echo "$@ : accepted" ; echo "source=Notarized Developer ID"`);
        expect(r.status, r.out).toBe(0);
    });

    it("fails when a program never reads as notarized (rejected, or Apple not reachable)", () => {
        const r = run(`echo "$*: rejected" >&2; exit 3`);
        expect(r.status, r.out).toBe(1);
        expect(r.out).toMatch(/::error::Gatekeeper did not report agentmux as a notarized Developer ID program after five tries/);
    });

    it("fails when only one of the five is not notarized", () => {
        const r = run(`case "$*" in *agentmux-mcp) echo "rejected" >&2; exit 3 ;; *) echo "source=Notarized Developer ID" ;; esac`);
        expect(r.status, r.out).toBe(1);
        expect(r.out).toMatch(/agentmux-mcp as a notarized/);
    });

    it("waits for a ticket that comes late: the fourth try is enough", () => {
        const r = run(`f="$COUNT_DIR/n"; n=$(cat "$f" 2>/dev/null || echo 0); n=$((n+1)); echo $n > "$f"; if [ $n -lt 4 ]; then echo rejected >&2; exit 3; fi; echo "source=Notarized Developer ID"; rm -f "$f"`);
        expect(r.status, r.out).toBe(0);
    });
});

// The Windows programs of the Headless package: the zip `package` builds is not what ships when the run signs. `sign-windows`
// checks it against a digest, signs its programs with the desktop's certificate (the release-signing environment) and makes the
// zip that is collected and hashed into the signed manifest.
describe("build-server-package.yml: the Windows signing job", () => {
    const job = jobText("sign-windows");
    const n = names("sign-windows");
    const at = (re) => n.findIndex((x) => re.test(x));

    it("runs only for a run that signs, after the build, in the release-signing environment, with the only other identity token", () => {
        expect(job).toMatch(/^ {4}needs: \[plan, package\]$/m);
        expect(job).toContain("needs.plan.outputs.sign_windows == 'true'");
        expect(job).toContain("needs.package.result == 'success'");
        expect(job).toMatch(/^ {4}environment: release-signing\s*$/m);
        expect(job).toMatch(/permissions:\n {6}contents: read\n {6}id-token: write/);
        expect(job).toMatch(/runs-on: windows-latest/);
    });

    it("checks the zip against the build job's digest before the identity token, the scripts, Azure and the signing", () => {
        const digest = at(/^The zip is the one the build job made/);
        expect(digest).toBeGreaterThan(-1);
        for (const later of [at(/^The identity token/), at(/^Fetch the signing scripts/), at(/^Sign in to Azure/), at(/^Sign the programs/)]) {
            expect(later).toBeGreaterThan(digest);
        }
        const step = stepsOf("sign-windows")[digest];
        expect(step).toContain("WANT: ${{ needs.package.outputs.zip_windows_x64 }}");
        expect(step).toContain("NAME: ${{ needs.package.outputs.zip_name_windows_x64 }}");
        expect(step).toMatch(/\[ "\$GOT" = "\$WANT" \]/);
        expect(step).toMatch(/\[ "\$\(find "\$WORK\/in" -type f \| wc -l \| tr -d ' '\)" = 1 \]/);
    });

    it("accepts the release-signing environment's token for this file on main, and only main and v* tags", () => {
        const text = code(stepsOf("sign-windows")[at(/^The identity token/)]);
        expect(text).toContain('WANT="${GITHUB_REPOSITORY}/.github/workflows/build-server-package.yml@refs/heads/main"');
        expect(text).toContain('"repo:${GITHUB_REPOSITORY}:environment:release-signing"');
        expect(text).toMatch(/refs\/heads\/main\|refs\/tags\/v\*\) ;;/);
        expect(text).toMatch(/\[ "\$REF" = refs\/heads\/main \] \|\| \{ echo "::error::a dispatch signs only a run on main/);
        expect(text).not.toMatch(/\.event_name/);
    });

    it("runs only scripts of the workflow's own revision: each retry checkout is of the revision in the token, and nothing of the built ref runs", () => {
        const checkouts = stepsOf("sign-windows").filter((s) => /actions\/checkout/.test(s));
        expect(checkouts).toHaveLength(3);
        for (const checkout of checkouts) {
            expect(checkout).toContain("ref: ${{ steps.identity.outputs.sha }}");
            expect(checkout).toContain("path: .ci-helper");
            expect(checkout).toMatch(/sparse-checkout: \|\n\s+scripts\/windows-signing\.ps1\n\s+scripts\/zip-deterministic\.mjs\n/);
        }
        expect(code(jobText("sign-windows")).match(/run: sleep 60/g)).toHaveLength(2);
        const text = code(job);
        expect(text).not.toMatch(/inputs\.ref|build_target/);
        expect(text).not.toMatch(/\bnpm\b|\bcargo\b|\bbash scripts\/|\bnode scripts\//);
        for (const s of stepsOf("sign-windows")) {
            for (const m of code(s).matchAll(/\bnode "[^"]*"|& "[^"]*"/g)) expect(m[0], m[0]).toContain(".ci-helper");
        }
    });

    it("unpacks the zip as data and lists what to sign before it opens an Azure session", () => {
        expect(at(/^Unpack the zip/)).toBeGreaterThan(at(/^Fetch the signing scripts/));
        expect(at(/^List the files to sign/)).toBeGreaterThan(at(/^Unpack the zip/));
        expect(at(/^Sign in to Azure/)).toBeGreaterThan(at(/^List the files to sign/));
        const list = stepsOf("sign-windows")[at(/^List the files to sign/)];
        expect(list).toMatch(/-Action list .* -Layout headless/);
    });

    it("signs with the desktop's certificate settings, checks the signatures, and checks the zip it uploads", () => {
        const sign = stepsOf("sign-windows")[at(/^Sign the programs/)];
        expect(sign).toContain("Azure/artifact-signing-action@c7ab2a863ab5f9a846ddb8265964877ef296ee82");
        expect(sign).toContain("signing-account-name: ${{ vars.ARTIFACT_SIGNING_ACCOUNT }}");
        expect(sign).toContain("certificate-profile-name: ${{ vars.ARTIFACT_SIGNING_PROFILE }}");
        expect(sign).toContain("timestamp-rfc3161: http://timestamp.acs.microsoft.com");
        const verify = stepsOf("sign-windows")[at(/^Every program is signed by us/)];
        expect(verify).toMatch(/-Action verify .* -Layout headless/);
        const pack = at(/^Pack the signed zip/);
        const audit = at(/^The zip that ships has only signed programs/);
        expect(pack).toBeGreaterThan(at(/^Every program is signed by us/));
        expect(audit).toBeGreaterThan(pack);
        expect(stepsOf("sign-windows")[audit]).toMatch(/-Action audit .* -Layout headless/);
        expect(n.findIndex((x) => /upload-artifact/.test(x))).toBeGreaterThan(audit);
    });

    it("pins every third-party action by commit", () => {
        for (const step of stepsOf("sign-windows")) {
            const uses = /^\s*(?:- )?uses: (\S+)/m.exec(step);
            if (uses) expect(uses[1], uses[1]).toMatch(/@[0-9a-f]{40}$/);
        }
    });

    it("what ships is the signed zip under the package's own artifact name, and a signed run never uploads the unsigned one under it", () => {
        const upload = stepsOf("sign-windows").find((s) => /upload-artifact/.test(s));
        expect(upload).toContain("name: server-package-windows-x64\n");
        expect(upload).toContain("agentmux-headless-*-windows-x64.zip");
        const pkg = stepsOf("package");
        const plain = pkg.find((s) => /upload-artifact/.test(s) && /name: server-package-\$\{\{ matrix\.os \}\}-\$\{\{ matrix\.arch \}\}\n\s+path: dist-server\/agentmux-headless-\*-windows-x64\.zip/.test(s));
        expect(plain).toContain("needs.plan.outputs.sign_windows != 'true'");
        const unsigned = pkg.find((s) => /name: server-package-windows-x64-unsigned/.test(s));
        expect(unsigned).toContain("needs.plan.outputs.sign_windows == 'true'");
        // not a name the release collects: the collector takes *-windows-x64.zip from server-package-windows-* only, and this is .zip.unsigned
        expect(unsigned).toContain("agentmux-headless-*-windows-x64.zip.unsigned");
        const collect = readFileSync(join(ROOT, "scripts/release-collect-files.sh"), "utf8");
        expect(collect).toContain("server-package-windows-* agentmux-headless-*-windows-x64.zip");
        expect(collect).not.toContain(".unsigned");
    });

    it("`package` reports the unsigned zip's digest and name from the step that makes the copy, before it uploads it", () => {
        const text = jobText("package");
        expect(text).toContain("zip_windows_x64: ${{ steps.zip_digest.outputs.zip_windows_x64 }}");
        expect(text).toContain("zip_name_windows_x64: ${{ steps.zip_digest.outputs.zip_name_windows_x64 }}");
        const ps = stepsOf("package");
        expect(ps.findIndex((x) => /id: zip_digest/.test(x))).toBeLessThan(ps.findIndex((x) => /name: server-package-windows-x64-unsigned/.test(x)));
        const step = stepsOf("package").find((s) => /id: zip_digest/.test(s));
        expect(step).toMatch(/sha256sum < "\$\{files\[0\]\}"/);
        expect(step).toContain("if: matrix.os == 'windows' && needs.plan.outputs.sign_windows == 'true'");
    });
});

// The Headless package also carries "AgentMux Headless.app", the stub macOS's Local Network answer is kept for (a launchd
// agent is a new program with every upgrade; the app the agent's file names is not). It is built and signed in the same job as
// the programs, from text in this file, and `pack-macos` binds it to our team before it is packed.
describe("build-server-package.yml: the AgentMux Headless app", () => {
    const sign = names("sign-macos");
    const signAt = (re) => sign.findIndex((x) => re.test(x));

    it("is built and signed after the programs and before the notarization, from text in this file, outside the programs folder", () => {
        const build = signAt(/^Build and sign the AgentMux Headless app/);
        expect(build).toBeGreaterThan(signAt(/^Sign the programs/));
        expect(build).toBeLessThan(signAt(/^Notarize the programs/));
        const step = stepsOf("sign-macos")[build];
        expect(step).toMatch(/\/usr\/bin\/cc -x c - -o "\$app\/Contents\/MacOS\/agentmux-headless"/);
        expect(step).toContain("<key>CFBundleIdentifier</key><string>ai.agentmux.headless</string>");
        expect(step).toContain("<key>NSLocalNetworkUsageDescription</key>");
        expect(step).toMatch(/codesign --force --timestamp --options runtime --sign "\$CERT" --keychain "\$KEYCHAIN_PATH" --identifier ai\.agentmux\.headless "\$app"/);
        expect(step).toContain('app="app/AgentMux Headless.app"');
        expect(step).not.toMatch(/programs\//);
    });

    it("goes to Apple with the programs, is stapled when it is accepted, and is handed on as one tar file after the notarization", () => {
        const notarize = stepsOf("sign-macos")[signAt(/^Notarize the programs/)];
        expect(notarize).toContain('/usr/bin/ditto "app/AgentMux Headless.app" "$zip_dir/payload/AgentMux Headless.app"');
        expect(notarize.indexOf("status: Accepted")).toBeLessThan(notarize.indexOf("stapler staple"));
        expect(notarize).toContain('/usr/bin/xcrun stapler validate "app/AgentMux Headless.app"');
        const keep = signAt(/^Keep the signed app in one file/);
        expect(keep).toBeGreaterThan(signAt(/^Notarize the programs/));
        expect(stepsOf("sign-macos")[keep]).toContain('COPYFILE_DISABLE=1 /usr/bin/tar -C app -cf app-tar/AgentMux-Headless-app.tar "AgentMux Headless.app"');
        expect(jobText("sign-macos")).toContain("name: server-app-signed-${{ matrix.os }}-${{ matrix.arch }}");
    });

    it("is bound to our team and its identifier, and stapled, before it is packed; and the package is packed with it and checked", () => {
        const pack = names("pack-macos");
        const at = (re) => pack.findIndex((x) => re.test(x));
        const check = at(/^The app is signed by our team/);
        expect(check).toBeGreaterThan(at(/^The programs are signed by our team/));
        expect(check).toBeLessThan(at(/^Pack/));
        const step = stepsOf("pack-macos")[check];
        expect(step).toContain("TEAM: ${{ vars.APPLE_TEAM_ID }}");
        expect(step).toContain("req='identifier \"ai.agentmux.headless\" and anchor apple generic and");
        expect(step).toMatch(/codesign --verify --strict --deep -R "=\$req" "app-check\/AgentMux Headless\.app"/);
        expect(step).toContain('xcrun stapler validate "app-check/AgentMux Headless.app"');
        expect(stepsOf("pack-macos")[at(/^Pack/)]).toContain('--app-dir "app-check/AgentMux Headless.app"');
        expect(stepsOf("pack-macos")[at(/^Run the package/)]).toContain('test -x "unpacked/$top/AgentMux Headless.app/Contents/MacOS/agentmux-headless"');
        const packed = stepsOf("pack-macos")[at(/^Check the signature of the packed app/)];
        expect(packed).toContain('grep -q "^Identifier=ai.agentmux.headless$"');
        expect(packed).toContain("spctl -a -t exec -vv");
    });
});

describe("build-server-package.yml: the Headless app's icon and name", () => {
    const job = () => jobText("sign-macos");

    it("writes the AgentMux icon in the signing job (it has no checkout) and the text is assets/macos/agentmux-1024.png byte for byte", () => {
        const found = /base64 --decode > "\$src" <<'ICON'\n([\s\S]*?)\n\s*ICON\n/.exec(job());
        expect(found).not.toBeNull();
        const written = Buffer.from(found[1].replace(/\s+/g, ""), "base64");
        const asset = readFileSync(join(ROOT, "assets/macos/agentmux-1024.png"));
        expect(written.equals(asset)).toBe(true);
        // The job also checks what it wrote against the asset's digest.
        expect(job()).toContain(`= "${createHash("sha256").update(asset).digest("hex")}"`);
    });

    it("builds AgentMux.icns into the app and names it, and the app's version is not the first one", () => {
        const text = code(job());
        expect(text).toMatch(/iconutil -c icns "\$iconset" -o "\$app\/Contents\/Resources\/AgentMux\.icns"/);
        expect(text).toMatch(/<key>CFBundleIconFile<\/key><string>AgentMux<\/string>/);
        expect(text).toMatch(/<key>CFBundleDisplayName<\/key><string>AgentMux Headless<\/string>/);
        expect(text).toMatch(/<key>CFBundleName<\/key><string>AgentMux Headless<\/string>/);
        // The install keeps the stub it has until the shipped one is another version (launchd_app::keep_app): 1 was the first.
        const version = /<key>CFBundleVersion<\/key><string>(\d+)<\/string>/.exec(text);
        expect(version).not.toBeNull();
        expect(Number(version[1])).toBeGreaterThan(1);
    });

    // The service's file runs the app's executable, so the system lists the service under the app's name (launchd_app.rs says
    // why). It must start the server of the install, and no service is pointed at an app older than LAUNCHER_FROM.
    it("builds an executable that starts <install>/current/bin/agentmux with its arguments, in an app at least as new as the Rust side asks", () => {
        const found = /cc -x c - -o "\$app\/Contents\/MacOS\/agentmux-headless" <<'LAUNCHER'\n([\s\S]*?)\n\s*LAUNCHER\n/.exec(job());
        expect(found).not.toBeNull();
        const source = found[1];
        expect(source).toContain('"%s/current/bin/agentmux"');
        expect(source).toContain("argv[0] = target;");
        expect(source).toContain("execv(target, argv);");
        // It stays as the program's parent (what the program asks the system for is recorded for the app its parent belongs
        // to), passes the stop signals on, and ends the way the program ended: a service kept alive after a failure restarts.
        expect(source).toContain("pid_t pid = fork();");
        expect(source).toContain("waitpid(pid, &status, 0)");
        for (const sig of ["SIGTERM", "SIGINT", "SIGHUP"]) expect(source).toContain(sig);
        expect(source).toContain("kill(program, sig)");
        expect(source).toContain("WEXITSTATUS(status)");
        expect(source).toContain("128 + WTERMSIG(status)");
        // Four names up from the executable is the install: <install>/AgentMux Headless.app/Contents/MacOS/agentmux-headless.
        expect(source).toMatch(/up < 4/);
        const rust = readFileSync(join(ROOT, "crates/srv/src/agentmux_cli/launchd_app.rs"), "utf8");
        const from = /pub const LAUNCHER_FROM: u32 = (\d+);/.exec(rust);
        expect(from).not.toBeNull();
        const version = /<key>CFBundleVersion<\/key><string>(\d+)<\/string>/.exec(code(job()));
        expect(Number(version[1])).toBeGreaterThanOrEqual(Number(from[1]));
        expect(rust).toContain('pub const LAUNCHER: &str = "agentmux-headless";');
    });
});
