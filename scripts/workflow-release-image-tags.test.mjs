// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The container image's shared tags (`latest`, `developer`, `X.Y`) move only once a release is published: the image
// workflow pushes a release's version tags and no other, and release-core.yml moves the rest after `publish`.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const workflow = (name) => readFileSync(join(ROOT, ".github", "workflows", name), "utf8").replace(/\r\n/g, "\n");

function jobsOf(text) {
    const body = text.slice(text.indexOf("\njobs:\n"));
    const heads = [...body.matchAll(/^ {2}([a-z][a-z0-9-]*):\n/gm)];
    return Object.fromEntries(heads.map((m, i) => [m[1], body.slice(m.index, heads[i + 1]?.index)]));
}

const image = jobsOf(workflow("container-image.yml"));
const core = jobsOf(workflow("release-core.yml"));

describe("a release run's image tags", () => {
    for (const [job, suffix] of [["build-and-push", ""], ["developer-manifest", "-developer"]]) {
        it(`${job} pushes a release under its version tag only`, () => {
            const release = /if \[ -n "\$VERSION" \]; then\n([\s\S]*?)\n\s*else\n/.exec(image[job]);
            expect(release, `${job} has a release branch in its tag list`).not.toBeNull();
            expect(release[1].split("\n").map((l) => l.trim())).toEqual([`echo "\${REGISTRY}/\${IMAGE_NAME}:\${VERSION}${suffix}"`]);
        });
    }

    it("the shared tags move in one job, and only after the release is published", () => {
        const movers = Object.keys(core).filter((id) => core[id].includes("promote-image-tags.mjs --repo"));
        expect(movers).toEqual(["promote-image-tags"]);
        const job = core["promote-image-tags"];
        expect(job).toMatch(/^ {4}needs: \[gate, container-image, publish\]$/m);
        expect(job).toMatch(/^ {4}if: \$\{\{ !cancelled\(\) && needs\.publish\.result == 'success' && /m);
    });

    it("that job can read the repository and write the package, and runs one at a time", () => {
        const job = core["promote-image-tags"];
        const permissions = /^ {4}permissions:\n((?: {6}.*\n)+)/m.exec(job)[1];
        expect(permissions.trim().split("\n").map((l) => l.trim())).toEqual(["contents: read", "packages: write"]);
        expect(job).toMatch(/^ {4}concurrency:\n {6}group: promote-image-tags\n {6}cancel-in-progress: false$/m);
    });

    it("moves them to the digests the image job pushed", () => {
        const job = core["promote-image-tags"];
        expect(job).toContain("DIGEST: ${{ needs.container-image.outputs.digest }}");
        expect(job).toContain("DEVELOPER_DIGEST: ${{ needs.container-image.outputs.developer_digest }}");
    });
});
