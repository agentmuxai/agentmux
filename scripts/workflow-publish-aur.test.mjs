// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

// publish-aur.yml holds the AUR account's private key (task #49177). What it may not do: push before it has checked the signed manifest
// and the sources, run the tag's scripts, push to a host whose key is not the pinned one, or fail a release.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const WORKFLOWS = join(dirname(fileURLToPath(import.meta.url)), "..", ".github", "workflows");
const read = (f) => readFileSync(join(WORKFLOWS, f), "utf8").replace(/\r\n/g, "\n");
const aur = read("publish-aur.yml");
const core = read("release-core.yml");
const at = (text) => aur.indexOf(text);

describe("publish-aur.yml", () => {
    it("is off until AUR_PUBLISH_ENABLED is 'true', and a hand run is from main only", () => {
        expect(aur).toMatch(/if: \$\{\{ vars\.AUR_PUBLISH_ENABLED == 'true' && \(github\.event_name != 'workflow_dispatch' \|\| github\.ref == 'refs\/heads\/main'\) \}\}/);
    });

    it("checks the signed manifest, then the sources, before the key is written or anything is pushed", () => {
        const order = ["release-manifest.mjs verify", "aur-pkgbuild.mjs --tag", "makepkg --verifysource", "printf '%s\\n' \"$AUR_SSH_PRIVATE_KEY\"", "git push origin HEAD:master"].map(at);
        expect(order.every((i) => i > 0)).toBe(true);
        expect([...order].sort((a, b) => a - b)).toEqual(order);
    });

    it("runs main's scripts, never the tag's", () => {
        expect(aur).toMatch(/uses: actions\/checkout@[0-9a-f]{40}[^\n]*\n\s+with:\n\s+ref: main\n/);
    });

    it("the key is in the push step only: not in the workflow's environment, not in the container's step", () => {
        const uses = [...aur.matchAll(/secrets\.AUR_SSH_PRIVATE_KEY/g)];
        expect(uses).toHaveLength(1);
        const container = aur.slice(at("- name: Check the sources"), at("Say whether the AUR already has this release"));
        expect(container).not.toContain("AUR_SSH_PRIVATE_KEY");
        expect(container).not.toContain("GH_TOKEN");
    });

    it("pushes only to a host whose Ed25519 key is the pinned fingerprint, and checks it strictly", () => {
        expect(aur).toMatch(/AUR_HOST_FINGERPRINT: SHA256:[A-Za-z0-9+/]{43}\n/);
        expect(aur).toContain('[ "$got" != "$AUR_HOST_FINGERPRINT" ]');
        expect(aur).toContain("StrictHostKeyChecking=yes");
    });

    it("takes the version as text it checks, and puts no input into a script by interpolation", () => {
        expect(aur).toContain("[[ \"$VERSION\" =~ ^[0-9]+\\.[0-9]+\\.[0-9]+$ ]]");
        for (const [, body] of aur.matchAll(/run: \|\n((?: {10}.*\n|\n)+)/g)) expect(body).not.toMatch(/\$\{\{/);
    });
});

describe("release-core.yml: the AUR follows the release", () => {
    it("calls publish-aur.yml after publish, with the version and the key, and never as a need of publish", () => {
        const job = /\n  publish-aur:\n([\s\S]*?)\n\n/.exec(core)?.[1] ?? "";
        expect(job).toContain("needs: [gate, publish]");
        expect(job).toContain("uses: agentmuxai/agentmux/.github/workflows/publish-aur.yml@main");
        expect(job).toContain("AUR_SSH_PRIVATE_KEY: ${{ secrets.AUR_SSH_PRIVATE_KEY }}");
        expect(/\n  publish:\n[\s\S]*?\n    needs: \[([^\]]*)\]/.exec(core)[1]).not.toContain("publish-aur");
    });

    it("the channel check reads the AUR as an advisory channel, and off when the switch is", () => {
        expect(core).toContain("--advisory aur");
        expect(core).toContain("--off aur=AUR_PUBLISH_ENABLED");
        expect(core).toMatch(/needs: \[gate, publish, publish-linux-repo, publish-aur, follow\]/);
    });
});
