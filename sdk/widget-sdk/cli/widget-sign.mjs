// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Signing AgentMux widget packages (docs/specs/SPEC_WIDGET_SHARING_2026_10_10.md §2)
 * and job templates (docs/specs/SPEC_JOBS_AND_TEMPLATES_2026_10_24.md §5.4):
 * what the `agentmux-widget` command (agentmux-widget.mjs) runs.
 *
 * The content hash is AgentMux's own (SPEC_USER_WIDGETS_AND_WIDGET_API §8.2):
 * each file's SHA-256, then SHA-256 over "path\0hash\n" in path order, with
 * the signature file itself left out. A folder with a template.json is a job
 * template, signed into template.sig under the template prefix, so its
 * signature can't pass as a widget's. Node's own crypto; no dependencies.
 */

import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync, sign, verify } from "node:crypto";
import { existsSync, lstatSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

const SIG_FILE = "widget.sig";
const WIDGET = { manifest: "widget.json", sigFile: SIG_FILE, prefix: "agentmux-widget-sig-v1\0" };
const TEMPLATE = { manifest: "template.json", sigFile: "template.sig", prefix: "agentmux-job-template-sig-v1\0" };
const MAX_BYTES = 50 * 1024 * 1024;
const MAX_FILES = 2000;
// DER prefixes that wrap a raw 32-byte Ed25519 seed / public key.
const PKCS8_PREFIX = Buffer.from("302e020100300506032b657004220420", "hex");
const SPKI_PREFIX = Buffer.from("302a300506032b6570032100", "hex");

/** What `dir` holds: a job template when it has a template.json, otherwise a widget. */
function domainOf(dir) {
    return existsSync(join(dir, TEMPLATE.manifest)) ? TEMPLATE : WIDGET;
}

/** The file `dir`'s signature goes in: template.sig or widget.sig. */
export function sigFileOf(dir) {
    return domainOf(dir).sigFile;
}

/** Files and folders the system adds to a folder (Finder's .DS_Store, ._ files and a zip's __MACOSX folder): not
 *  part of a package, so neither hashed nor signed. The same rule as AgentMux's (`is_system_litter`). */
export function isSystemLitter(name) {
    return name === ".DS_Store" || name.startsWith("._") || name === "__MACOSX";
}

/** relative path → SHA-256 hex of every file in `dir`, as AgentMux hashes it. */
export function hashFiles(dir, sigFile = sigFileOf(dir)) {
    const out = new Map();
    let total = 0;
    const walk = (abs, rel) => {
        for (const name of readdirSync(abs)) {
            if (isSystemLitter(name)) continue;
            const p = join(abs, name);
            const r = rel ? `${rel}/${name}` : name;
            const st = lstatSync(p);
            if (st.isSymbolicLink()) throw new Error(`${r} is a link; a package can't contain links`);
            if (st.isDirectory()) {
                walk(p, r);
                continue;
            }
            if (r === sigFile) continue;
            const bytes = readFileSync(p);
            total += bytes.length;
            if (total > MAX_BYTES) throw new Error("the package is over 50 MB");
            out.set(r, createHash("sha256").update(bytes).digest("hex"));
            if (out.size > MAX_FILES) throw new Error(`the package has over ${MAX_FILES} files`);
        }
    };
    walk(dir, "");
    return out;
}

/** The package's content hash. */
export function packageHash(dir) {
    const files = [...hashFiles(dir)].sort(([a], [b]) => Buffer.compare(Buffer.from(a), Buffer.from(b)));
    const h = createHash("sha256");
    for (const [path, fileHash] of files) h.update(path).update("\0").update(fileHash).update("\n");
    return h.digest("hex");
}

export function signedMessage(id, version, hash, prefix = WIDGET.prefix) {
    return Buffer.from(`${prefix}${id}\0${version}\0${hash}`);
}

/** `K7Q2-MZ4D-PX3A-9TWE`: the first 10 bytes of the key's SHA-256, base32. */
export function fingerprint(publicKeyB64) {
    const digest = createHash("sha256").update(Buffer.from(publicKeyB64, "base64")).digest().subarray(0, 10);
    const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let bits = 0;
    let buf = 0;
    let text = "";
    for (const b of digest) {
        buf = (buf << 8) | b;
        bits += 8;
        while (bits >= 5) {
            bits -= 5;
            text += alphabet[(buf >> bits) & 31];
        }
    }
    if (bits > 0) text += alphabet[(buf << (5 - bits)) & 31];
    return text.match(/.{1,4}/g).join("-");
}

function readManifest(dir) {
    const { manifest } = domainOf(dir);
    const m = JSON.parse(readFileSync(join(dir, manifest), "utf8"));
    if (typeof m.id !== "string" || typeof m.version !== "string") throw new Error(`${manifest} needs an id and a version`);
    return m;
}

/** A key from a 32-byte seed (base64). */
export function keyFromSeed(seedB64) {
    const privateKey = createPrivateKey({ key: Buffer.concat([PKCS8_PREFIX, Buffer.from(seedB64, "base64")]), format: "der", type: "pkcs8" });
    const publicKey = createPublicKey(privateKey).export({ format: "der", type: "spki" }).subarray(SPKI_PREFIX.length).toString("base64");
    return { privateKey, publicKey };
}

/** The signature file's text (widget.sig or template.sig) for the package in `dir`. */
export function signPackage(dir, seedB64) {
    const m = readManifest(dir);
    const { privateKey, publicKey } = keyFromSeed(seedB64);
    const signature = sign(null, signedMessage(m.id, m.version, packageHash(dir), domainOf(dir).prefix), privateKey).toString("base64");
    return JSON.stringify({ sigVersion: 1, algorithm: "ed25519", publicKey, signature }, null, 2) + "\n";
}

/** The fingerprint of the key that signed the package in `dir`; throws if it doesn't verify. */
export function verifyPackage(dir) {
    const m = readManifest(dir);
    const { sigFile, prefix } = domainOf(dir);
    const sig = JSON.parse(readFileSync(join(dir, sigFile), "utf8"));
    if (sig.sigVersion !== 1 || sig.algorithm !== "ed25519") throw new Error(`${sigFile} isn't a version 1 ed25519 signature`);
    const key = createPublicKey({ key: Buffer.concat([SPKI_PREFIX, Buffer.from(sig.publicKey, "base64")]), format: "der", type: "spki" });
    if (!verify(null, signedMessage(m.id, m.version, packageHash(dir), prefix), key, Buffer.from(sig.signature, "base64"))) {
        throw new Error("its signature doesn't match its files: sign it again after the last edit");
    }
    return fingerprint(sig.publicKey);
}

/** A new key: `{ seed, publicKey }`, both base64. */
export function newKey() {
    const { privateKey } = generateKeyPairSync("ed25519");
    const seed = privateKey.export({ format: "der", type: "pkcs8" }).subarray(PKCS8_PREFIX.length).toString("base64");
    return { seed, publicKey: keyFromSeed(seed).publicKey };
}

/** The `id` and `version` in the package's widget.json or template.json. */
export function manifestOf(dir) {
    return readManifest(dir);
}
