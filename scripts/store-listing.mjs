// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Sets the Microsoft Store listing's images, and its description text (<dir>/<language>.json), from files in this repository, on the draft submission the release's
// Store job has just made (.github/workflows/release-core.yml, job ms-store). `msstore` can't do it: its update commands
// replace the submission's JSON but never upload an image file, and it bundles images only inside `publish`.
//
// The files: <dir>/<listing language>/<image type>/<file>.png, for example
//   packaging/store-listing/en-us/Screenshot/01-agents.png
//   packaging/store-listing/en-us/PromotionalArt16x9/hero.png
// An image type that has a folder REPLACES that type's images in that language (the old ones are deleted from the draft, the
// files here are added, screenshots in file name order); a type with no folder is left as the Store has it. See
// packaging/store-listing/README.md for the types and sizes.
//
// What it does, in order, through the Microsoft Store submission API (the same sign-in as the job's `msstore`: the run's
// identity token, no secret):
//   1. reads the app and its pending submission; stops unless that is a draft that has not been sent (status PendingCommit);
//   2. marks the old images of each replaced type for deletion and lists the new files as pending uploads, then PUTs the
//      submission back (the API replaces the whole submission, so the price is checked first and never sent if it would change);
//   3. uploads one ZIP to the submission's upload URL: the package files `msstore publish` left pending, plus the images
//      (the upload URL holds a single ZIP, so the package has to go into it again or it is lost);
//   4. with --commit, sends the submission to certification and waits for the Store to take it. Without it, the draft stays a
//      draft for a person to check in Partner Center.
// It never creates, deletes or commits a submission it did not find as that draft.
//
//   node scripts/store-listing.mjs --dir packaging/store-listing --packages msix-download [--commit] [--dry-run]
//
// --dry-run reads and checks the files and prints the plan, and calls nothing (no sign-in needed).
// Environment: STORE_PRODUCT_ID, MSSTORE_TENANT_ID, MSSTORE_CLIENT_ID, and the run's ACTIONS_ID_TOKEN_REQUEST_URL and
// ACTIONS_ID_TOKEN_REQUEST_TOKEN (the job needs `id-token: write`). Writes `sent=true` to $GITHUB_OUTPUT after a commit.
// Exit 0: done (or nothing to do); 1: stopped, with the reason on stderr.

import { appendFileSync, existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { basename, join } from "node:path";
import { fileURLToPath } from "node:url";

export const API = "https://manage.devcenter.microsoft.com/v1.0/my/applications";
export const MAX_BYTES = 50 * 1024 * 1024;

// The listing image types this script sets, from Microsoft's "Screenshots and images" and the submission API's image resource.
// `exact` lists the allowed sizes; `min`/`max` bound a range. The other types (Xbox, HoloLens, mobile) are left to Partner Center.
export const SLOTS = {
    Screenshot: { min: [1366, 768], max: [3840, 2160], count: 10 },
    Icon: { exact: [[300, 300]], count: 1 },
    StoreLogoSquare: { exact: [[1080, 1080], [2160, 2160]], count: 1 },
    StoreLogo9x16: { exact: [[720, 1080], [1440, 2160]], count: 1 },
    PromotionalArt16x9: { exact: [[1920, 1080], [3840, 2160]], count: 1 },
};

const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

/** Width and height from a PNG's header. Throws when the bytes are not a PNG. */
export function pngSize(buf) {
    if (buf.length < 24 || !buf.subarray(0, 8).equals(PNG_SIGNATURE) || buf.toString("latin1", 12, 16) !== "IHDR") {
        throw new Error("not a PNG file");
    }
    return { width: buf.readUInt32BE(16), height: buf.readUInt32BE(20) };
}

/** The files under <dir>/<language>/<image type>/. Throws on a folder or file that does not fit the layout. */
export function collectAssets(dir) {
    const assets = [];
    const problems = [];
    for (const language of readdirSync(dir).sort()) {
        const languageDir = join(dir, language);
        if (language.startsWith(".") || !statSync(languageDir).isDirectory()) continue;
        for (const imageType of readdirSync(languageDir).sort()) {
            const typeDir = join(languageDir, imageType);
            if (imageType.startsWith(".")) continue;
            if (!statSync(typeDir).isDirectory()) {
                problems.push(`${language}/${imageType}: a file where an image type folder belongs`);
            } else if (!SLOTS[imageType]) {
                problems.push(`${language}/${imageType}: not an image type this script sets (${Object.keys(SLOTS).join(", ")})`);
            } else {
                for (const file of readdirSync(typeDir).sort()) {
                    if (file.startsWith(".")) continue;
                    if (!/\.png$/i.test(file)) problems.push(`${language}/${imageType}/${file}: only .png files`);
                    else assets.push({ language, imageType, file, path: join(typeDir, file) });
                }
            }
        }
    }
    if (problems.length) throw new Error(problems.join("\n"));
    return assets;
}

/** What is wrong with the files (their bytes, size and count), as a list of lines; empty when they can be sent. */
export function validateAssets(assets, read = readFileSync) {
    const problems = [];
    const counts = new Map();
    for (const a of assets) {
        const where = `${a.language}/${a.imageType}/${a.file}`;
        const slot = SLOTS[a.imageType];
        const key = `${a.language}/${a.imageType}`;
        counts.set(key, (counts.get(key) ?? 0) + 1);
        let buf;
        let size;
        try {
            buf = read(a.path);
            size = pngSize(buf);
        } catch (err) {
            problems.push(`${where}: ${err.message}`);
            continue;
        }
        if (buf.length > MAX_BYTES) problems.push(`${where}: ${buf.length} bytes, more than the Store's 50 MB`);
        const { width, height } = size;
        if (slot.exact && !slot.exact.some(([w, h]) => w === width && h === height)) {
            problems.push(`${where}: ${width}x${height}, the Store takes ${slot.exact.map(([w, h]) => `${w}x${h}`).join(" or ")}`);
        }
        if (slot.min && (width < slot.min[0] || height < slot.min[1] || width > slot.max[0] || height > slot.max[1])) {
            problems.push(`${where}: ${width}x${height}, the Store takes ${slot.min[0]}x${slot.min[1]} up to ${slot.max[0]}x${slot.max[1]}`);
        }
    }
    for (const [key, n] of counts) {
        const limit = SLOTS[key.split("/")[1]].count;
        if (n > limit) problems.push(`${key}: ${n} files, the Store takes at most ${limit}`);
    }
    return problems;
}

// The listing text this script sets, from <dir>/<listing language>.json (for example en-us.json). Limits are the Store's
// ("Description": 10,000 characters; "Short description": 1,000).
export const TEXT_FIELDS = { description: 10000, shortDescription: 1000 };
// `features` is the listing's bullet list: an array of lines, at most 20, each at most 200 characters.
export const FEATURES = { count: 20, length: 200 };

/** The listing text files, <dir>/<language>.json: [{language, fields}]. Throws on a field it does not set, or one that is empty, not text or too long. */
export function collectText(dir) {
    const texts = [];
    const problems = [];
    for (const name of readdirSync(dir).sort()) {
        if (name.startsWith(".") || !/\.json$/i.test(name) || !statSync(join(dir, name)).isFile()) continue;
        const language = name.replace(/\.json$/i, "");
        let data;
        try {
            data = JSON.parse(readFileSync(join(dir, name), "utf8"));
        } catch (err) {
            problems.push(`${name}: not JSON (${err.message})`);
            continue;
        }
        const fields = {};
        for (const [field, value] of Object.entries(data ?? {})) {
            if (field === "features") {
                const lines = Array.isArray(value) ? value : null;
                if (!lines || lines.length === 0 || lines.some((l) => typeof l !== "string" || l.trim() === "")) problems.push(`${name}: "features" must be a list of text lines that are not empty`);
                else if (lines.length > FEATURES.count) problems.push(`${name}: "features" has ${lines.length} lines, the Store takes ${FEATURES.count}`);
                else if (lines.some((l) => [...l].length > FEATURES.length)) problems.push(`${name}: a "features" line is over ${FEATURES.length} characters`);
                else fields.features = lines.map((l) => l.trim());
            } else if (!(field in TEXT_FIELDS)) problems.push(`${name}: "${field}" is not a field this script sets (${[...Object.keys(TEXT_FIELDS), "features"].join(", ")})`);
            else if (typeof value !== "string" || value.trim() === "") problems.push(`${name}: "${field}" must be text that is not empty`);
            else if ([...value].length > TEXT_FIELDS[field]) problems.push(`${name}: "${field}" is ${[...value].length} characters, the Store takes ${TEXT_FIELDS[field]}`);
            else fields[field] = value.trim();
        }
        if (Object.keys(fields).length) texts.push({ language, fields });
    }
    if (problems.length) throw new Error(problems.join("\n"));
    return texts;
}

/**
 * The submission with the listing text set. A text that is the same as the draft's is left alone. `shortDescription` is set only
 * when the draft's listing already has that field (the API takes it for some product types only): otherwise it is reported as
 * skipped. Returns {submission, lines}. The input is not changed.
 */
export function applyText(submission, texts) {
    const next = structuredClone(submission);
    const lines = [];
    for (const { language, fields } of texts) {
        const key = findListingKey(next, language);
        const base = (next.listings[key].baseListing ??= {});
        for (const [field, value] of Object.entries(fields)) {
            if (field === "features") {
                if (JSON.stringify(base.features ?? []) === JSON.stringify(value)) lines.push(`${key} features: already these ${value.length} lines`);
                else {
                    base.features = value;
                    lines.push(`${key} features: set (${value.length} lines)`);
                }
            } else if (field === "shortDescription" && !(field in base)) {
                lines.push(`${key} ${field}: skipped, the draft's listing has no such field`);
            } else if (base[field] === value) {
                lines.push(`${key} ${field}: already this text`);
            } else {
                base[field] = value;
                lines.push(`${key} ${field}: set (${[...value].length} characters)`);
            }
        }
    }
    return { submission: next, lines };
}

/** The name an image has inside the upload ZIP (and in the submission's fileName). */
export function zipName(listingKey, asset) {
    return `${listingKey}/${asset.imageType}_${basename(asset.file)}`;
}

function findListingKey(submission, language) {
    const keys = Object.keys(submission.listings ?? {});
    const key = keys.find((k) => k.toLowerCase() === language.toLowerCase());
    if (!key) throw new Error(`the submission has no "${language}" listing (it has: ${keys.join(", ") || "none"}); add the language in Partner Center first`);
    return key;
}

/**
 * The submission with the images changed: for each (language, image type) that has files, the type's existing images are
 * marked PendingDelete (one never uploaded is dropped), then the files are added as PendingUpload, in file name order.
 * Returns {submission, entries, lines}; `entries` are the {name, path} of the files to put in the upload ZIP. The input is not changed.
 */
export function applyImages(submission, assets) {
    const next = structuredClone(submission);
    const entries = [];
    const lines = [];
    const groups = new Map();
    for (const a of assets) {
        const g = `${a.language}\n${a.imageType}`;
        if (!groups.has(g)) groups.set(g, []);
        groups.get(g).push(a);
    }
    for (const files of groups.values()) {
        const { language, imageType } = files[0];
        const key = findListingKey(next, language);
        const base = (next.listings[key].baseListing ??= {});
        const images = (base.images ??= []);
        const kept = [];
        let removed = 0;
        for (const image of images) {
            if (image.imageType !== imageType) kept.push(image);
            else if (image.fileStatus !== "PendingUpload") {
                kept.push({ ...image, fileStatus: "PendingDelete" });
                removed++;
            }
        }
        for (const a of files) {
            const name = zipName(key, a);
            kept.push({ fileName: name, fileStatus: "PendingUpload", imageType });
            entries.push({ name, path: a.path });
        }
        base.images = kept;
        lines.push(`${key} ${imageType}: ${removed} old image(s) removed, ${files.length} new`);
    }
    return { submission: next, entries, lines };
}

/** Whether the submission's price can be sent back unchanged: the API rejects "Base" and silently makes an empty one free. */
export function pricingOk(submission) {
    const id = submission.pricing?.priceId;
    return typeof id === "string" && id.trim() !== "" && id !== "Base";
}

/** The names of the package files the submission still waits for (what `msstore publish` uploaded). */
export function packageUploads(submission) {
    return (submission.applicationPackages ?? []).filter((p) => p.fileStatus === "PendingUpload").map((p) => p.fileName);
}

/** Whether the upload URL's shared access signature has run out (its `se` parameter), or has none. */
export function uploadExpired(url, now = new Date()) {
    const se = new URL(url).searchParams.get("se");
    const at = se ? new Date(se) : null;
    return !at || Number.isNaN(at.getTime()) || at <= now;
}

const CRC_TABLE = (() => {
    const t = new Uint32Array(256);
    for (let n = 0; n < 256; n++) {
        let c = n;
        for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
        t[n] = c >>> 0;
    }
    return t;
})();

export function crc32(buf) {
    let c = 0xffffffff;
    for (const byte of buf) c = CRC_TABLE[(c ^ byte) & 0xff] ^ (c >>> 8);
    return (c ^ 0xffffffff) >>> 0;
}

/** A ZIP of the entries, stored without compression (the files are PNGs and an MSIX, already compressed). */
export function buildZip(entries) {
    const locals = [];
    const centrals = [];
    let offset = 0;
    for (const { name, data } of entries) {
        const nameBytes = Buffer.from(name, "utf8");
        const crc = crc32(data);
        const local = Buffer.alloc(30);
        local.writeUInt32LE(0x04034b50, 0);
        local.writeUInt16LE(20, 4);
        local.writeUInt16LE(0x0800, 6); // names are UTF-8
        local.writeUInt16LE(0, 8); // stored
        local.writeUInt16LE(0, 10); // time
        local.writeUInt16LE(0x0021, 12); // date: 1980-01-01, so the same files give the same ZIP
        local.writeUInt32LE(crc, 14);
        local.writeUInt32LE(data.length, 18);
        local.writeUInt32LE(data.length, 22);
        local.writeUInt16LE(nameBytes.length, 26);
        locals.push(local, nameBytes, data);
        const central = Buffer.alloc(46);
        central.writeUInt32LE(0x02014b50, 0);
        central.writeUInt16LE(20, 4);
        central.writeUInt16LE(20, 6);
        central.writeUInt16LE(0x0800, 8);
        central.writeUInt16LE(0, 10);
        central.writeUInt16LE(0, 12);
        central.writeUInt16LE(0x0021, 14);
        central.writeUInt32LE(crc, 16);
        central.writeUInt32LE(data.length, 20);
        central.writeUInt32LE(data.length, 24);
        central.writeUInt16LE(nameBytes.length, 28);
        central.writeUInt32LE(offset, 42);
        centrals.push(central, nameBytes);
        offset += local.length + nameBytes.length + data.length;
    }
    const centralSize = centrals.reduce((n, b) => n + b.length, 0);
    const end = Buffer.alloc(22);
    end.writeUInt32LE(0x06054b50, 0);
    end.writeUInt16LE(entries.length, 8);
    end.writeUInt16LE(entries.length, 10);
    end.writeUInt32LE(centralSize, 12);
    end.writeUInt32LE(offset, 16);
    return Buffer.concat([...locals, ...centrals, end]);
}

// ---- the Store, over the network (not covered by the unit tests) ----

function maskSecret(value) {
    console.log(`::add-mask::${value}`);
    return value;
}

async function failOn(res, what) {
    if (res.ok) return res;
    let detail = "";
    try {
        const body = await res.json();
        detail = [body.message, ...(body.errorDetails ?? []).map((e) => e.errorMessage ?? e.code)].filter(Boolean).join("; ");
    } catch {
        // no JSON body: the status says enough
    }
    throw new Error(`${what}: HTTP ${res.status}${detail ? ` (${detail})` : ""}`);
}

async function accessToken(env) {
    const asked = await failOn(
        await fetch(`${env.ACTIONS_ID_TOKEN_REQUEST_URL}&audience=api://AzureADTokenExchange`, {
            headers: { Authorization: `bearer ${env.ACTIONS_ID_TOKEN_REQUEST_TOKEN}` },
        }),
        "asking the run for its identity token",
    );
    const assertion = maskSecret((await asked.json()).value);
    const form = new URLSearchParams({
        grant_type: "client_credentials",
        client_id: env.MSSTORE_CLIENT_ID,
        client_assertion_type: "urn:ietf:params:oauth:client-assertion-type:jwt-bearer",
        client_assertion: assertion,
        scope: "https://manage.devcenter.microsoft.com/.default",
    });
    const res = await failOn(
        await fetch(`https://login.microsoftonline.com/${env.MSSTORE_TENANT_ID}/oauth2/v2.0/token`, { method: "POST", body: form }),
        "getting the Store access token",
    );
    return maskSecret((await res.json()).access_token);
}

async function store(token, method, path, body) {
    const res = await failOn(
        await fetch(`${API}/${path}`, {
            method,
            headers: { Authorization: `Bearer ${token}`, ...(body ? { "Content-Type": "application/json; charset=utf-8" } : {}) },
            body: body ? JSON.stringify(body) : undefined,
        }),
        `${method} ${path.replace(/^[^/]+/, "<app>")}`,
    );
    return res.json();
}

async function waitForCommit(token, appId, submissionId) {
    for (let i = 0; i < 40; i++) {
        const { status, statusDetails } = await store(token, "GET", `${appId}/submissions/${submissionId}/status`);
        if (status === "CommitFailed") {
            const errors = (statusDetails?.errors ?? []).map((e) => e.details ?? e.code).join("; ");
            throw new Error(`the Store did not take the submission: CommitFailed${errors ? ` (${errors})` : ""}`);
        }
        if (status !== "CommitStarted") return status;
        await new Promise((r) => setTimeout(r, 15000));
    }
    throw new Error("the Store was still taking the submission after 10 minutes");
}

function parseArgs(argv) {
    const o = { dir: "packaging/store-listing", packages: null, commit: false, dryRun: false };
    for (let i = 0; i < argv.length; i++) {
        if (argv[i] === "--dir") o.dir = argv[++i];
        else if (argv[i] === "--packages") o.packages = argv[++i];
        else if (argv[i] === "--commit") o.commit = true;
        else if (argv[i] === "--dry-run") o.dryRun = true;
        else throw new Error(`unknown argument ${argv[i]}`);
    }
    return o;
}

function requireEnv(env, names) {
    const missing = names.filter((n) => !env[n]);
    if (missing.length) throw new Error(`missing: ${missing.join(", ")}`);
}

export async function main(argv, env) {
    const opts = parseArgs(argv);
    if (!existsSync(opts.dir)) {
        console.log(`${opts.dir} does not exist: nothing to set.`);
        return;
    }
    const assets = collectAssets(opts.dir);
    const problems = validateAssets(assets);
    if (problems.length) throw new Error(`the images cannot be sent:\n  ${problems.join("\n  ")}`);
    const texts = collectText(opts.dir);
    if (assets.length === 0 && texts.length === 0) {
        console.log("No image or text files: nothing to set.");
        return;
    }
    if (assets.length) console.log(`${assets.length} image file(s): ${assets.map((a) => `${a.language}/${a.imageType}/${a.file}`).join(", ")}`);
    if (texts.length) console.log(`listing text: ${texts.map((t) => `${t.language}: ${Object.keys(t.fields).join(", ")}`).join("; ")}`);
    if (opts.dryRun) {
        console.log("--dry-run: the files are fine; nothing was sent.");
        return;
    }
    requireEnv(env, ["STORE_PRODUCT_ID", "MSSTORE_TENANT_ID", "MSSTORE_CLIENT_ID", "ACTIONS_ID_TOKEN_REQUEST_URL", "ACTIONS_ID_TOKEN_REQUEST_TOKEN"]);
    if (!opts.packages) throw new Error("--packages <the folder with the MSIX the job downloaded> is needed");

    const appId = env.STORE_PRODUCT_ID;
    const token = await accessToken(env);
    const app = await store(token, "GET", appId);
    const pendingId = app.pendingApplicationSubmission?.id;
    if (!pendingId) throw new Error("the app has no pending submission: `msstore publish` should have left a draft");
    const submission = await store(token, "GET", `${appId}/submissions/${pendingId}`);
    if (submission.status !== "PendingCommit") throw new Error(`the pending submission is "${submission.status}", not a draft (PendingCommit): it is not touched`);
    if (!submission.fileUploadUrl || uploadExpired(submission.fileUploadUrl)) throw new Error("the draft's upload URL is missing or has run out");
    if (!pricingOk(submission)) throw new Error(`the draft's price (${JSON.stringify(submission.pricing?.priceId)}) cannot be sent back unchanged: not touched`);

    const wanted = packageUploads(submission);
    const files = wanted.map((name) => {
        const path = join(opts.packages, basename(name));
        if (!existsSync(path)) throw new Error(`the draft waits for package file ${name}, which is not in ${opts.packages}: the upload would lose it`);
        return { name, data: readFileSync(path) };
    });

    const changed = applyImages(submission, assets);
    const worded = applyText(changed.submission, texts);
    [...changed.lines, ...worded.lines].forEach((l) => console.log(l));
    await store(token, "PUT", `${appId}/submissions/${pendingId}`, worded.submission);
    const uploads = [...files, ...changed.entries.map((e) => ({ name: e.name, data: readFileSync(e.path) }))];
    if (uploads.length) {
        const zip = buildZip(uploads);
        await failOn(
            await fetch(submission.fileUploadUrl, { method: "PUT", headers: { "x-ms-blob-type": "BlockBlob" }, body: zip }),
            "uploading the ZIP",
        );
        console.log(`Uploaded ${files.length} package file(s) and ${changed.entries.length} image(s) (${zip.length} bytes).`);
    }

    let line = "Microsoft Store listing images and text are set on the draft in Partner Center: check it there and send it.";
    if (opts.commit) {
        await store(token, "POST", `${appId}/submissions/${pendingId}/commit`);
        const status = await waitForCommit(token, appId, pendingId);
        line = `Microsoft Store: the package and the listing images and text were sent to certification (status ${status}).`;
        if (env.GITHUB_OUTPUT) appendFileSync(env.GITHUB_OUTPUT, "sent=true\n");
    }
    console.log(line);
    if (env.GITHUB_STEP_SUMMARY) appendFileSync(env.GITHUB_STEP_SUMMARY, `${line}\n`);
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
    main(process.argv.slice(2), process.env).catch((err) => {
        console.error(`::error title=Store listing::${err.message.split("\n")[0]}`);
        console.error(err.message);
        process.exit(1);
    });
}
