#!/usr/bin/env node
// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

// The channel ledger: which version each place a release must reach serves right now (docs/specs/SPEC_ROBUST_CI_AND_RELEASE_2026_12_03.md,
// item 1). Read-only: it asks each channel at its public address and prints one line per channel:
//
//   ok                                   the channel serves this release
//   behind (serves X, release is Y)     it serves an older (or no) version: it may still catch up
//   wrong (what differs)                it serves this version but not what the release holds
//   off (switched off by VARIABLE)      switched off on purpose: not counted
//   unreachable (why)                   it could not be read: not counted as ok
//
//   node scripts/release-channels.mjs --tag v0.60.55 [--repo agentmuxai/agentmux] [--off channel=VARIABLE]... [--advisory channel]... [--only channel]...
//                                     [--wait-minutes 30] [--interval-seconds 60] [--json]
//
// Exit 0 when every channel that is on is ok; 1 after the wait (default: no wait) when one is not. GITHUB_TOKEN, when set, is sent to
// api.github.com only (the unauthenticated limit is 60 requests an hour).
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { gunzipSync } from "node:zlib";
import { pathToFileURL } from "node:url";
import { SSHSIG_FLOOR } from "./release-manifest.mjs";

const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");
const text = (res) => Buffer.from(res.bytes).toString("utf8");
const versionOfTag = (tag) => tag.replace(/^v/, "");

export const SITE = "https://agentmux.ai";
export const PACKAGES = "https://packages.agentmux.ai";
export const AUR_INFO = "https://aur.archlinux.org/rpc/v5/info?arg[]=agentmux-bin";
export const TAP_CASK = "https://raw.githubusercontent.com/agentmuxai/homebrew-tap/main/Casks/agentmux.rb";
/** The files besides the manifest's own that a release holds: the signed envelope and its signatures. */
const signedNames = (v) => [`AgentMux-${v}-manifest.json`, `AgentMux-${v}-envelope.json`, `AgentMux-${v}-envelope.json.sig`, `AgentMux-${v}-envelope.json.sshsig`];

/** Highest of dotted numeric versions (a Debian revision after `-` is ignored), or undefined. */
export function highest(versions) {
    const key = (s) => s.split("-")[0].split(".").map((n) => Number(n) || 0);
    const cmp = (a, b) => {
        const [x, y] = [key(a), key(b)];
        for (let i = 0; i < Math.max(x.length, y.length); i++) if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) - (y[i] ?? 0);
        return 0;
    };
    return [...versions].sort(cmp).pop();
}

/** A repository's package list: gzip, or xz (which Node cannot read itself: the `xz` tool does, and every release runner has it). */
export function decompress(href, bytes) {
    if (href.endsWith(".gz")) return gunzipSync(bytes).toString("utf8");
    if (href.endsWith(".xz")) {
        const out = spawnSync("xz", ["-dc"], { input: bytes, maxBuffer: 1 << 28 });
        if (out.error || out.status !== 0) throw new Error(`could not read the package list with xz (${out.error?.message ?? `exit ${out.status}`})`);
        return out.stdout.toString("utf8");
    }
    throw new Error(`the package list ${href} is neither .gz nor .xz`);
}

const ok = (detail = "") => ({ status: "ok", detail });
const behind = (served, v) => ({ status: "behind", detail: `serves ${served ?? "none"}, release is ${v}` });
const wrong = (detail) => ({ status: "wrong", detail });

/** What a release holds, read once per pass (the first probe to ask starts the read; the others wait for it). */
function readRelease(ctx) {
    ctx.cache.release ??= (async () => {
        const res = await ctx.get(`https://api.github.com/repos/${ctx.repo}/releases/tags/${ctx.tag}`);
        if (res.status === 404) return { missing: true };
        if (res.status !== 200) throw new Error(`the releases API answered ${res.status}`);
        const rel = JSON.parse(text(res));
        if (rel.draft) return { draft: true };
        const assets = new Map(rel.assets.map((a) => [a.name, String(a.digest ?? "").replace(/^sha256:/, "")]));
        const mres = await ctx.get(`https://github.com/${ctx.repo}/releases/download/${ctx.tag}/AgentMux-${ctx.version}-manifest.json`);
        const manifest = mres.status === 200 ? JSON.parse(text(mres)) : undefined;
        return { assets, manifest, manifestSha: manifest ? sha256(mres.bytes) : undefined };
    })();
    return ctx.cache.release;
}

/** The signing files the updater needs and the release lacks: the envelope and its signature, and the SSH form from SSHSIG_FLOOR on. */
function lostSigning(r, version) {
    const needsSsh = highest([version, SSHSIG_FLOOR]) === version;
    return signedNames(version).filter((n) => !n.endsWith("-manifest.json") && (needsSsh || !n.endsWith(".sshsig")) && !r.assets.has(n));
}

/** A release that is not published (none, or a draft): the channels cannot be at it yet. */
const notOut = (r) => Boolean(r.missing || r.draft);

const PROBES = {
    async "github-release"(ctx) {
        const r = await readRelease(ctx);
        if (notOut(r)) return behind(undefined, ctx.version);
        if (!r.manifest) return wrong("the release has no signed manifest");
        const lost = lostSigning(r, ctx.version);
        if (lost.length) return wrong(`the release lacks ${lost.join(", ")}`);
        const names = new Set([...r.manifest.files.map((f) => f.name), ...signedNames(ctx.version)]);
        const extra = [...r.assets.keys()].filter((n) => !names.has(n));
        if (extra.length) return wrong(`files the manifest does not cover: ${extra.join(", ")}`);
        const bad = r.manifest.files.filter((f) => r.assets.get(f.name) !== f.sha256).map((f) => f.name);
        if (bad.length) return wrong(`not the manifest's digest: ${bad.join(", ")}`);
        return ok(`${r.manifest.files.length} files match the manifest`);
    },

    async updater(ctx) {
        // The app reads the latest release, then that release's signed manifest at its download address.
        const res = await ctx.get(`https://github.com/${ctx.repo}/releases/latest`, { redirect: "manual" });
        const served = /\/tag\/(v[^/?#]+)/.exec(res.headers.location ?? "")?.[1];
        if (served !== ctx.tag) return behind(served && versionOfTag(served), ctx.version);
        const r = await readRelease(ctx);
        if (notOut(r)) return behind(undefined, ctx.version);
        if (!r.manifest) return wrong("no manifest at the download address");
        const lost = lostSigning(r, ctx.version);
        if (lost.length) return wrong(`the release lacks ${lost.join(", ")}`);
        if (r.manifestSha !== r.assets.get(`AgentMux-${ctx.version}-manifest.json`)) return wrong("the manifest at the download address is not the release asset");
        return ok();
    },

    async "install-and-downloads"(ctx) {
        const r = await readRelease(ctx);
        const meta = await ctx.get(`${SITE}/release.json`);
        if (meta.status !== 200) throw new Error(`release.json answered ${meta.status}`);
        const site = JSON.parse(text(meta));
        if (site.version !== ctx.version) return behind(site.version, ctx.version);
        if (notOut(r)) return wrong(`the site serves ${ctx.version} but the release is not published`);
        const problems = [];
        const walk = (node) => {
            if (!node || typeof node !== "object") return;
            if (typeof node.url === "string") {
                const name = decodeURIComponent(node.url.split("/").pop());
                if (!node.url.startsWith(`https://github.com/${ctx.repo}/releases/download/${ctx.tag}/`) || !r.assets.has(name)) problems.push(`link to ${node.url}`);
                else if (node.sha256 && node.sha256 !== r.assets.get(name)) problems.push(`digest of ${name}`);
            }
            Object.values(node).forEach(walk);
        };
        walk(site.assets);
        for (const f of ["install.sh", "install.ps1"]) {
            const res = await ctx.get(`${SITE}/${f}`);
            if (res.status !== 200) throw new Error(`${f} answered ${res.status}`);
            if (sha256(res.bytes) !== r.assets.get(`agentmux-${f}`)) problems.push(`${f} is not the release's`);
        }
        return problems.length ? wrong(problems.join("; ")) : ok();
    },

    async "linux-repositories"(ctx) {
        const apt = await ctx.get(`${PACKAGES}/apt/dists/stable/main/binary-amd64/Packages`);
        if (apt.status !== 200) throw new Error(`the apt index answered ${apt.status}`);
        const aptVersions = [...text(apt).matchAll(/^Version: (\S+)$/gm)].map((m) => m[1]);
        if (!aptVersions.some((x) => x === ctx.version || x.startsWith(`${ctx.version}-`))) return behind(highest(aptVersions), ctx.version);
        const repomd = await ctx.get(`${PACKAGES}/rpm/x86_64/repodata/repomd.xml`);
        if (repomd.status !== 200) throw new Error(`the dnf index answered ${repomd.status}`);
        const href = /<location href="([^"]*primary\.xml\.(?:gz|xz))"/.exec(text(repomd))?.[1];
        if (!href) throw new Error("the dnf index names no package list");
        const primary = await ctx.get(`${PACKAGES}/rpm/x86_64/${href}`);
        if (primary.status !== 200) throw new Error(`the dnf package list answered ${primary.status}`);
        const rpmVersions = [...decompress(href, primary.bytes).matchAll(/<version [^>]*ver="([^"]+)"/g)].map((m) => m[1]);
        return rpmVersions.includes(ctx.version) ? ok() : behind(highest(rpmVersions), ctx.version);
    },

    async "container-image"(ctx) {
        const r = await readRelease(ctx);
        if (notOut(r)) return behind(undefined, ctx.version);
        const images = r.manifest?.images ?? [];
        if (!images.length) return ok("the release has no image");
        for (const img of images) {
            const m = /^ghcr\.io\/(.+)$/.exec(img.ref);
            if (!m) throw new Error(`${img.name}: only ghcr.io images can be read`);
            const tag = img.name.endsWith("-developer") ? `${ctx.version}-developer` : ctx.version;
            const tok = await ctx.get(`https://ghcr.io/token?scope=repository:${m[1]}:pull`);
            if (tok.status !== 200) throw new Error(`the registry token answered ${tok.status}`);
            const res = await ctx.get(`https://ghcr.io/v2/${m[1]}/manifests/${tag}`, {
                method: "HEAD",
                headers: { Authorization: `Bearer ${JSON.parse(text(tok)).token}`, Accept: "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json" },
            });
            if (res.status === 404) return behind(undefined, ctx.version);
            if (res.status !== 200) throw new Error(`the registry answered ${res.status} for ${tag}`);
            if (res.headers["docker-content-digest"] !== img.digest) return wrong(`${img.name}:${tag} is not the digest in the manifest`);
        }
        return ok();
    },

    async homebrew(ctx) {
        const res = await ctx.get(TAP_CASK);
        if (res.status !== 200) throw new Error(`the cask answered ${res.status}`);
        const cask = text(res);
        const served = /^\s*version "([^"]+)"/m.exec(cask)?.[1];
        if (served !== ctx.version) return behind(served, ctx.version);
        const r = await readRelease(ctx);
        if (notOut(r)) return wrong(`the cask names ${ctx.version} but the release is not published`);
        if (!r.manifest) return wrong("the release has no signed manifest to check the cask against");
        const dmg = r.manifest.files.find((f) => f.name.endsWith("_arm64.dmg"));
        if (!dmg) return wrong("the manifest has no macOS disk image to check the cask against");
        const digest = /^\s*sha256 "([0-9a-f]{64})"/m.exec(cask)?.[1];
        return digest === dmg.sha256 ? ok() : wrong("the cask's digest is not the manifest's");
    },

    // The Arch User Repository package agentmux-bin (publish-aur.yml). Its version is `<release>-<pkgrel>`. Advisory in the release run:
    // the AUR is a third party's server, and a package that lags is named, not a failed release.
    async aur(ctx) {
        const res = await ctx.get(AUR_INFO);
        if (res.status !== 200) throw new Error(`the AUR answered ${res.status}`);
        const served = JSON.parse(text(res)).results?.[0]?.Version;
        return served?.replace(/-\d+$/, "") === ctx.version ? ok() : behind(served?.replace(/-\d+$/, ""), ctx.version);
    },

    // The website's live demo, which follows a release by itself (docs/specs/SPEC_RELEASE_FOLLOWERS_2026_12_24.md). The site
    // states the version of the demo it serves as `demo.version` in release.json. Always advisory (ADVISORY below).
    async "website-demo"(ctx) {
        const meta = await ctx.get(`${SITE}/release.json`);
        if (meta.status !== 200) throw new Error(`release.json answered ${meta.status}`);
        const demo = JSON.parse(text(meta)).demo;
        const served = demo?.version;
        if (served === ctx.version) return ok();
        // Only adds a note: a release that cannot be read must not hide what the site answered.
        const r = await readRelease(ctx).catch(() => undefined);
        const none = r && !notOut(r) && r.manifest && !r.manifest.files.some((f) => f.name === `agentmux-demo-${ctx.version}.tar.gz`);
        const state = typeof served === "string" ? `serves ${served}` : demo ? "serves a demo built between releases" : "the site states no demo version";
        return { status: "behind", detail: `${state}, release is ${ctx.version}${none ? "; this release carries no demo" : ""}` };
    },

    // The documentation states no version yet (spec item 5): until it does there is nothing to read.
    async documentation() {
        return { status: "off", detail: "no probe until the documentation states its version" };
    },
};

export const CHANNELS = Object.keys(PROBES);

/** Channels that are listed and never stop or redden a release, whoever asks and with whatever flags. */
export const ADVISORY = ["website-demo"];

/** One pass: every channel once. `off` maps a channel to the variable that switched it off. */
export async function checkChannels({ tag, repo = "agentmuxai/agentmux", get, off = {}, advisory = [], only = [] }) {
    const unknown = only.filter((id) => !CHANNELS.includes(id));
    if (unknown.length) throw new Error(`no such channel: ${unknown.join(", ")}`);
    const ctx = { tag, repo, version: versionOfTag(tag), get, cache: {} };
    const results = {};
    await Promise.all(
        CHANNELS.filter((id) => only.length === 0 || only.includes(id)).map(async (id) => {
            if (off[id]) return void (results[id] = { status: "off", detail: `switched off by ${off[id]}` });
            try {
                results[id] = await PROBES[id](ctx);
            } catch (e) {
                results[id] = { status: "unreachable", detail: String(e.message ?? e) };
            }
            if ((ADVISORY.includes(id) || advisory.includes(id)) && results[id].status !== "ok" && results[id].status !== "off") results[id].advisory = true;
        }),
    );
    return results;
}

export const line = (id, r) => `${id}: ${r.status}${r.detail ? ` (${r.detail})` : ""}${r.advisory ? " [advisory: does not stop the release]" : ""}`;
/** What stops a release: a channel that is on and not ok, unless it is advisory (named by `--advisory`, still printed). */
export const failing = (results) => Object.entries(results).filter(([, r]) => r.status !== "ok" && r.status !== "off" && !r.advisory);

/** Passes until nothing is failing or `boundMs` has gone by (a channel gets that long to catch up). */
export async function waitForChannels({ pass, boundMs = 0, intervalMs = 60_000, now = Date.now, sleep = (ms) => new Promise((r) => setTimeout(r, ms)) }) {
    const start = now();
    for (;;) {
        const results = await pass();
        if (failing(results).length === 0 || now() - start + intervalMs > boundMs) return results;
        await sleep(intervalMs);
    }
}

/** A `get` over fetch: `{ status, headers, bytes }`; the token goes to the GitHub API only. */
export function realGet(token = process.env.GITHUB_TOKEN) {
    return async (url, { method = "GET", redirect = "follow", headers = {} } = {}) => {
        const h = { "User-Agent": "agentmux-release-channels", ...headers };
        if (token && new URL(url).host === "api.github.com") h.Authorization = `Bearer ${token}`;
        const res = await fetch(url, { method, redirect, headers: h, signal: AbortSignal.timeout(30_000) });
        return { status: res.status, headers: Object.fromEntries(res.headers), bytes: new Uint8Array(await res.arrayBuffer()) };
    };
}

async function main(argv) {
    const args = (name) => argv.flatMap((a, i) => (a === name ? [argv[i + 1]] : []));
    const tag = args("--tag")[0];
    if (!/^v\d+\.\d+\.\d+/.test(tag ?? "")) throw new Error("--tag vX.Y.Z is required");
    const off = Object.fromEntries(args("--off").map((s) => s.split("=")));
    const get = realGet();
    const results = await waitForChannels({
        pass: () => checkChannels({ tag, repo: args("--repo")[0], get, off, advisory: args("--advisory"), only: args("--only") }),
        boundMs: Number(args("--wait-minutes")[0] ?? 0) * 60_000,
        intervalMs: Number(args("--interval-seconds")[0] ?? 60) * 1000,
    });
    if (argv.includes("--json")) console.log(JSON.stringify(results, null, 2));
    else for (const [id, r] of Object.entries(results)) console.log(line(id, r));
    const bad = failing(results);
    if (bad.length) console.error(`::error::${bad.map(([id]) => id).join(", ")} not at ${tag}`);
    process.exit(bad.length ? 1 : 0);
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) main(process.argv.slice(2)).catch((e) => (console.error(e.message), process.exit(2)));
