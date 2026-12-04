// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { KEY_MARKER, makeKey, makeRelease, packageVersion, publicKeyOf, signatureHolds, thumbprintOf } from "./lib.mjs";
import { fileFor, handler } from "./serve.mjs";

const ORIGIN = "http://127.0.0.1:47391";
const NAME = "agentmux-headless-0.60.58-windows-x64.zip";
const THUMB = "0123456789abcdef0123456789abcdef01234567";
const key = () => makeKey(THUMB);

describe("test release: the key", () => {
    it("is the marker, the 32-byte public key and the certificate's thumbprint, a new key each time", () => {
        const a = key();
        const b = key();
        expect(a.keyFile.subarray(0, KEY_MARKER.length).toString()).toBe(KEY_MARKER);
        expect(a.keyFile.length).toBe(KEY_MARKER.length + 32 + 40);
        expect(publicKeyOf(a.keyFile).equals(a.publicRaw)).toBe(true);
        expect(thumbprintOf(a.keyFile)).toBe(THUMB.toUpperCase());
        expect(() => makeKey("not a thumbprint")).toThrow(/40 hex digits/);
        expect(() => makeKey(undefined)).toThrow(/40 hex digits/);
        expect(a.keyFile.equals(b.keyFile)).toBe(false);
        expect(() => publicKeyOf(Buffer.from("something else"))).toThrow(/not a test key file/);
    });
});

describe("test release: the signed files", () => {
    const key = makeKey(THUMB);
    const made = makeRelease({ version: "0.60.58", packages: [{ name: NAME, bytes: Buffer.from("package") }], privatePem: key.privatePem, origin: ORIGIN });
    const file = (name) => made.files.find((f) => f.name === name).bytes;

    it("signs the envelope, which names the manifest's hash, which lists the package's size and hash", () => {
        const envelope = file("AgentMux-0.60.58-envelope.json");
        const manifest = file("AgentMux-0.60.58-manifest.json");
        expect(signatureHolds(key.keyFile, envelope, file("AgentMux-0.60.58-envelope.json.sig"))).toBe(true);
        expect(JSON.parse(envelope).manifest_sha256).toBe(createHash("sha256").update(manifest).digest("hex"));
        expect(JSON.parse(envelope).tag).toBe("v0.60.58");
        expect(JSON.parse(manifest).files).toEqual([{ name: NAME, size: 7, sha256: createHash("sha256").update("package").digest("hex") }]);
    });

    it("is not signed by another key, and a changed envelope is not what was signed", () => {
        const other = makeKey(THUMB);
        expect(signatureHolds(other.keyFile, file("AgentMux-0.60.58-envelope.json"), file("AgentMux-0.60.58-envelope.json.sig"))).toBe(false);
        const changed = Buffer.from(file("AgentMux-0.60.58-envelope.json").toString().replace("v0.60.58", "v0.60.59"));
        expect(signatureHolds(key.keyFile, changed, file("AgentMux-0.60.58-envelope.json.sig"))).toBe(false);
    });

    it("lists every file in the release JSON with its size and digest, under the origin's test-source path", () => {
        expect(made.release.tag_name).toBe("v0.60.58");
        expect(made.release.assets.map((a) => a.name).sort()).toEqual([NAME, "AgentMux-0.60.58-envelope.json", "AgentMux-0.60.58-envelope.json.sig", "AgentMux-0.60.58-manifest.json"].sort());
        const pkg = made.release.assets.find((a) => a.name === NAME);
        expect(pkg.browser_download_url).toBe(`${ORIGIN}/agentmux-test-release-source/web/releases/download/v0.60.58/${NAME}`);
        expect(pkg.digest).toBe(`sha256:${createHash("sha256").update("package").digest("hex")}`);
    });

    it("refuses a package of another version", () => {
        expect(() => makeRelease({ version: "0.60.59", packages: [{ name: NAME, bytes: Buffer.from("x") }], privatePem: key.privatePem, origin: ORIGIN })).toThrow(/is not a package of 0.60.59/);
        expect(packageVersion(NAME)).toBe("0.60.58");
        expect(packageVersion("agentmux-0.60.58-x64-portable.7z")).toBeNull();
    });
});

describe("test release: the server", () => {
    it("never reads outside the folder", () => {
        const root = mkdtempSync(join(tmpdir(), "trs-"));
        try {
            mkdirSync(join(root, "in"));
            writeFileSync(join(root, "in", "a"), "a");
            writeFileSync(join(root, "..", "trs-outside.txt"), "x");
            expect(fileFor(root, "/in/a")).toBe(join(root, "in", "a"));
            expect(fileFor(root, "/../trs-outside.txt")).toBeNull();
            expect(fileFor(root, "/in/%2e%2e/%2e%2e/trs-outside.txt")).toBeNull();
            expect(fileFor(root, "/in")).toBeNull();
            expect(fileFor(root, "/%zz")).toBeNull();
        } finally {
            rmSync(root, { recursive: true, force: true });
            rmSync(join(tmpdir(), "trs-outside.txt"), { force: true });
        }
    });

    it("answers the latest-release page with a redirect to the release's tag page, and only GET and HEAD", () => {
        const root = mkdtempSync(join(tmpdir(), "trs-"));
        try {
            mkdirSync(join(root, "agentmux-test-release-source", "api", "releases"), { recursive: true });
            writeFileSync(join(root, "agentmux-test-release-source", "api", "releases", "latest"), JSON.stringify({ tag_name: "v0.60.58" }));
            const answer = (method, url) => {
                const out = {};
                const res = { writeHead: (code, headers) => (Object.assign(out, { code, headers }), res), end: () => res };
                handler(root, ORIGIN)({ method, url }, res);
                return out;
            };
            expect(answer("HEAD", "/agentmux-test-release-source/web/releases/latest")).toMatchObject({ code: 302, headers: { location: `${ORIGIN}/agentmux-test-release-source/web/releases/tag/v0.60.58` } });
            expect(answer("POST", "/agentmux-test-release-source/api/releases/latest").code).toBe(405);
            expect(answer("GET", "/agentmux-test-release-source/nothing").code).toBe(404);
        } finally {
            rmSync(root, { recursive: true, force: true });
        }
    });
});
