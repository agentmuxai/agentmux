// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Which browser layout tests run in
 * (docs/specs/SPEC_LAYOUT_TESTS_HEADLESS_SHELL_2026_10_09.md): never the Chrome
 * app on macOS, where a direct launch gets a Dock tile.
 */

import { spawn, type ChildProcess } from "node:child_process";
import { EventEmitter } from "node:events";
import { mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative, sep } from "node:path";
import { describe, expect, it, vi } from "vitest";
import { findBrowser, measureInBrowser, NO_BROWSER_HINT, type BrowserLookup } from "./layout-browser";
import { answered } from "./layout-browser-cdp";
import {
    browserSignals,
    browserSpawnOptions,
    liveBrowserCount,
    stopBrowserTree,
    stopTrackedBrowsersNow,
    trackBrowserProcess,
} from "./layout-browser-process";

const BROWSER = findBrowser();
if (!BROWSER) console.info(NO_BROWSER_HINT);

const CHROME_APP = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const HOME = "/home/u";
const CACHE = join(HOME, ".cache", "puppeteer", "chrome-headless-shell");

function lookup(over: Partial<BrowserLookup> & { files?: string[]; dirs?: Record<string, string[]> }): BrowserLookup {
    const files = new Set(over.files ?? []);
    return {
        env: { AGENTMUX_LAYOUT_TESTS: "1", ...over.env },
        platform: over.platform ?? "darwin",
        arch: over.arch ?? "arm64",
        home: HOME,
        exists: (p) => files.has(p),
        list: (d) => over.dirs?.[d] ?? [],
    };
}

const shellIn = (version: string, platform = "mac_arm") => ({
    dir: `${platform}-${version}`,
    path: join(CACHE, `${platform}-${version}`, `chrome-headless-shell-${platform}`, "chrome-headless-shell"),
});

describe("findBrowser", () => {
    it("finds no browser unless the run asks for layout tests: AGENTMUX_LAYOUT_TESTS=1, or CI", () => {
        const l = lookup({ platform: "linux", files: ["/usr/bin/google-chrome"] });
        expect(findBrowser({ ...l, env: {} })).toBeNull();
        expect(findBrowser({ ...l, env: { AGENTMUX_TEST_BROWSER: "/usr/bin/google-chrome" } })).toBeNull();
        expect(findBrowser({ ...l, env: { AGENTMUX_LAYOUT_TESTS: "1" } })).toBe("/usr/bin/google-chrome");
        expect(findBrowser({ ...l, env: { CI: "true" } })).toBe("/usr/bin/google-chrome");
    });

    it("takes AGENTMUX_TEST_BROWSER first", () => {
        expect(
            findBrowser(lookup({ env: { AGENTMUX_TEST_BROWSER: "/x/browser" }, files: ["/x/browser", CHROME_APP] }))
        ).toBe("/x/browser");
    });

    it("finds the headless shell on PATH", () => {
        const onPath = join("/opt/bin", "chrome-headless-shell");
        expect(findBrowser(lookup({ env: { PATH: "/opt/bin:/usr/bin" }, files: [onPath] }))).toBe(onPath);
    });

    it("finds the newest headless shell in the Puppeteer cache", () => {
        const old = shellIn("131.0.6778.204");
        const fresh = shellIn("141.0.7390.54");
        const l = lookup({
            files: [old.path, fresh.path],
            dirs: {
                [CACHE]: [old.dir, fresh.dir],
                [join(CACHE, old.dir)]: ["chrome-headless-shell-mac_arm"],
                [join(CACHE, fresh.dir)]: ["chrome-headless-shell-mac_arm"],
            },
        });
        expect(findBrowser(l)).toBe(fresh.path);
    });

    it("takes only a shell built for this OS and architecture", () => {
        const linux = shellIn("150.0.0.1", "linux");
        const mac = shellIn("131.0.6778.204", "mac_arm");
        const l = lookup({
            files: [linux.path, mac.path],
            dirs: {
                [CACHE]: [linux.dir, mac.dir],
                [join(CACHE, linux.dir)]: ["chrome-headless-shell-linux"],
                [join(CACHE, mac.dir)]: ["chrome-headless-shell-mac_arm"],
            },
        });
        expect(findBrowser(l)).toBe(mac.path);
        expect(findBrowser({ ...l, platform: "linux", arch: "x64" })).toBe(linux.path);
        expect(findBrowser({ ...l, platform: "darwin", arch: "x64" })).toBeNull();
    });

    it("on 64-bit Windows takes a win64 build first, else a win32 one (what Puppeteer installs on Windows 10 ARM)", () => {
        const exe = (dir: string, inner: string) => join(CACHE, dir, inner, "chrome-headless-shell.exe");
        const w32 = exe("win32-131.0.6778.204", "chrome-headless-shell-win32");
        const w64 = exe("win64-131.0.6778.204", "chrome-headless-shell-win64");
        const dirs = {
            [CACHE]: ["win32-131.0.6778.204", "win64-131.0.6778.204"],
            [join(CACHE, "win32-131.0.6778.204")]: ["chrome-headless-shell-win32"],
            [join(CACHE, "win64-131.0.6778.204")]: ["chrome-headless-shell-win64"],
        };
        expect(findBrowser(lookup({ platform: "win32", arch: "arm64", files: [w32], dirs }))).toBe(w32);
        expect(findBrowser(lookup({ platform: "win32", arch: "x64", files: [w32, w64], dirs }))).toBe(w64);
    });

    it("searches the default cache too when PUPPETEER_CACHE_DIR points elsewhere", () => {
        const mac = shellIn("131.0.6778.204");
        const l = lookup({
            env: { PUPPETEER_CACHE_DIR: "/custom/cache" },
            files: [mac.path],
            dirs: { [CACHE]: [mac.dir], [join(CACHE, mac.dir)]: ["chrome-headless-shell-mac_arm"] },
        });
        expect(findBrowser(l)).toBe(mac.path);
    });

    it("the install hint puts the shell where the lookup searches", () => {
        expect(NO_BROWSER_HINT).toContain("--path ~/.cache/puppeteer");
    });

    it("never launches the Chrome app on macOS: no shell means skip", () => {
        expect(findBrowser(lookup({ platform: "darwin", files: [CHROME_APP] }))).toBeNull();
    });

    it("in CI, no browser is a failure, not a skip", () => {
        expect(() => findBrowser(lookup({ env: { CI: "true" }, platform: "linux" }))).toThrow(/no headless browser/);
    });

    it("falls back to an installed Chrome elsewhere (CI's Linux runner)", () => {
        expect(findBrowser(lookup({ platform: "linux", files: ["/usr/bin/google-chrome"] }))).toBe(
            "/usr/bin/google-chrome"
        );
    });

    it("finds google-chrome-stable on Linux", () => {
        expect(findBrowser(lookup({ platform: "linux", files: ["/usr/bin/google-chrome-stable"] }))).toBe(
            "/usr/bin/google-chrome-stable"
        );
    });
});

describe("layout test skip guard", () => {
    const FRONTEND = join(__dirname, "..", "..", "..", "..");
    const layoutTests = (dir: string, out: string[] = []): string[] => {
        for (const name of readdirSync(dir)) {
            const path = join(dir, name);
            if (statSync(path).isDirectory()) {
                if (name !== "node_modules") layoutTests(path, out);
            } else if (/\.layout\.test\.(ts|tsx)$/.test(name)) out.push(path);
        }
        return out;
    };

    it("has no early return when no browser is found, and uses describe.skipIf(!BROWSER)", () => {
        const files = layoutTests(FRONTEND);
        expect(files.length).toBeGreaterThan(40);
        const offenders: string[] = [];
        for (const file of files) {
            const text = readFileSync(file, "utf8");
            const rel = relative(FRONTEND, file).split(sep).join("/");
            if (/if\s*\([^)]*!\s*(?:BROWSER|findBrowser\s*\(\s*\))[^)]*\)\s*(?:\{\s*)?return\b/.test(text)) {
                offenders.push(`${rel}: returns early instead of skipping`);
            }
            if (/findBrowser\s*\(/.test(text) && !/skipIf\(!BROWSER\)/.test(text)) {
                offenders.push(`${rel}: uses findBrowser without describe.skipIf(!BROWSER)`);
            }
            if (/findBrowser\s*\(/.test(text) && !/console\.info\(NO_BROWSER_HINT\)/.test(text)) {
                offenders.push(`${rel}: skips without saying how to run it (console.info(NO_BROWSER_HINT))`);
            }
        }
        expect(offenders).toEqual([]);
    });
});

const pidAlive = (pid: number): boolean => {
    try {
        process.kill(pid, 0);
        return true;
    } catch (e: any) {
        return e?.code === "EPERM";
    }
};

describe("ending a browser's process tree", () => {
    it(
        "ends the browser and the processes it started, by PID, and waits until both are gone",
        async () => {
            const dir = mkdtempSync(join(tmpdir(), "agentmux-tree-"));
            const pidFile = join(dir, "child.pid");
            const script = join(dir, "parent.cjs");
            writeFileSync(
                script,
                `const { spawn } = require("node:child_process");
const fs = require("node:fs");
const child = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], { stdio: "ignore" });
fs.writeFileSync(${JSON.stringify(pidFile)}, String(child.pid));
setInterval(() => {}, 1000);`
            );
            const parent = spawn(process.execPath, [script], browserSpawnOptions());
            trackBrowserProcess(parent);
            try {
                let text = "";
                for (let i = 0; i < 100 && !text; i++) {
                    await new Promise((resolve) => setTimeout(resolve, 25));
                    try {
                        text = readFileSync(pidFile, "utf8").trim();
                    } catch {
                        // The child writes its PID after it starts.
                    }
                }
                expect(text).not.toBe("");
                const childPid = Number(text);
                expect(parent.pid).toBeGreaterThan(0);
                expect(pidAlive(parent.pid!)).toBe(true);
                expect(pidAlive(childPid)).toBe(true);
                await stopBrowserTree(parent);
                expect(pidAlive(parent.pid!)).toBe(false);
                expect(pidAlive(childPid)).toBe(false);
                expect(liveBrowserCount()).toBe(0);
            } finally {
                await stopBrowserTree(parent).catch(() => {});
                rmSync(dir, { recursive: true, force: true });
            }
        },
        20_000
    );
});

const WIN = process.platform === "win32";

function fakeChild(pid: number): ChildProcess {
    const child = new EventEmitter() as unknown as ChildProcess;
    (child as any).pid = pid;
    (child as any).exitCode = null;
    (child as any).signalCode = null;
    return child;
}

describe("only signalling processes the harness started", () => {
    it("does not signal a child that ended by itself on Windows, and signals its group once on macOS/Linux; the exit hook adds none", async () => {
        const taskkill = vi.spyOn(browserSignals, "taskkill").mockImplementation(() => {});
        const kill = vi.spyOn(browserSignals, "kill").mockImplementation(() => {});
        vi.spyOn(browserSignals, "probe").mockReturnValue(false);
        const child = fakeChild(99999991);
        try {
            trackBrowserProcess(child);
            (child as any).exitCode = 0;
            child.emit("exit", 0, null);
            expect(liveBrowserCount()).toBe(0);
            expect(taskkill).not.toHaveBeenCalled();
            expect(kill.mock.calls).toEqual(WIN ? [] : [[-99999991, "SIGKILL"]]);
            await stopBrowserTree(child);
            stopTrackedBrowsersNow();
            expect(taskkill).not.toHaveBeenCalled();
            expect(kill.mock.calls.length).toBe(WIN ? 0 : 1);
        } finally {
            vi.restoreAllMocks();
        }
    });

    it("does not taskkill a child whose end is already known, and a stop on it signals at most its group once", async () => {
        const taskkill = vi.spyOn(browserSignals, "taskkill").mockImplementation(() => {});
        const kill = vi.spyOn(browserSignals, "kill").mockImplementation(() => {});
        vi.spyOn(browserSignals, "probe").mockReturnValue(false);
        const child = fakeChild(99999992);
        (child as any).exitCode = 0; // The exit is known, even before its exit event arrives.
        try {
            trackBrowserProcess(child);
            await stopBrowserTree(child);
            await stopBrowserTree(child);
            stopTrackedBrowsersNow();
            expect(liveBrowserCount()).toBe(0);
            expect(taskkill).not.toHaveBeenCalled();
            expect(kill.mock.calls).toEqual(WIN ? [] : [[-99999992, "SIGKILL"]]);
        } finally {
            vi.restoreAllMocks();
        }
    });

    it("does nothing on a second stop of the same child", async () => {
        const taskkill = vi.spyOn(browserSignals, "taskkill").mockImplementation(() => {});
        let child!: ChildProcess;
        const kill = vi.spyOn(browserSignals, "kill").mockImplementation((pid, signal) => {
            if (signal === "SIGKILL" && pid < 0) {
                (child as any).signalCode = "SIGKILL";
                queueMicrotask(() => child.emit("exit", null, "SIGKILL"));
            }
        });
        vi.spyOn(browserSignals, "probe").mockReturnValue(false);
        child = fakeChild(99999993);
        try {
            trackBrowserProcess(child);
            await stopBrowserTree(child);
            const afterFirst = taskkill.mock.calls.length + kill.mock.calls.length;
            expect(afterFirst).toBe(1);
            await stopBrowserTree(child);
            stopTrackedBrowsersNow();
            expect(taskkill.mock.calls.length + kill.mock.calls.length).toBe(afterFirst);
        } finally {
            await Promise.resolve();
            vi.restoreAllMocks();
        }
    });
});

describe("measureInBrowser", () => {
    it("says a browser that cannot start did not listen, with what it printed", async () => {
        // Node as the "browser": it rejects the first switch and exits, so the start never reaches a port. Any
        // program that fails to start behaves the same, and its stderr is what says why.
        await expect(
            measureInBrowser(process.execPath, "<!doctype html><html></html>", { width: 200, height: 200, timeoutMs: 5000 })
        ).rejects.toThrow(/the browser exited before it listened:[\s\S]*--headless=new/);
    });
});

describe.skipIf(!BROWSER)("measuring a page in a browser", () => {
    it(
        "waits for a result the page writes after its first frames",
        async () => {
            // The flake this pins: a page whose measurements come from a ResizeObserver or a frame callback writes
            // `#result` after load, and a DOM dump taken at load misses it.
            const page = `<!doctype html><html><body><script>
                requestAnimationFrame(() => {
                    const pre = document.createElement("pre");
                    pre.id = "result";
                    pre.textContent = JSON.stringify({ written: "after the first frame" });
                    document.body.appendChild(pre);
                });
            </script></body></html>`;
            const r = await measureInBrowser<{ written: string }>(BROWSER!, page, { width: 200, height: 200 });
            expect(r.written).toBe("after the first frame");
        }
    );

    it(
        "fails with the page it could not measure, not a retry",
        async () => {
            // The budget must cover the page's readiness as well as the wait for a result that never comes: a
            // budget spent before the wait makes the helper answer "the browser did not answer within N ms" instead
            // of the page's own reason (Kanban #49713).
            await expect(
                measureInBrowser(BROWSER!, "<!doctype html><html><body>nothing measured here</body></html>", {
                    width: 200,
                    height: 200,
                    timeoutMs: 6000,
                })
            ).rejects.toThrow(/the page produced no measurements:[\s\S]*the page's DOM ends with:[\s\S]*nothing measured here/);
        }
    );

    it(
        "a page whose renderer never answers rejects at the deadline",
        async () => {
            // The bug this pins: a fixture that blocks its own renderer (a nonterminating script) cannot answer
            // the readiness evaluate, so an unbounded wait left the browser and its profile behind until the test
            // runner gave up. The measurement deadline must reject, and the cleanup must still run.
            const failed = await measureInBrowser(
                BROWSER!,
                "<!doctype html><html><body><script>while (true) {}</script></body></html>",
                { width: 200, height: 200, timeoutMs: 4000 }
            ).catch((e: Error) => e);
            // The limit it names is what was left of this test's own, not some longer default. The clock is not
            // read: how long the browser takes to start is not part of the limit.
            const waited = /did not answer within (\d+) ms/.exec((failed as Error).message)?.[1];
            expect(Number(waited)).toBeLessThanOrEqual(4000);
            expect(liveBrowserCount()).toBe(0);
        }
    );
});

describe("the limits on a test that starts a browser", () => {
    it("is given longer than the helpers wait for the browser, without asking", ({ task }) => {
        expect(task.timeout).toBeGreaterThan(60_000);
    });

    it("fails with the command's name when the browser never answers it", async () => {
        const silent = answered(() => new Promise(() => {}), 20);
        await expect(silent("Runtime.evaluate")).rejects.toThrow("did not answer Runtime.evaluate within 20 ms");
    });
});
