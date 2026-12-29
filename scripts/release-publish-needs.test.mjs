// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A release is published only when every package job succeeded: a published release can't take a file afterwards, so one that
// went out missing a package could not be completed. This fails if `publish` or `sign-release` of release-core.yml stops
// requiring a package job, if the job is not in their `needs`, or if a warning path for an incomplete package comes back.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const source = readFileSync(join(ROOT, ".github/workflows/release-core.yml"), "utf8").replace(/\r\n/g, "\n");

// The jobs that build or package something the release ships. A new one is added here, and the test then requires it.
// build-demo is not one: the demo is for the website, not the app, so it never holds a release back (its own tests below).
const PACKAGE_JOBS = ["build-windows", "build-linux", "build-macos", "build-server-package"];
// The checks that every Windows and macOS program is signed (scripts/workflow-release-signed-checks.test.mjs): a release that is not signed is not published.
const CHECK_JOBS = ["check-signed-windows", "check-signed-macos"];

function jobBlock(name) {
    const start = source.search(new RegExp(`^  ${name}:\n`, "m"));
    expect(start, `job ${name} is in release-core.yml`).toBeGreaterThan(-1);
    const rest = source.slice(start + 1);
    const next = rest.search(/^  [a-z][a-z0-9-]*:\n/m);
    return next === -1 ? rest : rest.slice(0, next);
}

const condition = (block) => {
    const at = block.indexOf("    if: >-");
    expect(at, "the job has a multi-line if").toBeGreaterThan(-1);
    return block.slice(at, block.indexOf("    runs-on:", at));
};

describe("release-core.yml: what a release waits for", () => {
    for (const job of ["publish", "sign-release"]) {
        describe(job, () => {
            const block = jobBlock(job);
            const needs = block.match(/^    needs: \[([^\]]*)\]/m);
            const cond = condition(block);

            it("lists every package job in needs", () => {
                expect(needs, `${job} has a needs list`).not.toBeNull();
                const list = needs[1].split(",").map((n) => n.trim());
                for (const p of PACKAGE_JOBS) expect(list, `${job} needs ${p}`).toContain(p);
            });

            it("checks the result of every package job", () => {
                for (const p of PACKAGE_JOBS) expect(cond, `${job} checks needs.${p}.result`).toContain(`needs.${p}.result`);
            });

            it("waits for the signature checks and requires them to have succeeded", () => {
                const list = needs[1].split(",").map((n) => n.trim());
                for (const c of CHECK_JOBS) {
                    expect(list, `${job} needs ${c}`).toContain(c);
                    expect(cond, `${job} requires needs.${c}.result == 'success'`).toContain(`needs.${c}.result == 'success'`);
                }
            });

            it("requires the Headless server package to have succeeded, not skipped or failed", () => {
                expect(cond).toContain("needs.build-server-package.result == 'success'");
            });
        });
    }

    it("has no warning path for an incomplete package in publish", () => {
        const publish = jobBlock("publish");
        expect(publish).not.toMatch(/incomplete/i);
        expect(publish).not.toContain("PACKAGE_RESULT");
    });
});

describe("release-core.yml: the website never holds a release, or what follows one", () => {
    const needsOf = (block) => block.match(/^    needs: \[([^\]]*)\]/m)?.[1].split(",").map((n) => n.trim()) ?? [];

    // A job that failed, timed out or never got a runner: none of the three may stop the release.
    it.each(["sign-release", "publish"])("%s waits for the demo's build and does not read its result", (job) => {
        const block = jobBlock(job);
        expect(needsOf(block)).toContain("build-demo");
        expect(condition(block)).not.toContain("needs.build-demo");
        // Only a condition with a status function of its own runs after a need that failed.
        expect(condition(block)).toContain("!cancelled()");
    });

    // Every job after a release needs `publish` to have succeeded, so nothing about the website may fail it.
    it("publish asks for no token and sends nothing to the website", () => {
        const publish = jobBlock("publish");
        expect(publish).not.toContain("actions-broker");
        expect(publish).not.toContain("ci-landing-deploy");
        expect(publish).not.toContain("agentmux-landing/dispatches");
        expect(publish).not.toContain("id-token");
    });

    it("asks the website in `follow`, where a refusal or a failure reddens that job only, at its end", () => {
        const follow = jobBlock("follow");
        expect(needsOf(follow)).toEqual(["gate", "publish"]);
        expect(follow).toContain("entry: ci-landing-deploy");
        const step = (name) => follow.slice(follow.indexOf(`- name: ${name}\n`)).split(/\n      - name: /)[0];
        for (const name of ["Ask the actions broker for a token for the website", "Ask the website to deploy"]) {
            expect(follow, name).toContain(`- name: ${name}\n`);
            expect(step(name), name).toMatch(/^        continue-on-error: true$/m);
        }
        expect(step("Ask the website to deploy")).toContain("TARGET: agentmuxai/agentmux-landing");
        expect(follow).toContain("SITE_SENT: ${{ steps.site_send.outcome }}");
        expect(step("The website was asked to deploy")).toContain("::error::Website: the dispatch was not sent");
    });
});

// The pre-publish upgrade rehearsal (docs/specs/SPEC_PRE_PUBLISH_UPGRADE_REHEARSAL_2026_12_19.md): a release is published only after the
// previous release's program has upgraded itself to the very files that are uploaded.
describe("release-core.yml: the upgrade rehearsal before publish", () => {
    const rehearsal = jobBlock("upgrade-rehearsal");
    const publish = jobBlock("publish");
    const needsOf = (block) => block.match(/^    needs: \[([^\]]*)\]/m)?.[1].split(",").map((n) => n.trim()) ?? [];

    it("waits for a successful sign-release, and publish waits for it", () => {
        expect(needsOf(rehearsal)).toEqual(expect.arrayContaining(["gate", "build-macos", "sign-release"]));
        expect(rehearsal).toMatch(/^    if: .*needs\.sign-release\.result == 'success'/m);
        expect(needsOf(publish)).toContain("upgrade-rehearsal");
    });

    it("lets publish through only on its success, or skipped together with sign-release, and no other way", () => {
        expect(condition(publish)).toContain("(needs.upgrade-rehearsal.result == 'success' || (needs.sign-release.result == 'skipped' && needs.upgrade-rehearsal.result == 'skipped'))");
        expect(condition(publish)).not.toMatch(/upgrade-rehearsal\.result\)?\s*\)/);
    });

    it("cannot reach the signing role or anything else: read-only, no environment, no token, no secret, and not a need of sign-release", () => {
        const perms = rehearsal.match(/^    permissions:\n((?:      .*\n)+)/m)?.[1].trim().split("\n").map((l) => l.trim());
        expect(perms).toEqual(["contents: read"]);
        expect(rehearsal).not.toMatch(/^    environment:/m);
        expect(rehearsal).not.toContain("id-token");
        expect(rehearsal).not.toContain("secrets.");
        expect(needsOf(jobBlock("sign-release"))).not.toContain("upgrade-rehearsal");
        expect(rehearsal).toMatch(/^    runs-on: ubuntu-latest$/m);
        expect(rehearsal).toMatch(/^    timeout-minutes: 45$/m);
    });

    it("collects the candidate the way publish does and hands the digests of those files to publish", () => {
        for (const step of ["release-artifacts", "scripts/release-flatten.sh release-artifacts dist-flat", "MACOS_DMG_SHA256: ${{ needs.build-macos.outputs.dmg-sha256 }}", "release-manifest.mjs verify --dir release-manifest", "--files dist-flat", "cp release-manifest/* dist-flat/"]) {
            expect(rehearsal, `the rehearsal does: ${step}`).toContain(step);
            expect(publish, `publish does: ${step}`).toContain(step);
        }
        expect(rehearsal).toContain("node scripts/release-digests.mjs dist-flat");
        expect(rehearsal).toMatch(/^      digests: \$\{\{ steps\.digests\.outputs\.digests \}\}$/m);
    });

    it("has publish compare those digests with the very dist-flat it uploads from, after its own flatten and before it creates the release", () => {
        const at = (s) => publish.indexOf(s);
        const [flatten, check, compare, create] = [at("scripts/release-flatten.sh release-artifacts dist-flat"), at("name: Check the files that are published"), at("name: Check the files are the ones that were rehearsed"), at("name: Create GitHub Release")];
        expect(flatten).toBeGreaterThan(-1);
        expect(check).toBeGreaterThan(flatten);
        expect(compare).toBeGreaterThan(check);
        expect(create).toBeGreaterThan(compare);
        const step = publish.slice(compare, create);
        expect(step).toContain("REHEARSED: ${{ needs.upgrade-rehearsal.outputs.digests }}");
        expect(step).toContain("node scripts/release-digests.mjs dist-flat --expect");
        expect(step).toContain("needs.sign-release.result == 'success'");
        // An empty list is a stop, never a pass.
        expect(step).toMatch(/\[ -n "\$REHEARSED" \] \|\| \{[^}]*exit 1/);
        // Publish makes no second collection for the comparison.
        expect(publish.match(/release-flatten\.sh/g)).toHaveLength(1);
    });

    it("reads the skip switch from the repository's variables only, never from an input of the workflow", () => {
        expect(source).not.toMatch(/^\s*inputs:/m);
        expect(rehearsal).toContain("UPGRADE_REHEARSAL_SKIP: ${{ vars.UPGRADE_REHEARSAL_SKIP }}");
        expect(source.match(/UPGRADE_REHEARSAL_SKIP/g).length).toBeGreaterThan(0);
        expect(publish).not.toContain("UPGRADE_REHEARSAL_SKIP");
    });
});

describe("the Linux rehearsal's case waits fit inside its jobs' time limit", () => {
    const run = readFileSync(join(ROOT, "scripts/headless-upgrade-harness/run.sh"), "utf8").replace(/\r\n/g, "\n");
    const body = run.slice(run.search(/^rehearsal\(\) \{/m), run.search(/^case "\$MODE" in/m));
    const sum = (re) => [...body.matchAll(re)].reduce((n, m) => n + Number(m[1]), 0);

    it("sums, in the worst case, to less than the job limit with room for the checkout and the downloads", () => {
        // The bounded commands and waits of the three cases, the starts of a clean install (120 s each) and the result waits (60 s each).
        const waits = sum(/\bupd (\d+)/g) + sum(/\bwait_version "[^"]+" (\d+)/g);
        const starts = 3 * 120 + 4 * 60;
        const limit = 45 * 60;
        expect(waits + starts).toBeLessThanOrEqual(limit - 5 * 60);
        // Case 3 waits for the helper's grace period (about 5 minutes) and then the rollback, so its limits stay above that.
        expect(Number(body.match(/upd (\d+) --version "\$to" >"\$T\/hang\.log"/)[1])).toBeGreaterThanOrEqual(480);
        expect(Number(body.match(/wait_version "\$from" (\d+) && current_is/)[1])).toBeGreaterThanOrEqual(360);
    });

    it("is run by jobs whose limit is 45 minutes", () => {
        expect(jobBlock("upgrade-rehearsal")).toMatch(/^    timeout-minutes: 45$/m);
        const check = readFileSync(join(ROOT, ".github/workflows/headless-upgrade-check.yml"), "utf8").replace(/\r\n/g, "\n");
        expect(check.slice(check.search(/^  rehearsal:\n/m))).toMatch(/^    timeout-minutes: 45$/m);
    });
});

describe("release-core.yml: the Windows upgrade rehearsal before publish", () => {
    const windows = jobBlock("upgrade-rehearsal-windows");
    const publish = jobBlock("publish");
    const needsOf = (block) => block.match(/^    needs: \[([^\]]*)\]/m)?.[1].split(",").map((n) => n.trim()) ?? [];

    it("waits for a successful sign-release, runs on a hosted Windows runner, and publish waits for it", () => {
        expect(needsOf(windows)).toEqual(expect.arrayContaining(["gate", "sign-release"]));
        expect(windows).toMatch(/^    if: .*needs\.sign-release\.result == 'success'/m);
        expect(windows).toMatch(/^    runs-on: windows-latest$/m);
        expect(windows).toMatch(/^    timeout-minutes: 45$/m);
        // The same case waits as the Linux one (the script's bounded commands and waits sum to about 34 minutes at worst).
        const ps = readFileSync(join(ROOT, "scripts/upgrade-rehearsal/rehearse.ps1"), "utf8");
        const waits = [...ps.matchAll(/Update-Bounded (\d+) /g)].reduce((n, m) => n + Number(m[1]), 0) + Number(ps.match(/\(Wait-Version \$From (\d+)\)/)[1]);
        expect(waits).toBeLessThanOrEqual(1500);
        expect(needsOf(publish)).toContain("upgrade-rehearsal-windows");
        expect(condition(publish)).toContain("(needs.upgrade-rehearsal-windows.result == 'success' || (needs.sign-release.result == 'skipped' && needs.upgrade-rehearsal-windows.result == 'skipped'))");
    });

    it("reads only: no environment, no token, no secret, and not a need of sign-release", () => {
        const perms = windows.match(/^    permissions:\n((?:      .*\n)+)/m)?.[1].trim().split("\n").map((l) => l.trim());
        expect(perms).toEqual(["contents: read"]);
        expect(windows).not.toMatch(/^    environment:/m);
        expect(windows).not.toContain("id-token");
        expect(windows).not.toContain("secrets.");
        expect(needsOf(jobBlock("sign-release"))).not.toContain("upgrade-rehearsal-windows");
    });

    it("takes the Windows package from its own artifact only, and checks it against the signed manifest that publish checks every file against", () => {
        expect(windows).toContain("pattern: server-package-windows-*");
        expect(windows).toContain("release-manifest.mjs verify --dir release-manifest");
        expect(windows).toContain("scripts/upgrade-rehearsal/check-package.mjs release-manifest");
        expect(publish).toContain("release-manifest.mjs verify --dir release-manifest");
        expect(publish).toContain("--files dist-flat");
    });
});

describe("release-core.yml: the macOS upgrade rehearsal before publish", () => {
    const macos = jobBlock("upgrade-rehearsal-macos");
    const publish = jobBlock("publish");
    const needsOf = (block) => block.match(/^    needs: \[([^\]]*)\]/m)?.[1].split(",").map((n) => n.trim()) ?? [];

    it("waits for a successful sign-release, runs on a hosted macOS runner, and publish waits for it", () => {
        expect(needsOf(macos)).toEqual(expect.arrayContaining(["gate", "sign-release"]));
        expect(macos).toMatch(/^    if: .*needs\.sign-release\.result == 'success'/m);
        expect(macos).toMatch(/^    runs-on: macos-latest$/m);
        expect(macos).toMatch(/^    timeout-minutes: 45$/m);
        expect(needsOf(publish)).toContain("upgrade-rehearsal-macos");
        expect(condition(publish)).toContain("(needs.upgrade-rehearsal-macos.result == 'success' || (needs.sign-release.result == 'skipped' && needs.upgrade-rehearsal-macos.result == 'skipped'))");
    });

    it("reads only: no environment, no token, no secret, and not a need of sign-release", () => {
        const perms = macos.match(/^    permissions:\n((?:      .*\n)+)/m)?.[1].trim().split("\n").map((l) => l.trim());
        expect(perms).toEqual(["contents: read"]);
        expect(macos).not.toMatch(/^    environment:/m);
        expect(macos).not.toContain("id-token");
        expect(macos).not.toContain("secrets.");
        expect(needsOf(jobBlock("sign-release"))).not.toContain("upgrade-rehearsal-macos");
    });

    it("takes the macOS package from its own artifact only, and checks it against the signed manifest that publish checks every file against", () => {
        expect(macos).toContain("pattern: server-package-macos-*");
        expect(macos).toContain("release-manifest.mjs verify --dir release-manifest");
        expect(macos).toContain("scripts/upgrade-rehearsal/check-package.mjs release-manifest");
        expect(publish).toContain("release-manifest.mjs verify --dir release-manifest");
        expect(publish).toContain("--files dist-flat");
    });
});

describe("headless-upgrade-check.yml: the pull-request rehearsal never runs under a release's own call", () => {
    const check = readFileSync(join(ROOT, ".github/workflows/headless-upgrade-check.yml"), "utf8").replace(/\r\n/g, "\n");
    const block = check.slice(check.search(/^  rehearsal:\n/m), check.search(/^  rehearsal-windows:\n/m));
    const all = check.slice(check.search(/^  rehearsal:\n/m));

    it("is told apart from the post-publish call by report-only, which a called workflow sees whatever the caller's event", () => {
        expect(block).toMatch(/^    if: \$\{\{ inputs\.report-only != true && !inputs\.release-run-id && \(github\.event_name == 'pull_request' \|\| github\.event_name == 'workflow_dispatch'\) \}\}$/m);
        // The release's call sets it.
        expect(source).toMatch(/headless-upgrade-check\.yml@main\n {4}with:\n {6}to-version: .*\n {6}report-only: true/);
    });

    it("applies to the Windows and macOS jobs too", () => {
        const guard = /^    if: \$\{\{ inputs\.report-only != true && (?:!inputs\.release-run-id && )?\(github\.event_name == 'pull_request' \|\| github\.event_name == 'workflow_dispatch'\) \}\}$/gm;
        expect(all.match(guard)).toHaveLength(3);
    });

    it("runs only the macOS rehearsal when a release run is named", () => {
        const jobs = check.slice(check.search(/^jobs:\n/m)).split(/^(?=  [a-z-]+:\n)/m).slice(1);
        const skipped = jobs.filter((job) => /^    if: .*!inputs\.release-run-id/m.test(job)).map((job) => job.slice(2, job.indexOf(":")));
        expect(skipped).toEqual(["published", "built", "rehearsal", "rehearsal-windows"]);
    });

    // The release's call grants `contents: read`; GitHub refuses the whole release run if a called job asks for more.
    it("asks for no permission the release's call does not grant", () => {
        const asked = [...check.matchAll(/^ +([a-z-]+): (read|write)$/gm)].map((m) => `${m[1]}: ${m[2]}`);
        expect([...new Set(asked)]).toEqual(["contents: read"]);
    });

    it("reads only", () => {
        expect(block).toMatch(/^    permissions:\n {6}contents: read\n/m);
        expect(block).not.toContain("id-token");
        expect(block).not.toContain("secrets.");
    });
});

describe("the landing demo builds leave the Rust crate list out", () => {
    const ci = readFileSync(join(ROOT, ".github/workflows/ci-pr.yml"), "utf8").replace(/\r\n/g, "\n");
    // The step that builds the bundle, up to the command it runs.
    const env = (yaml, command) => yaml.slice(yaml.lastIndexOf("- name:", yaml.indexOf(command)), yaml.indexOf(command));

    it("in the release job and in the pull-request job, neither of which has the toolchain or the crates", () => {
        expect(env(jobBlock("build-demo"), "run: node scripts/package-demo.mjs")).toContain('AGENTMUX_NOTICES_SKIP_RUST: "1"');
        expect(env(ci, "run: node scripts/build-demo.mjs")).toContain('AGENTMUX_NOTICES_SKIP_RUST: "1"');
    });
});

describe("a demo that does not build cannot redden a release", () => {
    it("lets every step up to the upload fail, and says when the release goes out without the demo", () => {
        const steps = jobBlock("build-demo").split(/^      - /m).slice(1);
        // The upload's one retry is left able to fail: workflow-upload-artifact-retry.test.mjs holds that for every artifact a later job needs.
        const canFail = steps.filter((s) => /(^|\n\s*)uses:|(^|\n\s*)run:/.test(s) && !/run: (sleep \d+|echo )/.test(s) && !s.startsWith("name: Retry uploading"));
        expect(canFail.length).toBeGreaterThan(5);
        for (const step of canFail) expect(step, step.split("\n")[0]).toContain("continue-on-error: true");
        expect(jobBlock("build-demo")).toContain("::warning::the landing demo did not build");
    });
});
