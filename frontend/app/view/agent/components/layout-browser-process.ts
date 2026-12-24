// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Ending the browser a layout test started: its whole process tree, and waiting until it is gone. On Windows the tree
 * is ended with `taskkill /T /F` from the browser's own PID (the children are found while the browser is still there;
 * once it is dead they cannot be found through it). On macOS and Linux the browser starts in a process group of its
 * own and that group is ended by its id. Only processes this harness started are ever signalled: never by name, never
 * by matching a command line.
 */

import { spawnSync, type ChildProcess, type SpawnOptions } from "node:child_process";

/** Browser processes the harness started and has not yet seen end. */
const live = new Set<ChildProcess>();
let cleanupInstalled = false;

/** Options to spawn a browser in a process group of its own where the OS has them. */
export function browserSpawnOptions(): SpawnOptions {
    return { stdio: ["ignore", "ignore", "pipe"], detached: process.platform !== "win32" };
}

function alive(pid: number): boolean {
    try {
        process.kill(pid, 0);
        return true;
    } catch (e: any) {
        return e?.code === "EPERM";
    }
}

function groupAlive(pid: number): boolean {
    try {
        process.kill(-pid, 0);
        return true;
    } catch (e: any) {
        return e?.code === "EPERM";
    }
}

/** Signal the browser's whole tree now. Never awaited: the exit hooks and the async stop both call it. */
function killTreeNow(child: ChildProcess): void {
    const pid = child.pid;
    if (!pid) return;
    if (process.platform === "win32") {
        spawnSync("taskkill", ["/PID", String(pid), "/T", "/F"], { stdio: "ignore", windowsHide: true });
        return;
    }
    try {
        process.kill(-pid, "SIGKILL");
    } catch {
        // The group may already be gone (or, in a test that spawned without these options, never have been made).
    }
    try {
        if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
    } catch {
        // Already gone.
    }
}

/** Stop any browser still running when this test process exits or is asked to stop. */
function installCleanup(): void {
    if (cleanupInstalled) return;
    cleanupInstalled = true;
    process.on("exit", () => {
        for (const child of live) killTreeNow(child);
        live.clear();
    });
    for (const signal of ["SIGINT", "SIGTERM"] as const) {
        const stop = () => {
            for (const child of [...live]) killTreeNow(child);
            live.clear();
            process.removeListener(signal, stop);
            if (process.listenerCount(signal) === 0) process.kill(process.pid, signal);
        };
        process.on(signal, stop);
    }
}

/** Remember a browser the harness started, so an exit or signal can still end its tree. */
export function trackBrowserProcess(child: ChildProcess): void {
    if (!child.pid) return;
    installCleanup();
    live.add(child);
}

async function waitUntil(done: () => boolean, ms: number): Promise<boolean> {
    const deadline = Date.now() + ms;
    while (!done()) {
        if (Date.now() >= deadline) return false;
        await new Promise((resolve) => setTimeout(resolve, 25));
    }
    return true;
}

/** End the browser's whole process tree, wait until it is gone, and stop tracking it. */
export async function stopBrowserTree(child: ChildProcess): Promise<void> {
    const pid = child.pid;
    if (!pid) {
        live.delete(child);
        return;
    }
    const gone = () =>
        process.platform === "win32"
            ? child.exitCode !== null || child.signalCode !== null || !alive(pid)
            : !groupAlive(pid) && (child.exitCode !== null || child.signalCode !== null);
    killTreeNow(child);
    let done = await waitUntil(gone, 8_000);
    if (!done) {
        killTreeNow(child);
        done = await waitUntil(gone, 2_000);
    }
    live.delete(child);
    if (!done) throw new Error(`the browser process tree started at PID ${pid} did not end`);
}

/** For tests: how many browsers the harness still holds. */
export function liveBrowserCount(): number {
    return live.size;
}
