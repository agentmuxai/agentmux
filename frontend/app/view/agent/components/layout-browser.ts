// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Measuring a page in a real headless browser, for layout tests jsdom can't do
 * (it has no layout). Used by `*.layout.test.tsx`.
 *
 * The page writes its measurements as JSON into `<pre id="result">`, and the
 * browser stays open until that element appears: a page may write it after its
 * first frames (a ResizeObserver), and a DOM dump taken at load would race it.
 * A run that writes nothing fails with what the browser said on stderr, its exit
 * code, and the page's own DOM, so a browser that never started is told apart
 * from a page that never measured.
 */

import type { ChildProcess } from "node:child_process";
import { existsSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";

import { connectPage, evaluate, sleep, startBrowser, waitForDrawnPage, waitForResult, type Send } from "./layout-browser-cdp";
import { stopBrowserTree } from "./layout-browser-process";

/** What browser lookup can see; the real machine by default, a fake in tests. */
export interface BrowserLookup {
    env: Record<string, string | undefined>;
    platform: NodeJS.Platform;
    arch: string;
    home: string;
    exists: (path: string) => boolean;
    /** Entries of a directory, or [] when it doesn't exist. */
    list: (dir: string) => string[];
}

const realLookup = (): BrowserLookup => ({
    env: process.env,
    platform: process.platform,
    arch: process.arch,
    home: homedir(),
    exists: existsSync,
    list: (dir) => {
        try {
            return readdirSync(dir);
        } catch {
            return [];
        }
    },
});

/** Compare "131.0.6778.204"-style versions, newest first. */
const newestFirst = (a: string, b: string): number => {
    const pa = a.split(".").map(Number);
    const pb = b.split(".").map(Number);
    for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
        const d = (pb[i] ?? 0) - (pa[i] ?? 0);
        if (d !== 0) return d;
    }
    return 0;
};

/** Puppeteer's names for this host's platform, as in its cache's
 *  `<platform>-<version>` folders, best first. Windows takes either build:
 *  Puppeteer installs `win32` on some 64-bit hosts (Windows 10 on ARM), and a
 *  32-bit build runs on them all. */
function puppeteerPlatforms(l: BrowserLookup): string[] {
    if (l.platform === "darwin") return [l.arch === "arm64" ? "mac_arm" : "mac"];
    if (l.platform === "linux") return [l.arch === "arm64" ? "linux_arm" : "linux"];
    if (l.platform === "win32") return l.arch === "ia32" ? ["win32"] : ["win64", "win32"];
    return [];
}

/** Chrome's headless shell, on PATH or in the Puppeteer cache (newest build
 *  for this OS and architecture first: a cache can hold others'). */
function findHeadlessShell(l: BrowserLookup): string | null {
    const exe = l.platform === "win32" ? "chrome-headless-shell.exe" : "chrome-headless-shell";
    const sep = l.platform === "win32" ? ";" : ":";
    for (const dir of (l.env.PATH ?? "").split(sep).filter(Boolean)) {
        if (l.exists(join(dir, exe))) return join(dir, exe);
    }
    // The configured cache, then the default the install hint uses.
    const roots = [
        ...new Set([l.env.PUPPETEER_CACHE_DIR, join(l.home, ".cache", "puppeteer")].filter(Boolean)),
    ] as string[];
    const hosts = puppeteerPlatforms(l);
    for (const root of roots) {
        const cache = join(root, "chrome-headless-shell");
        const builds = hosts.flatMap((host) =>
            l
                .list(cache)
                .filter((name) => name.startsWith(`${host}-`))
                .map((name) => ({ name, version: name.slice(host.length + 1) }))
                .sort((a, b) => newestFirst(a.version, b.version))
        );
        for (const { name } of builds) {
            for (const inner of l.list(join(cache, name))) {
                const candidate = join(cache, name, inner, exe);
                if (l.exists(candidate)) return candidate;
            }
        }
    }
    return null;
}

/** Why layout tests skip: the run did not ask for them, or the machine has no usable browser. */
export const NO_BROWSER_HINT =
    "layout tests skipped: they start a headless browser only when asked (AGENTMUX_LAYOUT_TESTS=1; CI does). " +
    "If you asked, there is no headless browser: install Chrome's headless shell with " +
    "`npx @puppeteer/browsers install chrome-headless-shell@stable --path ~/.cache/puppeteer`, or set AGENTMUX_TEST_BROWSER.";

/**
 * The browser layout tests run in, or null (they then skip). Null unless the run asked for them, with
 * `AGENTMUX_LAYOUT_TESTS=1` or by being CI: an ordinary test run starts no browser on the machine it is on.
 * Asked, it looks in order for: `AGENTMUX_TEST_BROWSER`; Chrome's headless shell, which has no app bundle and
 * so never gets a Dock tile; then, anywhere but macOS, an installed Chrome or
 * Edge. On macOS the Chrome app is never launched: a direct launch with its
 * own profile gets a Dock tile and is kept in the Dock's recent apps
 * (docs/specs/SPEC_LAYOUT_TESTS_HEADLESS_SHELL_2026_10_09.md). In CI
 * (`CI=true`) a missing browser throws instead of returning null: the layout
 * tests must not quietly pass or skip in CI.
 */
export function findBrowser(lookup: BrowserLookup = realLookup()): string | null {
    if (lookup.env.CI !== "true" && lookup.env.AGENTMUX_LAYOUT_TESTS !== "1") return null;
    const forced = lookup.env.AGENTMUX_TEST_BROWSER;
    if (forced && lookup.exists(forced)) return forced;
    const shell = findHeadlessShell(lookup);
    if (shell) return shell;
    if (lookup.platform !== "darwin") {
        const apps = [
            "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
            "C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe",
            "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
            "C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe",
            "/usr/bin/google-chrome",
            "/usr/bin/google-chrome-stable",
            "/usr/bin/chromium",
            "/usr/bin/chromium-browser",
        ];
        const found = apps.find((c) => lookup.exists(c));
        if (found) return found;
    }
    if (lookup.env.CI === "true") {
        throw new Error(`${NO_BROWSER_HINT} In CI, a missing browser is a failure, not a skip.`);
    }
    return null;
}

/** What a failed measurement can say: what the browser did, its stderr, and the page it did not measure. */
async function failureReason(send: Send | undefined, child: ChildProcess, stderr: () => string): Promise<string> {
    const parts: string[] = [];
    if (child.exitCode !== null) parts.push(`the browser exited with code ${child.exitCode}`);
    else if (child.signalCode) parts.push(`the browser was killed by ${child.signalCode}`);
    const err = stderr().trim();
    if (err) parts.push(`its stderr:\n${err.slice(-1500)}`);
    if (send) {
        try {
            const dom = await Promise.race([
                evaluate<string>(send, "document.documentElement.outerHTML"),
                sleep(1000).then(() => null),
            ]);
            if (dom) parts.push(`the page's DOM ends with:\n${dom.slice(-1500)}`);
        } catch {
            // The page is gone; what the browser said is all there is.
        }
    }
    return parts.length ? parts.join("\n") : "the browser and the page said nothing";
}

/** `p`, or a rejection that says why the browser stopped answering, after `ms`. */
async function withTimeout<T>(p: Promise<T>, ms: number, reason: () => Promise<string>): Promise<T> {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const timeout = new Promise<never>((_, reject) => {
        timer = setTimeout(() => {
            void reason().then((why) => reject(new Error(`the browser did not answer within ${ms} ms:\n${why}`)));
        }, ms);
    });
    try {
        return await Promise.race([p, timeout]);
    } finally {
        clearTimeout(timer);
    }
}

/**
 * How long one launch may take to print its DevTools port. It is not drawn from
 * a measurement's `timeoutMs`: a test that wants a short limit on the page must
 * not cut off a browser that is only slow to start on a busy runner.
 */
const START_MS = 25_000;

/**
 * Load `html` (a whole document whose script fills `<pre id="result">`) in
 * `browser` and return the parsed result, waiting for the page to write it.
 * `timeoutMs` is one budget for reading the page, counted from when the browser
 * listens: the page's readiness and its answer both draw on it, so a fixture
 * that blocks its renderer fails by this deadline (and the `finally` below still
 * stops the browser) instead of leaving the test runner to give up on its own.
 *
 * A browser that does not start listening within `START_MS` is stopped and
 * started once more on a fresh profile: two layout tests in one shard can start
 * a browser each, and under that contention Chrome has been seen to hang before
 * printing its DevTools port (the CI shard-2 flake, Kanban #49705). A browser
 * that exits is not retried: what it printed is the answer, once.
 */
export async function measureInBrowser<T>(
    browser: string,
    html: string,
    opts: { width: number; height: number; timeoutMs?: number }
): Promise<T> {
    const dir = mkdtempSync(join(tmpdir(), "agentmux-layout-"));
    const file = join(dir, "fixture.html");
    writeFileSync(file, html);
    const timeoutMs = opts.timeoutMs ?? 60_000;
    let child!: ChildProcess;
    let stderr!: () => string;
    let devtoolsPort = 0;
    for (let attempt = 1; ; attempt++) {
        const handle = startBrowser(
            browser,
            file,
            join(dir, `attempt-${attempt}`),
            opts,
            START_MS,
            ["--hide-scrollbars"]
        );
        try {
            devtoolsPort = await handle.port;
            child = handle.child;
            stderr = handle.stderr;
            break;
        } catch (e) {
            await stopBrowserTree(handle.child);
            const hung = /did not start listening/.test((e as Error).message);
            if (!hung || attempt >= 2) {
                throw new Error(`could not start measuring the page: ${(e as Error).message}\n${await failureReason(undefined, handle.child, handle.stderr)}`);
            }
            await sleep(250);
        }
    }
    const deadline = Date.now() + timeoutMs;
    const remaining = () => Math.max(1, deadline - Date.now());
    let close: (() => void) | undefined;
    try {
        let conn;
        try {
            conn = await connectPage(devtoolsPort, remaining());
        } catch (e) {
            // The browser never reached a page: its own exit code and stderr are the answer.
            throw new Error(`could not start measuring the page: ${(e as Error).message}\n${await failureReason(undefined, child, stderr)}`);
        }
        close = conn.close;
        // Readiness is bounded too: a page whose renderer never answers (a nonterminating script) must reject
        // by the deadline, not wait on a protocol reply that cannot come.
        await withTimeout(waitForDrawnPage(conn.send), remaining(), () => failureReason(conn.send, child, stderr));
        const text = await withTimeout(
            waitForResult(conn.send, remaining()),
            remaining() + 5_000,
            () => failureReason(conn.send, child, stderr)
        );
        if (text === null) {
            throw new Error(`the page produced no measurements:\n${await failureReason(conn.send, child, stderr)}`);
        }
        try {
            return JSON.parse(text) as T;
        } catch (e) {
            throw new Error(`the page's measurements are not JSON (${(e as Error).message}):\n${text.slice(0, 1500)}`);
        }
    } finally {
        close?.();
        try {
            await stopBrowserTree(child);
        } finally {
            try {
                rmSync(dir, { recursive: true, force: true });
            } catch {
                // the profile can still be locked for a moment on Windows
            }
        }
    }
}
