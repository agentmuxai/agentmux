// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The pieces of a local signed release for a test-only build (the `test-release-source` feature, which release builds refuse): a
// test key made for the run, and a release folder signed by it as the release pipeline signs one. Nothing here is for a real release.

import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync, sign, verify } from "node:crypto";
import { readFileSync, statSync } from "node:fs";
import { basename } from "node:path";

/** What the key file a test-only build is compiled with starts with (crates/common/src/test_release_source.rs). */
export const KEY_MARKER = "AGENTMUX-TEST-RELEASE-KEY:";
/** The folder of the origin a test-only build reads from. */
export const SOURCE_PATH = "/agentmux-test-release-source";

/**
 * A new key pair for one run: the file the build is given (the marker, the 32-byte public key and the 40 hex digits of the thumbprint of
 * the run's own signing certificate) and the private key as PEM.
 */
export function makeKey(thumbprint) {
    if (!/^[0-9A-Fa-f]{40}$/.test(thumbprint ?? "")) throw new Error("the certificate's thumbprint is 40 hex digits");
    const { publicKey, privateKey } = generateKeyPairSync("ed25519");
    const raw = publicKey.export({ format: "der", type: "spki" }).subarray(-32);
    const keyFile = Buffer.concat([Buffer.from(KEY_MARKER), raw, Buffer.from(thumbprint.toUpperCase())]);
    return { keyFile, privatePem: privateKey.export({ format: "pem", type: "pkcs8" }), publicRaw: raw };
}

const THUMBPRINT_LEN = 40;

function checked(keyFile) {
    const marker = Buffer.from(KEY_MARKER);
    if (keyFile.length !== marker.length + 32 + THUMBPRINT_LEN || !keyFile.subarray(0, marker.length).equals(marker)) throw new Error("not a test key file");
    return marker.length;
}

/** The public key inside a key file. */
export function publicKeyOf(keyFile) {
    const at = checked(keyFile);
    return keyFile.subarray(at, at + 32);
}

/** The certificate thumbprint inside a key file. */
export function thumbprintOf(keyFile) {
    return keyFile.subarray(checked(keyFile) + 32).toString();
}

const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

/** `agentmux-headless-<version>-<os>-<arch>.<zip|tar.gz>` into its version, or null. */
export function packageVersion(name) {
    return /^agentmux-headless-(\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?)-(?:linux|macos|windows)-(?:x64|arm64)\.(?:zip|tar\.gz)$/.exec(name)?.[1] ?? null;
}

/**
 * The files of one release as the pipeline signs it, for packages (`{name, bytes}`) that all carry `version`: the packages, and the
 * envelope, its signature and the manifest, signed with `privatePem`. Also the release JSON the check reads, with the packages listed
 * by size and `sha256:` digest and addressed under `origin`.
 */
export function makeRelease({ version, packages, privatePem, origin, now = new Date() }) {
    const tag = `v${version}`;
    for (const p of packages) if (packageVersion(p.name) !== version) throw new Error(`${p.name} is not a package of ${version}`);
    const manifest = Buffer.from(JSON.stringify({ format: 1, version, tag, files: packages.map((p) => ({ name: p.name, size: p.bytes.length, sha256: sha256(p.bytes) })) }, null, 2) + "\n");
    const envelope = Buffer.from(JSON.stringify({ format: 1, tag, manifest_sha256: sha256(manifest), created_at: now.toISOString() }, null, 2) + "\n");
    const signature = Buffer.from(`k1 ${sign(null, envelope, createPrivateKey(privatePem)).toString("base64")}\n`);
    const names = { envelope: `AgentMux-${version}-envelope.json`, signatures: `AgentMux-${version}-envelope.json.sig`, manifest: `AgentMux-${version}-manifest.json` };
    const download = `${origin}${SOURCE_PATH}/web/releases/download/${tag}/`;
    const files = [...packages, { name: names.envelope, bytes: envelope }, { name: names.signatures, bytes: signature }, { name: names.manifest, bytes: manifest }];
    const release = {
        tag_name: tag,
        html_url: `${origin}${SOURCE_PATH}/web/releases/tag/${tag}`,
        body: "A local test release.",
        published_at: now.toISOString(),
        draft: false,
        prerelease: false,
        assets: files.map((f) => ({ name: f.name, size: f.bytes.length, browser_download_url: `${download}${f.name}`, digest: `sha256:${sha256(f.bytes)}` })),
    };
    return { tag, files, release, floorFile: "0.60.0\n" };
}

/** Whether `signatureFile` is a valid signature of `envelope` by the key file's public key: what a test-only build checks first. */
export function signatureHolds(keyFile, envelope, signatureFile) {
    const [id, b64] = signatureFile.toString().trim().split(/\s+/);
    if (id !== "k1") return false;
    const spkiPrefix = Buffer.from("302a300506032b6570032100", "hex");
    const key = createPublicKey({ key: Buffer.concat([spkiPrefix, publicKeyOf(keyFile)]), format: "der", type: "spki" });
    return verify(null, envelope, key, Buffer.from(b64, "base64"));
}

/** A package file read from disk, as `makeRelease` takes it. */
export function readPackage(path) {
    if (!statSync(path).isFile()) throw new Error(`${path} is not a file`);
    return { name: basename(path), bytes: readFileSync(path) };
}
