// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The host-named mode of serve.mjs (the pre-publish upgrade rehearsal): GitHub's three host names, answered from a release's own files.
import { createHash } from "node:crypto";
import { request, createServer } from "node:http";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { hostHandler, releaseJson } from "./serve.mjs";

const TAG = "v0.60.90";
const PKG = "agentmux-headless-0.60.90-linux-x64.tar.gz";
const sha = (b) => createHash("sha256").update(b).digest("hex");

let dir;
let server;
let port;
let flagged = false;

/** One request to the server under `host`'s name. */
function get(host, path, { method = "GET" } = {}) {
    return new Promise((resolve, reject) => {
        const req = request({ host: "127.0.0.1", port, path, method, headers: { host } }, (res) => {
            const chunks = [];
            res.on("data", (c) => chunks.push(c));
            res.on("end", () => resolve({ status: res.statusCode, headers: res.headers, body: Buffer.concat(chunks) }));
        });
        req.on("error", reject);
        req.end();
    });
}

beforeAll(async () => {
    dir = mkdtempSync(join(tmpdir(), "serve-hosts-"));
    writeFileSync(join(dir, PKG), "the package");
    writeFileSync(join(dir, `AgentMux-0.60.90-manifest.json`), '{"format":1}');
    mkdirSync(join(dir, "sub"));
    writeFileSync(join(dir, "sub", "inner"), "not a release file");
    const handler = hostHandler({ dir, tag: TAG, floor: "0.60.0\n", tamper: PKG, tamperActive: () => flagged });
    server = createServer(handler);
    await new Promise((r) => server.listen(0, "127.0.0.1", r));
    port = server.address().port;
});

afterAll(() => {
    server.close();
    rmSync(dir, { recursive: true, force: true });
});

describe("serve.mjs --hosts", () => {
    it("answers releases/latest on api.github.com with the files, their sizes and digests, at GitHub's download address", async () => {
        const res = await get("api.github.com", "/repos/agentmuxai/agentmux/releases/latest");
        expect(res.status).toBe(200);
        const json = JSON.parse(res.body.toString());
        expect(json).toMatchObject({ tag_name: TAG, draft: false, prerelease: false });
        expect(json.body).toContain("<!-- agentmux:min-upgrade-from=0.60.0 -->");
        const pkg = json.assets.find((a) => a.name === PKG);
        expect(pkg).toEqual({
            name: PKG,
            size: "the package".length,
            browser_download_url: `https://github.com/agentmuxai/agentmux/releases/download/${TAG}/${PKG}`,
            digest: `sha256:${sha("the package")}`,
        });
        expect(json.assets.map((a) => a.name)).toEqual([PKG, "AgentMux-0.60.90-manifest.json"].sort());
        expect(json.assets.some((a) => a.name === "inner" || a.name === "sub")).toBe(false);
    });

    it("redirects the latest page to the tag's page and answers the tag's page", async () => {
        const head = await get("github.com", "/agentmuxai/agentmux/releases/latest", { method: "HEAD" });
        expect(head.status).toBe(302);
        expect(head.headers.location).toBe(`https://github.com/agentmuxai/agentmux/releases/tag/${TAG}`);
        expect((await get("github.com", `/agentmuxai/agentmux/releases/tag/${TAG}`)).status).toBe(200);
        expect((await get("github.com", "/agentmuxai/agentmux/releases/tag/v9.9.9")).status).toBe(404);
    });

    it("serves the files as they are, and the tag's floor file on raw.githubusercontent.com", async () => {
        const file = await get("github.com", `/agentmuxai/agentmux/releases/download/${TAG}/${PKG}`);
        expect(file.status).toBe(200);
        expect(file.body.toString()).toBe("the package");
        const floor = await get("raw.githubusercontent.com", `/agentmuxai/agentmux/${TAG}/UPGRADE_FLOOR`);
        expect([floor.status, floor.body.toString()]).toEqual([200, "0.60.0\n"]);
        expect((await get("raw.githubusercontent.com", "/agentmuxai/agentmux/v0.1.0/UPGRADE_FLOOR")).status).toBe(404);
    });

    it("serves nothing else: another host, another repository, a path out of the folder, a folder, another method", async () => {
        const dl = (name) => `/agentmuxai/agentmux/releases/download/${TAG}/${name}`;
        expect((await get("example.com", dl(PKG))).status).toBe(404);
        expect((await get("api.github.com", dl(PKG))).status).toBe(404);
        expect((await get("github.com", "/other/repo/releases/latest")).status).toBe(404);
        expect((await get("github.com", dl("..%2Fpackage.json"))).status).toBe(404);
        expect((await get("github.com", dl("sub%2Finner"))).status).toBe(404);
        expect((await get("github.com", dl("sub"))).status).toBe(404);
        expect((await get("github.com", dl("%E0%A4%A"))).status).toBe(404);
        expect((await get("github.com", dl(PKG), { method: "POST" })).status).toBe(405);
    });

    it("serves the one tampered file with a byte added only while the flag is up, and the release JSON keeps the real digest", async () => {
        const path = `/agentmuxai/agentmux/releases/download/${TAG}/${PKG}`;
        flagged = true;
        const changed = await get("github.com", path);
        expect(changed.body.toString()).toBe("the packagex");
        expect(sha(changed.body)).not.toBe(sha("the package"));
        // The other file is as it is, and the JSON still names the real file.
        expect((await get("github.com", `/agentmuxai/agentmux/releases/download/${TAG}/AgentMux-0.60.90-manifest.json`)).body.toString()).toBe('{"format":1}');
        const json = JSON.parse((await get("api.github.com", "/repos/agentmuxai/agentmux/releases/latest")).body.toString());
        expect(json.assets.find((a) => a.name === PKG).digest).toBe(`sha256:${sha("the package")}`);
        flagged = false;
        expect((await get("github.com", path)).body.toString()).toBe("the package");
    });

    it("never changes a file on disk", async () => {
        const path = `/agentmuxai/agentmux/releases/download/${TAG}/${PKG}`;
        flagged = true;
        await get("github.com", path);
        flagged = false;
        const { readFileSync } = await import("node:fs");
        expect(readFileSync(join(dir, PKG), "utf8")).toBe("the package");
    });

    it("lists a release's files and refuses an empty folder", () => {
        expect(releaseJson({ dir, tag: TAG }).assets).toHaveLength(2);
        const empty = mkdtempSync(join(tmpdir(), "serve-hosts-empty-"));
        try {
            expect(() => releaseJson({ dir: empty, tag: TAG })).toThrow(/no files/);
        } finally {
            rmSync(empty, { recursive: true, force: true });
        }
    });
});
