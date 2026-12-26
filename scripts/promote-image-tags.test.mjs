// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// scripts/promote-image-tags.mjs against a stand-in for GitHub's release list and the container registry.
import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";
import { promote, sharedTags } from "./promote-image-tags.mjs";

const TYPE = "application/vnd.oci.image.index.v1+json";
const digestOf = (bytes) => `sha256:${createHash("sha256").update(bytes).digest("hex")}`;
const manifest = (name) => Buffer.from(`{\n  "schemaVersion": 2,\n  "name": "${name}"\n}`);
const BASE = digestOf(manifest("base"));
const DEV = digestOf(manifest("developer"));

const reply = (status, { body, headers = {} } = {}) => ({
    status,
    headers: { get: (name) => headers[name.toLowerCase()] ?? null },
    json: async () => body,
    arrayBuffer: async () => body,
});

// A registry holding the two version images, and the list of releases.
function world({ releases, tags = {}, putStatus = 201 }) {
    const store = new Map([
        [BASE, manifest("base")],
        [DEV, manifest("developer")],
    ]);
    const writes = [];
    const fetch = async (url, init = {}) => {
        if (url.startsWith("https://api.github.com/")) {
            const page = Number(new URL(url).searchParams.get("page"));
            return reply(200, { body: releases.slice((page - 1) * 100, page * 100) });
        }
        if (url.startsWith("https://ghcr.io/token")) return reply(200, { body: { token: "t" } });
        const ref = url.split("/manifests/")[1];
        if (init.method === "PUT") {
            writes.push(ref);
            if (putStatus === 201) {
                expect(init.headers["Content-Type"]).toBe(TYPE);
                tags[ref] = digestOf(init.body);
                store.set(tags[ref], init.body);
            }
            return reply(putStatus);
        }
        const bytes = store.get(ref.startsWith("sha256:") ? ref : tags[ref]);
        if (!bytes) return reply(404);
        return reply(200, { body: bytes, headers: { "content-type": TYPE, "docker-content-digest": digestOf(bytes) } });
    };
    return { fetch, tags, writes };
}

const released = (...versions) => versions.map((v) => ({ tag_name: `v${v}`, draft: false, prerelease: false }));
const run = (w, version, extra = {}) =>
    promote({ fetch: w.fetch, repo: "o/r", image: "o/agent-base", version, digest: BASE, developerDigest: DEV, actor: "a", token: "t", log: () => {}, ...extra });

describe("sharedTags", () => {
    it("gives the newest release `latest` and its line's tag", () => {
        expect(sharedTags("0.60.96", ["0.60.95", "0.60.96", "0.59.9"])).toEqual(["0.60", "latest"]);
    });

    it("compares versions as numbers, not as text", () => {
        expect(sharedTags("0.60.100", ["0.60.99", "0.60.100"])).toEqual(["0.60", "latest"]);
        expect(sharedTags("0.60.99", ["0.60.99", "0.60.100"])).toEqual([]);
    });

    it("gives a fix to an older line that line's tag and not `latest`", () => {
        expect(sharedTags("0.59.10", ["0.59.10", "0.60.96"])).toEqual(["0.59"]);
    });

    it("refuses a version that is not published", () => {
        expect(() => sharedTags("0.60.96", ["0.60.95"])).toThrow(/not a published release/);
    });
});

describe("promote", () => {
    it("moves both variants to the version images, keeping their digests", async () => {
        const w = world({ releases: released("0.60.95", "0.60.96") });
        await run(w, "0.60.96");
        expect(w.tags).toEqual({ "0.60": BASE, latest: BASE, "0.60-developer": DEV, developer: DEV });
    });

    it("moves nothing for a held release: its draft is not a published release", async () => {
        const w = world({ releases: [...released("0.60.95"), { tag_name: "v0.60.96", draft: true, prerelease: false }] });
        await expect(run(w, "0.60.96")).rejects.toThrow(/not a published release/);
        expect(w.writes).toEqual([]);
    });

    it("never moves a tag back when an older release is run again", async () => {
        const w = world({ releases: released("0.60.95", "0.60.96"), tags: { latest: "sha256:newer" } });
        expect(await run(w, "0.60.95")).toEqual([]);
        expect(w.writes).toEqual([]);
        expect(w.tags.latest).toBe("sha256:newer");
    });

    it("does not count a draft or a pre-release as newer", async () => {
        const w = world({
            releases: [...released("0.60.96"), { tag_name: "v0.60.97", draft: true, prerelease: false }, { tag_name: "v0.61.0", draft: false, prerelease: true }],
        });
        await run(w, "0.60.96");
        expect(w.tags.latest).toBe(BASE);
    });

    it("reads every page of releases before it calls a version the newest", async () => {
        const older = Array.from({ length: 100 }, (_, i) => `0.50.${i}`);
        const w = world({ releases: released("0.60.95", ...older, "0.60.96") });
        expect(await run(w, "0.60.95")).toEqual([]);
    });

    it("leaves the developer tags alone when the release has no developer image", async () => {
        const w = world({ releases: released("0.60.96") });
        await run(w, "0.60.96", { developerDigest: "" });
        expect(Object.keys(w.tags).sort()).toEqual(["0.60", "latest"]);
    });

    it("gives the same tags when it runs again", async () => {
        const w = world({ releases: released("0.60.96") });
        await run(w, "0.60.96");
        const first = { ...w.tags };
        await run(w, "0.60.96");
        expect(w.tags).toEqual(first);
    });

    it("fails when the registry refuses the write", async () => {
        const w = world({ releases: released("0.60.96"), putStatus: 403 });
        await expect(run(w, "0.60.96")).rejects.toThrow(/403 when storing :0\.60/);
    });

    it("refuses anything that is not a version or a digest", async () => {
        const w = world({ releases: released("0.60.96") });
        await expect(run(w, "0.60.96", { digest: "latest" })).rejects.toThrow(/not an image digest/);
        await expect(run(w, "v0.60.96")).rejects.toThrow(/not a release version/);
        expect(w.writes).toEqual([]);
    });
});
