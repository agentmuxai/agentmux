#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// serve.mjs: serve a folder made by make-release.mjs to a test-only build, on this computer's loopback address only.
//
//   node scripts/test-release/serve.mjs --dir <folder> --port 47391
//
// It answers what GitHub does for the update check: the release JSON, the latest-release page's redirect to the release's tag page, and
// the files. Nothing else, and nothing outside the folder.
//
// The host-named mode (`--hosts`) is for the pre-publish upgrade rehearsal (docs/specs/SPEC_PRE_PUBLISH_UPGRADE_REHEARSAL_2026_12_19.md):
// it serves a release's own signed files, as they are in `dist-flat/`, under GitHub's real host names over HTTPS, so that the previous
// release's unmodified program (a release build, which reads only GitHub's addresses) finds the candidate as the latest release:
//
//   node scripts/test-release/serve.mjs --hosts --dir <dist-flat> --tag v0.60.90 --floor <UPGRADE_FLOOR> --cert <crt> --key <key> \
//        [--port 443] [--bind 127.0.0.1] [--tamper <file name>] [--tamper-flag <path>]
//
// The caller makes the host names resolve to this server (a hosts entry) and trusts the certificate's CA, in a throwaway environment
// only. The server answers the paths `crates/srv-core/src/backend/update/release_urls.rs` names and nothing else:
//   api.github.com             /repos/agentmuxai/agentmux/releases/latest        the release JSON, built from the files
//   github.com                 /agentmuxai/agentmux/releases/latest              a redirect to the tag's page
//                              /agentmuxai/agentmux/releases/tag/<tag>           the tag's page
//                              /agentmuxai/agentmux/releases/download/<tag>/<f>  a file of the folder
//   raw.githubusercontent.com  /agentmuxai/agentmux/<tag>/UPGRADE_FLOOR          the floor file
// `--tamper <name>` serves that one file with a byte added, while the release JSON keeps the real file's size and digest (the rehearsal's
// refusal case); with `--tamper-flag <path>` it does so only while that file exists. The folder's files are never changed.

import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { createServer as createTlsServer } from "node:https";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { basename, join, resolve, sep } from "node:path";
import { isMain } from "../lib/is-main.mjs";
import { SOURCE_PATH } from "./lib.mjs";

/** The file under `root` that `pathname` names, or null: never a path that leaves `root`. */
export function fileFor(root, pathname) {
    let decoded;
    try {
        decoded = decodeURIComponent(pathname);
    } catch {
        return null;
    }
    const full = resolve(root, "." + decoded);
    if (full !== root && !full.startsWith(root + sep)) return null;
    return statSync(full, { throwIfNoEntry: false })?.isFile() ? full : null;
}

export function handler(root, origin) {
    return (req, res) => {
        const url = new URL(req.url, origin);
        if (req.method !== "GET" && req.method !== "HEAD") return void res.writeHead(405).end();
        if (url.pathname === `${SOURCE_PATH}/web/releases/latest`) {
            const latest = fileFor(root, `${SOURCE_PATH}/api/releases/latest`);
            const tag = latest && JSON.parse(readFileSync(latest, "utf8")).tag_name;
            if (!tag) return void res.writeHead(404).end();
            return void res.writeHead(302, { location: `${origin}${SOURCE_PATH}/web/releases/tag/${tag}` }).end();
        }
        const file = fileFor(root, url.pathname);
        if (!file) return void res.writeHead(404).end();
        const bytes = readFileSync(file);
        res.writeHead(200, { "content-type": file.endsWith("/latest") ? "application/json" : "application/octet-stream", "content-length": bytes.length });
        res.end(req.method === "HEAD" ? undefined : bytes);
    };
}

/** The repository the update check reads, as GitHub names it. */
export const REPO = "agentmuxai/agentmux";
/** The host names the update check reads, and nothing else is answered. */
export const HOSTS = ["api.github.com", "github.com", "raw.githubusercontent.com"];

const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

/**
 * The release JSON the update check reads (`releases/latest`) for the files of `dir` at `tag`: what GitHub answers for a published
 * release, with every file listed by size and `sha256:` digest and addressed under the real download address.
 */
export function releaseJson({ dir, tag, floor, now = new Date() }) {
    const names = readdirSync(dir, { withFileTypes: true }).filter((e) => e.isFile()).map((e) => e.name).sort();
    if (names.length === 0) throw new Error(`no files in ${dir}`);
    const files = names.map((name) => ({ name, bytes: readFileSync(join(dir, name)) }));
    return {
        tag_name: tag,
        html_url: `https://github.com/${REPO}/releases/tag/${tag}`,
        body: floor ? `A release to rehearse the upgrade to.\n\n<!-- agentmux:min-upgrade-from=${floor.trim()} -->` : "A release to rehearse the upgrade to.",
        published_at: now.toISOString(),
        draft: false,
        prerelease: false,
        assets: files.map((f) => ({
            name: f.name,
            size: f.bytes.length,
            browser_download_url: `https://github.com/${REPO}/releases/download/${tag}/${f.name}`,
            digest: `sha256:${sha256(f.bytes)}`,
        })),
    };
}

/**
 * The handler of the host-named mode: GitHub's three hosts, from the files of `dir` (a release's `dist-flat/`) at `tag`. `floor` is the
 * text of the tag's `UPGRADE_FLOOR`. `tamper` names a file served with one byte added (only while `tamperActive()` says so).
 */
export function hostHandler({ dir, tag, floor, tamper, tamperActive = () => true, now }) {
    const root = resolve(dir);
    const json = Buffer.from(JSON.stringify(releaseJson({ dir: root, tag, floor, now }), null, 2));
    const prefix = `/${REPO}`;
    const reply = (res, status, headers, body) => {
        res.writeHead(status, headers);
        res.end(body);
    };
    return (req, res) => {
        if (req.method !== "GET" && req.method !== "HEAD") return void res.writeHead(405).end();
        const host = String(req.headers.host ?? "").split(":")[0].toLowerCase();
        const path = new URL(req.url, "https://localhost").pathname;
        const body = (type, bytes) => reply(res, 200, { "content-type": type, "content-length": bytes.length }, req.method === "HEAD" ? undefined : bytes);
        if (host === "api.github.com" && path === `/repos/${REPO}/releases/latest`) return body("application/json", json);
        if (host === "github.com") {
            if (path === `${prefix}/releases/latest`) return void res.writeHead(302, { location: `https://github.com${prefix}/releases/tag/${tag}` }).end();
            if (path === `${prefix}/releases/tag/${tag}`) return body("text/html", Buffer.from(`<!doctype html><title>AgentMux ${tag}</title>`));
            const download = `${prefix}/releases/download/${tag}/`;
            if (path.startsWith(download)) {
                let name;
                try {
                    name = decodeURIComponent(path.slice(download.length));
                } catch {
                    return void res.writeHead(404).end();
                }
                // A plain name of a file in the folder, never a path.
                if (!name || name !== basename(name) || name === "." || name === "..") return void res.writeHead(404).end();
                const full = join(root, name);
                if (!statSync(full, { throwIfNoEntry: false })?.isFile()) return void res.writeHead(404).end();
                let bytes = readFileSync(full);
                if (tamper && name === tamper && tamperActive()) bytes = Buffer.concat([bytes, Buffer.from("x")]);
                return body("application/octet-stream", bytes);
            }
        }
        if (host === "raw.githubusercontent.com" && floor && path === `${prefix}/${tag}/UPGRADE_FLOOR`) return body("text/plain", Buffer.from(floor));
        return void res.writeHead(404).end();
    };
}

if (isMain(import.meta.url) && process.argv.includes("--hosts")) {
    const flag = (name) => {
        const i = process.argv.indexOf(name);
        return i >= 0 ? process.argv[i + 1] : undefined;
    };
    const [dir, tag, cert, key] = [flag("--dir"), flag("--tag"), flag("--cert"), flag("--key")];
    const port = Number(flag("--port") ?? 443);
    if (!dir || !/^v\d+\.\d+\.\d+$/.test(tag ?? "") || !cert || !key || !Number.isInteger(port)) {
        console.error("serve --hosts: --dir <folder>, --tag vX.Y.Z, --cert <file> and --key <file> are required");
        process.exit(2);
    }
    const floorPath = flag("--floor");
    const flagPath = flag("--tamper-flag");
    const handle = hostHandler({
        dir,
        tag,
        floor: floorPath ? readFileSync(floorPath, "utf8") : undefined,
        tamper: flag("--tamper"),
        tamperActive: () => !flagPath || existsSync(flagPath),
    });
    const bind = flag("--bind") ?? "127.0.0.1";
    createTlsServer({ cert: readFileSync(cert), key: readFileSync(key) }, handle).listen(port, bind, () => console.log(`serving ${resolve(dir)} as ${tag} for ${HOSTS.join(", ")} on ${bind}:${port}`));
} else if (isMain(import.meta.url)) {
    const flag = (name) => process.argv[process.argv.indexOf(name) + 1];
    const [dir, port] = [flag("--dir"), Number(flag("--port"))];
    if (!dir || !Number.isInteger(port)) {
        console.error("serve: --dir <folder> and --port <number> are required");
        process.exit(2);
    }
    const origin = `http://127.0.0.1:${port}`;
    createServer(handler(resolve(dir), origin)).listen(port, "127.0.0.1", () => console.log(`serving ${resolve(dir)} at ${origin}${SOURCE_PATH}/`));
}
