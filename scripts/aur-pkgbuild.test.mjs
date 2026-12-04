// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { DEPENDS, ICON_SIZES, build, render, repoFiles } from "./aur-pkgbuild.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const sha = (s) => createHash("sha256").update(s).digest("hex");
const TARBALL = sha("tarball");
const files = Object.fromEntries(repoFiles().map((f) => [f.local, sha(f.local)]));
const pkg = (extra = {}) => render({ version: "0.60.55", tarballSha: TARBALL, files, ...extra });
const list = (text, name) => [...text.match(new RegExp(`^${name}=\\(\\n([\\s\\S]*?)\\n\\)`, "m"))[1].matchAll(/['"]([^'"]*)['"]/g)].map((m) => m[1]);

describe("the PKGBUILD", () => {
    it("names the package, the version and the prebuilt release it installs, and builds nothing", () => {
        const t = pkg();
        expect(t).toMatch(/^pkgname=agentmux-bin$/m);
        expect(t).toMatch(/^pkgver=0\.60\.55$/m);
        expect(t).toContain("https://github.com/agentmuxai/agentmux/releases/download/v${pkgver}/AgentMux_${pkgver}_amd64-portable.tar.xz");
        expect(t).not.toMatch(/^build\(\)/m);
        expect(t).toMatch(/^provides=\('agentmux'\)$/m);
        expect(t).toMatch(/^conflicts=\('agentmux'\)$/m);
    });

    it("pins every source by sha256: as many sums as sources, the archive's first, none empty or SKIP", () => {
        const t = pkg();
        const sources = list(t, "source");
        const sums = list(t, "sha256sums");
        expect(sums).toHaveLength(sources.length);
        expect(sums[0]).toBe(TARBALL);
        expect(sums.slice(1)).toEqual(repoFiles().map((f) => files[f.local]));
        for (const s of sums) expect(s).toMatch(/^[0-9a-f]{64}$/);
        expect(sources.slice(1).every((s) => s.includes("raw.githubusercontent.com/agentmuxai/agentmux/v${pkgver}/assets/linux/"))).toBe(true);
    });

    it("installs the command, both desktop entries and every icon size", () => {
        const t = pkg();
        expect(t).toContain('ln -s /opt/agentmux/agentmux.sh "$pkgdir/usr/bin/agentmux"');
        expect(t).toContain('"$pkgdir/usr/share/applications/agentmux.desktop"');
        expect(t).toContain('"$pkgdir/usr/share/applications/agentmux-links.desktop"');
        for (const s of ICON_SIZES) expect(t).toContain(`$pkgdir/usr/share/icons/hicolor/${s}x${s}/apps/agentmux.png`);
        // the placeholders of the repository's desktop entries are both replaced
        expect(t).toContain("__WMCLASS__");
        expect(t).toContain("__EXEC__");
    });

    it("every placeholder the packaged desktop entries have is one the package replaces", () => {
        const t = pkg();
        for (const f of ["assets/linux/agentmux.desktop", "assets/linux/agentmux-links.desktop"]) {
            for (const [, ph] of readFileSync(join(ROOT, f), "utf8").matchAll(/(__[A-Z]+__)/g)) expect(t).toContain(`${ph}`);
        }
    });

    it("depends on Arch's packages for the libraries the deb names, and says why a library is not there", () => {
        const deps = list(pkg(), "depends");
        expect(deps).toEqual(DEPENDS);
        // every soname of the shared list has an Arch package here (the mapping is by library, one per line of scripts/linux-package-deps.list)
        const sonames = readFileSync(join(ROOT, "scripts/linux-package-deps.list"), "utf8").split("\n").filter((l) => l && !l.startsWith("#")).map((l) => l.split("|")[0].trim());
        const ARCH = { "libasound.so.2": "alsa-lib", "libatk-1.0.so.0": "at-spi2-core", "libatk-bridge-2.0.so.0": "at-spi2-core", "libatspi.so.0": "at-spi2-core", "libcairo.so.2": "cairo", "libcups.so.2": "libcups", "libdbus-1.so.3": "dbus", "libexpat.so.1": "expat", "libgbm.so.1": "mesa", "libgio-2.0.so.0": "glib2", "libglib-2.0.so.0": "glib2", "libgobject-2.0.so.0": "glib2", "libnspr4.so": "nspr", "libnss3.so": "nss", "libnssutil3.so": "nss", "libpango-1.0.so.0": "pango", "libsmime3.so": "nss", "libudev.so.1": "systemd-libs", "libwayland-client.so.0": "wayland", "libX11.so.6": "libx11", "libxcb.so.1": "libxcb", "libXcomposite.so.1": "libxcomposite", "libXdamage.so.1": "libxdamage", "libXext.so.6": "libxext", "libXfixes.so.3": "libxfixes", "libxkbcommon.so.0": "libxkbcommon", "libXrandr.so.2": "libxrandr" };
        expect(sonames.filter((s) => !ARCH[s])).toEqual([]);
        for (const s of sonames) expect(deps).toContain(ARCH[s]);
    });

    it("is valid shell", () => {
        const probe = spawnSync("bash", ["-c", "true"]);
        if (probe.status !== 0) return;
        const r = spawnSync("bash", ["-n"], { input: pkg() });
        expect(r.stderr.toString()).toBe("");
        expect(r.status).toBe(0);
    });

    it("the shell expands every source to a real url: no ${pkgver} is left in one", () => {
        if (spawnSync("bash", ["-c", "true"]).status !== 0) return;
        const dir = mkdtempSync(join(tmpdir(), "pkgbuild-"));
        writeFileSync(join(dir, "PKGBUILD"), pkg());
        const r = spawnSync("bash", ["-c", 'source ./PKGBUILD; printf "%s\\n" "${source[@]}"'], { cwd: dir });
        const urls = r.stdout.toString().trim().split("\n");
        expect(urls).toHaveLength(repoFiles().length + 1);
        expect(urls[0]).toBe("AgentMux_0.60.55_amd64-portable.tar.xz::https://github.com/agentmuxai/agentmux/releases/download/v0.60.55/AgentMux_0.60.55_amd64-portable.tar.xz");
        for (const u of urls) expect(u).not.toMatch(/[${}]/);
    });

    it("refuses what is not a plain version, repository or sha256, so nothing odd reaches a shell script", () => {
        expect(() => pkg({ version: "0.60.55'; rm -rf ~; '" })).toThrow(/version/);
        expect(() => pkg({ version: "0.60" })).toThrow(/version/);
        expect(() => pkg({ repo: "a/b c" })).toThrow(/repository/);
        expect(() => pkg({ tarballSha: "abc" })).toThrow(/sha256/);
        expect(() => pkg({ tarballSha: undefined })).toThrow(/sha256/);
        expect(() => pkg({ files: { ...files, "agentmux.desktop": "$(x)" } })).toThrow(/agentmux\.desktop/);
        expect(() => pkg({ files: {} })).toThrow(/sha256/);
    });
});

describe("building it for a release", () => {
    const manifest = (name) => JSON.stringify({ files: [{ name, size: 1, sha256: TARBALL }, { name: "other", size: 1, sha256: sha("other") }] });
    const get = (urls, m = manifest("AgentMux_0.60.55_amd64-portable.tar.xz")) => async (url) => {
        urls.push(url);
        if (url.endsWith("-manifest.json")) return Buffer.from(m);
        return Buffer.from(`file at ${url}`);
    };

    it("takes the archive's digest from the signed manifest and hashes the repository's files at the tag", async () => {
        const urls = [];
        const t = await build({ tag: "v0.60.55", get: get(urls) });
        expect(list(t, "sha256sums")[0]).toBe(TARBALL);
        expect(list(t, "sha256sums")[1]).toBe(sha("file at https://raw.githubusercontent.com/agentmuxai/agentmux/v0.60.55/assets/linux/agentmux.desktop"));
        expect(urls[0]).toBe("https://github.com/agentmuxai/agentmux/releases/download/v0.60.55/AgentMux-0.60.55-manifest.json");
        expect(urls.slice(1).every((u) => u.includes("/v0.60.55/assets/linux/"))).toBe(true);
    });

    it("stops when the manifest does not list the archive, or the tag is not a release tag", async () => {
        await expect(build({ tag: "v0.60.55", get: get([], manifest("something-else.tar.xz")) })).rejects.toThrow(/does not list/);
        await expect(build({ tag: "main", get: get([]) })).rejects.toThrow(/not a release tag/);
    });

    it("the repository's files it reads exist at those paths", () => {
        for (const f of repoFiles()) expect(existsSync(join(ROOT, f.path))).toBe(true);
    });
});
