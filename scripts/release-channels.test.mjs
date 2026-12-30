// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

import { createHash } from "node:crypto";
import { gzipSync } from "node:zlib";
import { describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import { AUR_INFO, CHANNELS, checkChannels, decompress, failing, highest, line, PACKAGES, SITE, TAP_CASK, waitForChannels } from "./release-channels.mjs";

const sha = (s) => createHash("sha256").update(s).digest("hex");
const TAG = "v0.60.55";
const V = "0.60.55";
const REPO = "agentmuxai/agentmux";
const DL = `https://github.com/${REPO}/releases/download/${TAG}`;
const BASE_DIGEST = "sha256:" + "a".repeat(64);
const DEV_DIGEST = "sha256:" + "b".repeat(64);

const files = { [`agentmux-install.sh`]: "sh script", [`agentmux-install.ps1`]: "ps script", [`AgentMux_${V}_arm64.dmg`]: "dmg bytes" };
const manifest = {
    format: 1,
    version: V,
    tag: TAG,
    files: Object.entries(files).map(([name, body]) => ({ name, size: body.length, sha256: sha(body) })),
    images: [
        { name: "agent-base", ref: "ghcr.io/agentmuxai/agent-base", digest: BASE_DIGEST },
        { name: "agent-base-developer", ref: "ghcr.io/agentmuxai/agent-base", digest: DEV_DIGEST },
    ],
};
const manifestText = JSON.stringify(manifest);
const signed = [`AgentMux-${V}-envelope.json`, `AgentMux-${V}-envelope.json.sig`, `AgentMux-${V}-envelope.json.sshsig`];

/** A world where every channel serves the release; `change` edits it. Returns a `get` over a map of url to a response. */
function world(change = () => {}) {
    const r = (status, body = "", headers = {}) => ({ status, headers, bytes: Buffer.from(body) });
    const assets = [
        ...Object.entries(files).map(([name, body]) => ({ name, digest: `sha256:${sha(body)}` })),
        { name: `AgentMux-${V}-manifest.json`, digest: `sha256:${sha(manifestText)}` },
        ...signed.map((name) => ({ name, digest: `sha256:${sha(name)}` })),
    ];
    const rpmPrimary = gzipSync(`<metadata><package><version epoch="0" ver="${V}" rel="1"/></package></metadata>`);
    const pages = {
        [`https://api.github.com/repos/${REPO}/releases/tags/${TAG}`]: r(200, JSON.stringify({ draft: false, assets })),
        [`${DL}/AgentMux-${V}-manifest.json`]: r(200, manifestText),
        [`https://github.com/${REPO}/releases/latest`]: r(302, "", { location: `https://github.com/${REPO}/releases/tag/${TAG}` }),
        [`${SITE}/release.json`]: r(200, JSON.stringify({ version: V, demo: { version: V }, assets: { macos: { arm64: { url: `${DL}/AgentMux_${V}_arm64.dmg`, sha256: sha(files[`AgentMux_${V}_arm64.dmg`]) } } } })),
        [`${SITE}/install.sh`]: r(200, files["agentmux-install.sh"]),
        [`${SITE}/install.ps1`]: r(200, files["agentmux-install.ps1"]),
        [`${PACKAGES}/apt/dists/stable/main/binary-amd64/Packages`]: r(200, `Package: agentmux\nVersion: 0.60.54\n\nPackage: agentmux\nVersion: ${V}\n`),
        [`${PACKAGES}/rpm/x86_64/repodata/repomd.xml`]: r(200, `<data type="primary"><location href="repodata/abc-primary.xml.gz"/></data>`),
        [`${PACKAGES}/rpm/x86_64/repodata/abc-primary.xml.gz`]: { status: 200, headers: {}, bytes: rpmPrimary },
        "https://ghcr.io/token?scope=repository:agentmuxai/agent-base:pull": r(200, JSON.stringify({ token: "t" })),
        [`https://ghcr.io/v2/agentmuxai/agent-base/manifests/${V}`]: r(200, "", { "docker-content-digest": BASE_DIGEST }),
        [`https://ghcr.io/v2/agentmuxai/agent-base/manifests/${V}-developer`]: r(200, "", { "docker-content-digest": DEV_DIGEST }),
        [AUR_INFO]: r(200, JSON.stringify({ resultcount: 1, results: [{ Name: "agentmux-bin", Version: `${V}-1` }] })),
        [TAP_CASK]: r(200, `cask "agentmux" do\n  version "${V}"\n  sha256 "${sha(files[`AgentMux_${V}_arm64.dmg`])}"\nend\n`),
    };
    change(pages, r);
    const calls = [];
    const get = async (url) => {
        calls.push(url);
        if (!(url in pages)) throw new Error(`no such page in the test world: ${url}`);
        return pages[url];
    };
    get.calls = calls;
    return get;
}
const run = (change, off) => checkChannels({ tag: TAG, repo: REPO, get: world(change), off });
const statusOf = (results) => Object.fromEntries(Object.entries(results).map(([k, v]) => [k, v.status]));

describe("release channel ledger", () => {
    it("is ok everywhere when every channel serves the release (the documentation has no probe yet)", async () => {
        const results = await run();
        expect(statusOf(results)).toEqual({
            "github-release": "ok",
            updater: "ok",
            "install-and-downloads": "ok",
            "linux-repositories": "ok",
            "container-image": "ok",
            homebrew: "ok",
            aur: "ok",
            "website-demo": "ok",
            documentation: "off",
        });
        expect(failing(results)).toEqual([]);
    });

    it("every channel has exactly one probe and one printed line", async () => {
        const results = await run();
        expect(Object.keys(results).sort()).toEqual([...CHANNELS].sort());
        expect(line("homebrew", { status: "behind", detail: "serves 0.60.54, release is 0.60.55" })).toBe("homebrew: behind (serves 0.60.54, release is 0.60.55)");
    });

    it("names the version a channel serves when it is behind", async () => {
        const results = await run((p, r) => {
            p[TAP_CASK] = r(200, `cask "agentmux" do\n  version "0.60.54"\nend\n`);
            p[`https://github.com/${REPO}/releases/latest`] = r(302, "", { location: `https://github.com/${REPO}/releases/tag/v0.60.54` });
            p[`${SITE}/release.json`] = r(200, JSON.stringify({ version: "0.60.54", assets: {} }));
            p[`${PACKAGES}/apt/dists/stable/main/binary-amd64/Packages`] = r(200, "Package: agentmux\nVersion: 0.60.53\nVersion: 0.60.54-2\n");
        });
        expect(results.homebrew).toEqual({ status: "behind", detail: "serves 0.60.54, release is 0.60.55" });
        expect(results.updater.detail).toBe("serves 0.60.54, release is 0.60.55");
        expect(results["install-and-downloads"].detail).toBe("serves 0.60.54, release is 0.60.55");
        expect(results["linux-repositories"].detail).toBe("serves 0.60.54-2, release is 0.60.55");
        expect(failing(results).map(([id]) => id).sort()).toEqual(["homebrew", "install-and-downloads", "linux-repositories", "updater"]);
    });

    it("a release that is not out yet (no published release, a draft) is behind, not a failure of the channels' own", async () => {
        const none = await run((p, r) => (p[`https://api.github.com/repos/${REPO}/releases/tags/${TAG}`] = r(404)));
        expect(none["github-release"].status).toBe("behind");
        const draft = await run((p, r) => (p[`https://api.github.com/repos/${REPO}/releases/tags/${TAG}`] = r(200, JSON.stringify({ draft: true, assets: [] }))));
        expect(draft["github-release"].status).toBe("behind");
    });

    it("a published file that is not the manifest's, or a file the manifest does not cover, is wrong", async () => {
        const swapped = await run((p, r) => {
            const url = `https://api.github.com/repos/${REPO}/releases/tags/${TAG}`;
            const rel = JSON.parse(Buffer.from(p[url].bytes).toString());
            rel.assets.find((a) => a.name === "agentmux-install.sh").digest = "sha256:" + "0".repeat(64);
            p[url] = r(200, JSON.stringify(rel));
        });
        expect(swapped["github-release"]).toEqual({ status: "wrong", detail: "not the manifest's digest: agentmux-install.sh" });
        const extra = await run((p, r) => {
            const url = `https://api.github.com/repos/${REPO}/releases/tags/${TAG}`;
            const rel = JSON.parse(Buffer.from(p[url].bytes).toString());
            rel.assets.push({ name: "AgentMux-0.60.55-x64.7z.unsigned", digest: "sha256:" + "1".repeat(64) });
            p[url] = r(200, JSON.stringify(rel));
        });
        expect(extra["github-release"].detail).toContain("AgentMux-0.60.55-x64.7z.unsigned");
    });

    it("a site whose install script or download link is not the release's is wrong", async () => {
        const script = await run((p, r) => (p[`${SITE}/install.sh`] = r(200, "an older script")));
        expect(script["install-and-downloads"]).toEqual({ status: "wrong", detail: "install.sh is not the release's" });
        const link = await run((p, r) => (p[`${SITE}/release.json`] = r(200, JSON.stringify({ version: V, assets: { x: { url: `https://github.com/${REPO}/releases/download/v0.60.54/AgentMux_0.60.54_arm64.dmg` } } }))));
        expect(link["install-and-downloads"].status).toBe("wrong");
    });

    it("a container tag that resolves to another digest, or a cask with another digest, is wrong", async () => {
        const image = await run((p, r) => (p[`https://ghcr.io/v2/agentmuxai/agent-base/manifests/${V}-developer`] = r(200, "", { "docker-content-digest": "sha256:" + "c".repeat(64) })));
        expect(image["container-image"].status).toBe("wrong");
        expect(image["container-image"].detail).toContain(`agent-base-developer:${V}-developer`);
        const cask = await run((p, r) => (p[TAP_CASK] = r(200, `cask "agentmux" do\n  version "${V}"\n  sha256 "${"d".repeat(64)}"\nend\n`)));
        expect(cask.homebrew.status).toBe("wrong");
    });

    it("a channel that cannot be read is unreachable, and a switched-off one is not asked", async () => {
        const get = world((p, r) => (p[TAP_CASK] = r(503)));
        const results = await checkChannels({ tag: TAG, repo: REPO, get, off: { "container-image": "CONTAINER_IMAGE_ENABLED" } });
        expect(results.homebrew).toEqual({ status: "unreachable", detail: "the cask answered 503" });
        expect(results["container-image"]).toEqual({ status: "off", detail: "switched off by CONTAINER_IMAGE_ENABLED" });
        expect(get.calls.some((u) => new URL(u).host === "ghcr.io")).toBe(false);
        expect(failing(results).map(([id]) => id)).toEqual(["homebrew"]);
    });

    it("a container image of a release that is not out yet is behind, not ok", async () => {
        const results = await run((p, r) => (p[`https://api.github.com/repos/${REPO}/releases/tags/${TAG}`] = r(404)));
        expect(results["container-image"].status).toBe("behind");
    });

    it("a site or a cask that names the version before the release is published is wrong, never ok and never a crash", async () => {
        const results = await run((p, r) => (p[`https://api.github.com/repos/${REPO}/releases/tags/${TAG}`] = r(404)));
        expect(results["install-and-downloads"].status).toBe("wrong");
        expect(results.homebrew.status).toBe("wrong");
        expect(results.updater.status).toBe("behind");
        expect(results["linux-repositories"].status).toBe("ok");
    });

    it("a cask is not ok when the release has no manifest or no macOS disk image to check it against", async () => {
        const noManifest = await run((p, r) => (p[`${DL}/AgentMux-${V}-manifest.json`] = r(404)));
        expect(noManifest.homebrew.status).toBe("wrong");
        const noDmg = await run((p) => {
            const m = { ...manifest, files: manifest.files.filter((f) => !f.name.endsWith(".dmg")) };
            p[`${DL}/AgentMux-${V}-manifest.json`] = { status: 200, headers: {}, bytes: Buffer.from(JSON.stringify(m)) };
        });
        expect(noDmg.homebrew.status).toBe("wrong");
    });

    it("a release that lost its envelope or a signature is wrong on the release and the updater", async () => {
        for (const lost of [`AgentMux-${V}-envelope.json`, `AgentMux-${V}-envelope.json.sig`, `AgentMux-${V}-envelope.json.sshsig`]) {
            const results = await run((p, r) => {
                const url = `https://api.github.com/repos/${REPO}/releases/tags/${TAG}`;
                const rel = JSON.parse(Buffer.from(p[url].bytes).toString());
                rel.assets = rel.assets.filter((a) => a.name !== lost);
                p[url] = r(200, JSON.stringify(rel));
            });
            expect(results["github-release"]).toEqual({ status: "wrong", detail: `the release lacks ${lost}` });
            expect(results.updater).toEqual({ status: "wrong", detail: `the release lacks ${lost}` });
        }
    });

    it("reads the release once however many channels ask", async () => {
        const get = world();
        await checkChannels({ tag: TAG, repo: REPO, get });
        expect(get.calls.filter((u) => u.includes("/releases/tags/"))).toHaveLength(1);
        expect(get.calls.filter((u) => u.endsWith("-manifest.json"))).toHaveLength(1);
    });

    it("reads a package list in gzip, and in xz where the xz tool exists", () => {
        expect(decompress("a-primary.xml.gz", gzipSync("<v/>"))).toBe("<v/>");
        expect(() => decompress("a-primary.xml.zst", Buffer.from(""))).toThrow(/neither/);
        const xz = spawnSync("xz", ["-c"], { input: "<v ver='1'/>" });
        if (!xz.error && xz.status === 0) expect(decompress("a-primary.xml.xz", xz.stdout)).toBe("<v ver='1'/>");
    });

    it("an advisory channel is printed but does not stop the release", async () => {
        const get = world((p, r) => (p[TAP_CASK] = r(200, `cask "agentmux" do
  version "0.60.54"
end
`)));
        const results = await checkChannels({ tag: TAG, repo: REPO, get, advisory: ["homebrew"] });
        expect(results.homebrew.status).toBe("behind");
        expect(failing(results)).toEqual([]);
        expect(line("homebrew", results.homebrew)).toContain("[advisory");
        // once it is ok it carries no mark
        const fine = await checkChannels({ tag: TAG, repo: REPO, get: world(), advisory: ["homebrew"] });
        expect(fine.homebrew.advisory).toBeUndefined();
    });

    it("the AUR channel reads the package's version without its release number, and a missing or older package is behind", async () => {
        const aur = (body) => world((p, r) => (p[AUR_INFO] = r(200, JSON.stringify(body))));
        const older = await checkChannels({ tag: TAG, repo: REPO, get: aur({ results: [{ Version: "0.60.54-2" }] }), only: ["aur"] });
        expect(older.aur).toEqual({ status: "behind", detail: "serves 0.60.54, release is 0.60.55" });
        const none = await checkChannels({ tag: TAG, repo: REPO, get: aur({ resultcount: 0, results: [] }), only: ["aur"] });
        expect(none.aur).toEqual({ status: "behind", detail: "serves none, release is 0.60.55" });
        const rebuilt = await checkChannels({ tag: TAG, repo: REPO, get: aur({ results: [{ Version: `${V}-3` }] }), only: ["aur"] });
        expect(rebuilt.aur.status).toBe("ok");
        const down = await checkChannels({ tag: TAG, repo: REPO, get: world((p, r) => (p[AUR_INFO] = r(503))), only: ["aur"], advisory: ["aur"] });
        expect(down.aur).toMatchObject({ status: "unreachable", detail: "the AUR answered 503", advisory: true });
        expect(failing(down)).toEqual([]);
    });

    it("reads only the channels it is asked for", async () => {
        const get = world();
        const results = await checkChannels({ tag: TAG, repo: REPO, get, only: ["github-release"] });
        expect(Object.keys(results)).toEqual(["github-release"]);
        expect(get.calls.some((u) => u.includes("packages.agentmux.ai") || u.includes("ghcr.io"))).toBe(false);
        await expect(checkChannels({ tag: TAG, repo: REPO, get, only: ["no-such"] })).rejects.toThrow(/no such channel/);
    });

    it("highest ignores a Debian revision and compares numbers, not text", () => {
        expect(highest(["0.60.9", "0.60.10-1", "0.60.2"])).toBe("0.60.10-1");
        expect(highest([])).toBeUndefined();
    });
});

describe("waiting for a channel to catch up", () => {
    const pass = (answers) => {
        let i = 0;
        return async () => answers[Math.min(i++, answers.length - 1)];
    };
    const clock = () => {
        let t = 0;
        return { now: () => t, sleep: async (ms) => void (t += ms) };
    };

    it("stops at the first pass with nothing failing", async () => {
        const c = clock();
        const results = await waitForChannels({ pass: pass([{ a: { status: "behind" } }, { a: { status: "ok" } }]), boundMs: 30 * 60_000, intervalMs: 60_000, ...c });
        expect(results.a.status).toBe("ok");
        expect(c.now()).toBe(60_000);
    });

    it("gives up after its bound, with the last answer", async () => {
        const c = clock();
        const results = await waitForChannels({ pass: pass([{ a: { status: "behind", detail: "x" } }]), boundMs: 30 * 60_000, intervalMs: 60_000, ...c });
        expect(results.a.status).toBe("behind");
        expect(c.now()).toBeLessThanOrEqual(30 * 60_000);
    });

    it("asks once when there is no wait", async () => {
        let n = 0;
        await waitForChannels({ pass: async () => (n++, { a: { status: "behind" } }), boundMs: 0 });
        expect(n).toBe(1);
    });
});

describe("the website demo is listed and never stops a release", () => {
    const site = (body, status = 200) => (pages, r) => (pages[`${SITE}/release.json`] = r(status, body));
    const demoOf = async (change) => (await run(change))["website-demo"];

    it("is ok when the site serves this release's demo", async () => {
        expect(await demoOf()).toEqual({ status: "ok", detail: "" });
    });

    it("is behind when the site serves an older demo, and does not fail the run", async () => {
        const results = await run(site(JSON.stringify({ version: V, demo: { version: "0.60.54" }, assets: {} })));
        expect(results["website-demo"]).toEqual({ status: "behind", detail: "serves 0.60.54, release is 0.60.55; this release carries no demo", advisory: true });
        expect(failing(results).map(([id]) => id)).not.toContain("website-demo");
    });

    it("does not call the release demo-less when its manifest holds a demo", async () => {
        const withDemo = JSON.stringify({ ...manifest, files: [...manifest.files, { name: `agentmux-demo-${V}.tar.gz`, size: 1, sha256: "c".repeat(64) }] });
        const r = await demoOf((pages, res) => {
            pages[`${DL}/AgentMux-${V}-manifest.json`] = res(200, withDemo);
            site(JSON.stringify({ version: V, demo: { version: "0.60.54" } }))(pages, res);
        });
        expect(r.detail).toBe("serves 0.60.54, release is 0.60.55");
    });

    it("says so when the site states no demo version", async () => {
        const r = await demoOf(site(JSON.stringify({ version: V, assets: {} })));
        expect(r.status).toBe("behind");
        expect(r.detail).toContain("the site states no demo version");
        expect(r.advisory).toBe(true);
    });

    it("is unreadable, still advisory, when the site's answer cannot be read", async () => {
        for (const change of [site("", 503), site("<html>")]) {
            const results = await run(change);
            expect(results["website-demo"]).toMatchObject({ status: "unreachable", advisory: true });
            expect(failing(results).map(([id]) => id)).not.toContain("website-demo");
        }
    });
});

describe("the website demo when the release cannot be read", () => {
    it("still reports what the site serves", async () => {
        const results = await run((pages, r) => {
            pages[`https://api.github.com/repos/${REPO}/releases/tags/${TAG}`] = r(403, "rate limited");
            pages[`${SITE}/release.json`] = r(200, JSON.stringify({ version: V, demo: { version: "0.60.54" } }));
        });
        expect(results["website-demo"]).toEqual({ status: "behind", detail: "serves 0.60.54, release is 0.60.55", advisory: true });
    });
});

describe("the website demo built between releases", () => {
    it("is named as such, not as a site that states nothing", async () => {
        const results = await run((pages, r) => (pages[`${SITE}/release.json`] = r(200, JSON.stringify({ version: V, demo: { sha256: "d".repeat(64), commit: "abc" } }))));
        expect(results["website-demo"].detail).toContain("serves a demo built between releases");
        expect(results["website-demo"].advisory).toBe(true);
    });
});
