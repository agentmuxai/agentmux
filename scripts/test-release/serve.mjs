#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// serve.mjs: serve a folder made by make-release.mjs to a test-only build, on this computer's loopback address only.
//
//   node scripts/test-release/serve.mjs --dir <folder> --port 47391
//
// It answers what GitHub does for the update check: the release JSON, the latest-release page's redirect to the release's tag page, and
// the files. Nothing else, and nothing outside the folder.

import { createServer } from "node:http";
import { readFileSync, statSync } from "node:fs";
import { resolve, sep } from "node:path";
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

if (isMain(import.meta.url)) {
    const flag = (name) => process.argv[process.argv.indexOf(name) + 1];
    const [dir, port] = [flag("--dir"), Number(flag("--port"))];
    if (!dir || !Number.isInteger(port)) {
        console.error("serve: --dir <folder> and --port <number> are required");
        process.exit(2);
    }
    const origin = `http://127.0.0.1:${port}`;
    createServer(handler(resolve(dir), origin)).listen(port, "127.0.0.1", () => console.log(`serving ${resolve(dir)} at ${origin}${SOURCE_PATH}/`));
}
