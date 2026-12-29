#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Moves the shared tags of the container agent image to a release's images, once the release is published. The release
// build pushes only the version tags (`X.Y.Z`, `X.Y.Z-developer`), so a release that is held, fails or is cancelled
// leaves `:latest` and the others where they were.
//
// A tag is moved by storing the version's own manifest, byte for byte, under it: the same digest, nothing rebuilt.
// It moves only forward: `latest` and `developer` only for the newest published release, `X.Y` and `X.Y-developer`
// only for the newest published release of that line. Running it again changes nothing.
//
// Run by the `promote-image-tags` job of release-core.yml:
//   node scripts/promote-image-tags.mjs --repo OWNER/NAME --image OWNER/PACKAGE --version X.Y.Z --digest sha256:... [--developer-digest sha256:...]
// GITHUB_TOKEN reads the releases and writes the package; GITHUB_ACTOR names who pushes.

import { pathToFileURL } from "node:url";

const REGISTRY = "https://ghcr.io";
const VERSION = /^(\d+)\.(\d+)\.(\d+)$/;
const DIGEST = /^sha256:[0-9a-f]{64}$/;
const MANIFEST_TYPES = [
    "application/vnd.oci.image.index.v1+json",
    "application/vnd.docker.distribution.manifest.list.v2+json",
    "application/vnd.oci.image.manifest.v1+json",
    "application/vnd.docker.distribution.manifest.v2+json",
].join(", ");

const compare = (a, b) => {
    const [x, y] = [VERSION.exec(a), VERSION.exec(b)];
    for (let i = 1; i <= 3; i++) if (Number(x[i]) !== Number(y[i])) return Number(x[i]) - Number(y[i]);
    return 0;
};
const lineOf = (version) => version.slice(0, version.lastIndexOf("."));

/** The shared tags `version` should hold now, given the published versions. */
export function sharedTags(version, published) {
    if (!published.includes(version)) throw new Error(`v${version} is not a published release: no tag is moved`);
    const newest = (list) => list.every((v) => compare(v, version) <= 0);
    const tags = [];
    if (newest(published.filter((v) => lineOf(v) === lineOf(version)))) tags.push(lineOf(version));
    if (newest(published)) tags.push("latest");
    return tags;
}

const developerTag = (tag) => (tag === "latest" ? "developer" : `${tag}-developer`);

async function publishedVersions({ fetch, repo, token }) {
    const versions = [];
    for (let page = 1; ; page++) {
        const res = await fetch(`https://api.github.com/repos/${repo}/releases?per_page=100&page=${page}`, {
            headers: { Accept: "application/vnd.github+json", Authorization: `Bearer ${token}` },
        });
        if (res.status !== 200) throw new Error(`GitHub answered ${res.status} for the list of releases`);
        const releases = await res.json();
        for (const r of releases) {
            const version = r.tag_name?.replace(/^v/, "");
            if (!r.draft && !r.prerelease && VERSION.test(version ?? "")) versions.push(version);
        }
        if (releases.length < 100) return versions;
    }
}

async function registryToken({ fetch, image, actor, token }) {
    const basic = Buffer.from(`${actor}:${token}`).toString("base64");
    const res = await fetch(`${REGISTRY}/token?service=ghcr.io&scope=repository:${image}:pull,push`, {
        headers: { Authorization: `Basic ${basic}` },
    });
    if (res.status !== 200) throw new Error(`the registry token answered ${res.status}`);
    return (await res.json()).token;
}

async function retag({ fetch, image, bearer, digest, tag }) {
    const url = (ref) => `${REGISTRY}/v2/${image}/manifests/${ref}`;
    const auth = { Authorization: `Bearer ${bearer}` };
    const from = await fetch(url(digest), { headers: { ...auth, Accept: MANIFEST_TYPES } });
    if (from.status !== 200) throw new Error(`the registry answered ${from.status} for ${digest}`);
    const put = await fetch(url(tag), {
        method: "PUT",
        headers: { ...auth, "Content-Type": from.headers.get("content-type") },
        body: Buffer.from(await from.arrayBuffer()),
    });
    if (put.status !== 201) throw new Error(`the registry answered ${put.status} when storing :${tag}`);
    const head = await fetch(url(tag), { method: "HEAD", headers: { ...auth, Accept: MANIFEST_TYPES } });
    const served = head.headers.get("docker-content-digest");
    if (served !== digest) throw new Error(`:${tag} serves ${served ?? `HTTP ${head.status}`}, not ${digest}`);
}

/** Moves the tags and returns `[tag, digest]` for each one moved. */
export async function promote({ fetch = globalThis.fetch, repo, image, version, digest, developerDigest = "", actor, token, log = console.log }) {
    if (!VERSION.test(version ?? "")) throw new Error(`not a release version: '${version}'`);
    if (!DIGEST.test(digest ?? "")) throw new Error(`not an image digest: '${digest}'`);
    if (developerDigest && !DIGEST.test(developerDigest)) throw new Error(`not an image digest: '${developerDigest}'`);

    const tags = sharedTags(version, await publishedVersions({ fetch, repo, token }));
    if (!tags.length) {
        log(`::notice::a newer release than v${version} is published: the shared tags stay where they are`);
        return [];
    }
    const moves = tags.map((tag) => [tag, digest]);
    if (developerDigest) moves.push(...tags.map((tag) => [developerTag(tag), developerDigest]));
    else log("::notice::this release has no developer image: its shared tags stay where they are");

    const bearer = await registryToken({ fetch, image, actor, token });
    for (const [tag, to] of moves) {
        await retag({ fetch, image, bearer, digest: to, tag });
        log(`${image}:${tag} -> ${to}`);
    }
    return moves;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
    const args = {};
    for (let i = 2; i < process.argv.length; i += 2) args[process.argv[i].replace(/^--/, "")] = process.argv[i + 1];
    promote({
        repo: args.repo,
        image: args.image,
        version: args.version,
        digest: args.digest,
        developerDigest: args["developer-digest"] ?? "",
        actor: process.env.GITHUB_ACTOR,
        token: process.env.GITHUB_TOKEN,
    }).catch((e) => {
        console.log(`::error::${e.message}`);
        process.exit(1);
    });
}
