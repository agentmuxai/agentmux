// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { applyImages, applyText, buildZip, collectAssets, collectText, crc32, packageUploads, pngSize, pricingOk, uploadExpired, validateAssets, zipName } from "./store-listing.mjs";

/** The first 33 bytes of a PNG of the given size: signature and IHDR, which is all the script reads. */
function png(width, height, extra = 0) {
    const b = Buffer.alloc(33 + extra);
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]).copy(b, 0);
    b.writeUInt32BE(13, 8);
    b.write("IHDR", 12, "latin1");
    b.writeUInt32BE(width, 16);
    b.writeUInt32BE(height, 20);
    return b;
}

const dirs = [];
function tree(files) {
    const root = mkdtempSync(join(tmpdir(), "store-listing-"));
    dirs.push(root);
    for (const [path, data] of Object.entries(files)) {
        const full = join(root, path);
        mkdirSync(join(full, ".."), { recursive: true });
        writeFileSync(full, data);
    }
    return root;
}
afterEach(() => {
    while (dirs.length) rmSync(dirs.pop(), { recursive: true, force: true });
});

describe("pngSize", () => {
    it("reads the size from the header", () => {
        expect(pngSize(png(1920, 1080))).toEqual({ width: 1920, height: 1080 });
    });
    it("throws on other bytes", () => {
        expect(() => pngSize(Buffer.from("GIF89a, not a png at all, not a png at all"))).toThrow(/not a PNG/);
        expect(() => pngSize(Buffer.alloc(4))).toThrow(/not a PNG/);
    });
});

describe("collectAssets", () => {
    it("lists <language>/<type>/<file>.png in name order and skips a README and dot files", () => {
        const root = tree({
            "README.md": "x",
            "en-us/Screenshot/02-b.png": png(1366, 768),
            "en-us/Screenshot/01-a.png": png(1366, 768),
            "en-us/Screenshot/.gitkeep": "",
            "en-us/Icon/icon.png": png(300, 300),
        });
        expect(collectAssets(root).map((a) => `${a.language}/${a.imageType}/${a.file}`)).toEqual([
            "en-us/Icon/icon.png",
            "en-us/Screenshot/01-a.png",
            "en-us/Screenshot/02-b.png",
        ]);
    });
    it("refuses an image type it does not set and a file that is not a png", () => {
        expect(() => collectAssets(tree({ "en-us/XboxBrandedKeyArt/a.png": png(584, 800) }))).toThrow(/not an image type this script sets/);
        expect(() => collectAssets(tree({ "en-us/Icon/icon.jpg": "x" }))).toThrow(/only .png files/);
    });
});

describe("validateAssets", () => {
    const asset = (imageType, file, language = "en-us") => ({ language, imageType, file, path: `${language}/${imageType}/${file}` });
    const reading = (sizes) => (path) => sizes[path];

    it("accepts files of the sizes the Store takes", () => {
        const assets = [asset("Icon", "i.png"), asset("PromotionalArt16x9", "h.png"), asset("StoreLogo9x16", "p.png"), asset("Screenshot", "s.png")];
        const read = reading({
            "en-us/Icon/i.png": png(300, 300),
            "en-us/PromotionalArt16x9/h.png": png(3840, 2160),
            "en-us/StoreLogo9x16/p.png": png(720, 1080),
            "en-us/Screenshot/s.png": png(1366, 768),
        });
        expect(validateAssets(assets, read)).toEqual([]);
    });
    it("says what is wrong with a size, a screenshot below the minimum, and a file that is not a png", () => {
        const assets = [asset("Icon", "i.png"), asset("Screenshot", "s.png"), asset("StoreLogoSquare", "b.png")];
        const read = reading({ "en-us/Icon/i.png": png(256, 256), "en-us/Screenshot/s.png": png(960, 704), "en-us/StoreLogoSquare/b.png": Buffer.from("nope") });
        const problems = validateAssets(assets, read);
        expect(problems).toHaveLength(3);
        expect(problems[0]).toMatch(/Icon\/i\.png: 256x256, the Store takes 300x300/);
        expect(problems[1]).toMatch(/960x704, the Store takes 1366x768 up to 3840x2160/);
        expect(problems[2]).toMatch(/not a PNG/);
    });
    it("limits the count per language and type", () => {
        const assets = Array.from({ length: 11 }, (_, i) => asset("Screenshot", `${i}.png`));
        const problems = validateAssets(assets, () => png(1920, 1080));
        expect(problems).toEqual(["en-us/Screenshot: 11 files, the Store takes at most 10"]);
        expect(validateAssets([asset("Icon", "a.png"), asset("Icon", "b.png")], () => png(300, 300))).toEqual(["en-us/Icon: 2 files, the Store takes at most 1"]);
    });
});

describe("applyImages", () => {
    const submission = () => ({
        pricing: { priceId: "Free" },
        listings: {
            "en-us": {
                baseListing: {
                    images: [
                        { fileName: "old1.png", fileStatus: "Uploaded", id: "1", imageType: "Screenshot" },
                        { fileName: "old2.png", fileStatus: "Uploaded", id: "2", imageType: "Screenshot" },
                        { fileName: "icon.png", fileStatus: "Uploaded", id: "3", imageType: "Icon" },
                        { fileName: "never.png", fileStatus: "PendingUpload", imageType: "Screenshot" },
                    ],
                },
            },
        },
    });
    const a = (imageType, file) => ({ language: "en-US", imageType, file, path: `/x/${file}` });

    it("replaces the type's images, keeps the other types, and adds the new files in order", () => {
        const before = submission();
        const { submission: after, entries, lines } = applyImages(before, [a("Screenshot", "01.png"), a("Screenshot", "02.png")]);
        expect(after.listings["en-us"].baseListing.images).toEqual([
            { fileName: "old1.png", fileStatus: "PendingDelete", id: "1", imageType: "Screenshot" },
            { fileName: "old2.png", fileStatus: "PendingDelete", id: "2", imageType: "Screenshot" },
            { fileName: "icon.png", fileStatus: "Uploaded", id: "3", imageType: "Icon" },
            { fileName: "en-us/Screenshot_01.png", fileStatus: "PendingUpload", imageType: "Screenshot" },
            { fileName: "en-us/Screenshot_02.png", fileStatus: "PendingUpload", imageType: "Screenshot" },
        ]);
        expect(entries).toEqual([
            { name: "en-us/Screenshot_01.png", path: "/x/01.png" },
            { name: "en-us/Screenshot_02.png", path: "/x/02.png" },
        ]);
        expect(lines).toEqual(["en-us Screenshot: 2 old image(s) removed, 2 new"]);
        expect(before).toEqual(submission());
    });
    it("adds a type the listing does not have yet", () => {
        const { submission: after } = applyImages(submission(), [a("PromotionalArt16x9", "hero.png")]);
        expect(after.listings["en-us"].baseListing.images.at(-1)).toEqual({ fileName: "en-us/PromotionalArt16x9_hero.png", fileStatus: "PendingUpload", imageType: "PromotionalArt16x9" });
    });
    it("stops when the submission has no listing in that language", () => {
        expect(() => applyImages(submission(), [{ ...a("Icon", "i.png"), language: "fr-fr" }])).toThrow(/no "fr-fr" listing \(it has: en-us\)/);
    });
    it("names a file inside the ZIP after the listing's own key", () => {
        expect(zipName("en-us", a("Icon", "x.png"))).toBe("en-us/Icon_x.png");
    });
});

describe("collectText", () => {
    it("reads <language>.json and ignores the README and image folders", () => {
        const root = tree({
            "README.md": "x",
            "en-us/Icon/icon.png": png(300, 300),
            "en-us.json": JSON.stringify({ description: "  Long text.  ", shortDescription: "Short." }),
        });
        expect(collectText(root)).toEqual([{ language: "en-us", fields: { description: "Long text.", shortDescription: "Short." } }]);
    });
    it("reads a features list and checks its lines and count", () => {
        const ok = collectText(tree({ "en-us.json": JSON.stringify({ features: [" One. ", "Two."] }) }));
        expect(ok).toEqual([{ language: "en-us", fields: { features: ["One.", "Two."] } }]);
        expect(() => collectText(tree({ "en-us.json": JSON.stringify({ features: "no" }) }))).toThrow(/list of text lines/);
        expect(() => collectText(tree({ "en-us.json": JSON.stringify({ features: ["a", " "] }) }))).toThrow(/list of text lines/);
        expect(() => collectText(tree({ "en-us.json": JSON.stringify({ features: Array(21).fill("a") }) }))).toThrow(/21 lines, the Store takes 20/);
        expect(() => collectText(tree({ "en-us.json": JSON.stringify({ features: ["x".repeat(201)] }) }))).toThrow(/over 200 characters/);
    });
    it("is empty when there is no text file", () => {
        expect(collectText(tree({ "README.md": "x" }))).toEqual([]);
    });
    it("refuses a field it does not set, an empty one, one that is too long and a file that is not JSON", () => {
        expect(() => collectText(tree({ "en-us.json": JSON.stringify({ title: "x" }) }))).toThrow(/"title" is not a field this script sets/);
        expect(() => collectText(tree({ "en-us.json": JSON.stringify({ description: " " }) }))).toThrow(/must be text that is not empty/);
        expect(() => collectText(tree({ "en-us.json": JSON.stringify({ shortDescription: "x".repeat(1001) }) }))).toThrow(/1001 characters, the Store takes 1000/);
        expect(() => collectText(tree({ "en-us.json": "{nope" }))).toThrow(/not JSON/);
    });
});

describe("applyText", () => {
    const submission = () => ({ listings: { "en-US": { baseListing: { description: "old", shortDescription: "", images: [] } } } });
    const t = (fields, language = "en-us") => [{ language, fields }];

    it("sets the text on the listing, matching the language case-insensitively, and leaves the input alone", () => {
        const before = submission();
        const { submission: after, lines } = applyText(before, t({ description: "new", shortDescription: "short" }));
        expect(after.listings["en-US"].baseListing).toEqual({ description: "new", shortDescription: "short", images: [] });
        expect(lines).toEqual(["en-US description: set (3 characters)", "en-US shortDescription: set (5 characters)"]);
        expect(before).toEqual(submission());
    });
    it("leaves a text that is already the draft's", () => {
        expect(applyText(submission(), t({ description: "old" })).lines).toEqual(["en-US description: already this text"]);
    });
    it("skips shortDescription when the draft's listing does not have the field, but still sets the description", () => {
        const s = { listings: { "en-US": { baseListing: { description: "old" } } } };
        const { submission: after, lines } = applyText(s, t({ description: "new", shortDescription: "short" }));
        expect(after.listings["en-US"].baseListing).toEqual({ description: "new" });
        expect(lines[1]).toMatch(/shortDescription: skipped/);
    });
    it("replaces the features list and leaves it when it is already the same", () => {
        const s = { listings: { "en-US": { baseListing: { features: ["old"] } } } };
        const { submission: after, lines } = applyText(s, t({ features: ["a", "b"] }));
        expect(after.listings["en-US"].baseListing.features).toEqual(["a", "b"]);
        expect(lines).toEqual(["en-US features: set (2 lines)"]);
        expect(applyText(after, t({ features: ["a", "b"] })).lines).toEqual(["en-US features: already these 2 lines"]);
    });
    it("stops when the submission has no listing in that language", () => {
        expect(() => applyText(submission(), t({ description: "x" }, "fr-fr"))).toThrow(/no "fr-fr" listing/);
    });
});

describe("pricingOk", () => {
    it("accepts a price that goes back unchanged and refuses the ones the API rejects or turns free", () => {
        expect(pricingOk({ pricing: { priceId: "Free" } })).toBe(true);
        expect(pricingOk({ pricing: { priceId: "Tier1012" } })).toBe(true);
        expect(pricingOk({ pricing: { priceId: "Base" } })).toBe(false);
        expect(pricingOk({ pricing: { priceId: " " } })).toBe(false);
        expect(pricingOk({ pricing: {} })).toBe(false);
        expect(pricingOk({})).toBe(false);
    });
});

describe("packageUploads", () => {
    it("lists the package files still waiting for their upload", () => {
        const s = { applicationPackages: [{ fileName: "a.msix", fileStatus: "PendingUpload" }, { fileName: "b.msix", fileStatus: "Uploaded" }, { fileName: "c.msix", fileStatus: "PendingDelete" }] };
        expect(packageUploads(s)).toEqual(["a.msix"]);
        expect(packageUploads({})).toEqual([]);
    });
});

describe("uploadExpired", () => {
    const now = new Date("2026-12-08T08:00:00Z");
    it("reads the signature's end time", () => {
        expect(uploadExpired("https://x.blob.core.windows.net/c/b?sv=1&se=2026-12-08T09:00:00Z&sig=z", now)).toBe(false);
        expect(uploadExpired("https://x.blob.core.windows.net/c/b?sv=1&se=2026-12-08T07:00:00Z&sig=z", now)).toBe(true);
        expect(uploadExpired("https://x.blob.core.windows.net/c/b?sv=1&sig=z", now)).toBe(true);
    });
});

describe("buildZip", () => {
    /** A small reader for what buildZip writes (stored entries): names, bytes and the CRC each says. */
    function read(zip) {
        const count = zip.readUInt16LE(zip.length - 22 + 10);
        let at = zip.readUInt32LE(zip.length - 22 + 16);
        const out = [];
        for (let i = 0; i < count; i++) {
            const crc = zip.readUInt32LE(at + 16);
            const size = zip.readUInt32LE(at + 20);
            const nameLen = zip.readUInt16LE(at + 28);
            const local = zip.readUInt32LE(at + 42);
            const name = zip.toString("utf8", at + 46, at + 46 + nameLen);
            const dataAt = local + 30 + zip.readUInt16LE(local + 26) + zip.readUInt16LE(local + 28);
            out.push({ name, data: zip.subarray(dataAt, dataAt + size), crc });
            at += 46 + nameLen;
        }
        return out;
    }
    it("round-trips names and bytes, with the right CRC", () => {
        const entries = [
            { name: "AgentMux_0.60.63_x64.msix", data: Buffer.from("package bytes") },
            { name: "en-us/Screenshot_01.png", data: png(1366, 768, 100) },
            { name: "en-us/Icon_é.png", data: Buffer.alloc(0) },
        ];
        const back = read(buildZip(entries));
        expect(back.map((e) => e.name)).toEqual(entries.map((e) => e.name));
        back.forEach((e, i) => {
            expect(Buffer.compare(e.data, entries[i].data)).toBe(0);
            expect(e.crc).toBe(crc32(entries[i].data));
        });
    });
    it("is the same bytes for the same files", () => {
        const entries = [{ name: "a", data: Buffer.from("1") }];
        expect(buildZip(entries).equals(buildZip(entries))).toBe(true);
    });
    it("has the CRC-32 of 123456789", () => {
        expect(crc32(Buffer.from("123456789"))).toBe(0xcbf43926);
    });
});
