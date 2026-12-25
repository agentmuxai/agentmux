// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Ending the browser a layout test started: its whole process tree, and waiting until it is gone. On Windows the tree
 * is ended with `taskkill /T /F` from the browser's own PID while the browser is still running (once the browser is dead
 * its children cannot be found through it). On macOS and Linux the browser starts in a process group of its own and
 * that group is ended by its id. Only processes this harness started are ever signalled: never by name, never by
 * matching a command line.
 *
 * Once a child is known to have ended, its PID is never signalled again: Windows may have given the number to another
 * program. A Windows browser that crashes by itself can therefore still leave a page behind; that is the smaller harm.
 */

import { spawnSync, type ChildProcess, type SpawnOptions } from "node:child_process";

interface BrowserEntry {
    child: ChildProcess;
    pid: number;
    /** On macOS/Linux the process group has been signalled once; it is never signalled again. */
    groupSignalled: boolean;
}

/** Browser processes the harness started and has not yet seen end. */
const live = new Map<ChildProcess, BrowserEntry>();
/** Children already ended or stopped: a second stop signals nothing. */
const finished = new WeakSet<ChildProcess>();
const inFlight = new Map<ChildProcess, Promise<void>>();
let cleanupInstalled = false;

/** The OS calls that end a tree or ask about a PID; tests spy on these instead of signalling a real tree. */
export const browserSignals = {
    kill(pid: number, signal: NodeJS.Signals | 0): void {
        process.kill(pid, signal);
    },
    probe(pid: number): boolean {
        try {
            process.kill(pid, 0);
            return true;
        } catch (e: any) {
            return e?.code === "EPERM";
        }
    },
    taskkill(pid: number): void {
        spawnSync("taskkill", ["/PID", String(pid), "/T", "/F"], { stdio: "ignore", windowsHide: true });
    },
};

/** Options to spawn a browser in a process group of its own where the OS has them. */
export function browserSpawnOptions(): SpawnOptions {
    return { stdio: ["ignore", "ignore", "pipe"], detached: process.platform !== "win32" };
}

const ended = (child: ChildProcess): boolean => child.exitCode !== null || child.signalCode !== null;

/** Signal the browser's group on macOS/Linux, once: after the browser has ended, or when stopping it. */
function killGroupOnce(entry: BrowserEntry): void {
    if (entry.groupSignalled) return;
    entry.groupSignalled = true;
    try {
        browserSignals.kill(-entry.pid, "SIGKILL");
    } catch {
        // The group is already empty (or the child ended and was never in one of its own).
    }
}

/** Signal the browser's whole tree now. Never awaited: the exit hooks and the async stop both call it. */
function killTreeNow(entry: BrowserEntry): void {
    if (finished.has(entry.child)) return;
    if (process.platform === "win32") {
        if (!ended(entry.child)) browserSignals.taskkill(entry.pid);
        return;
    }
    killGroupOnce(entry);
}

/** Stop any browser still running when this test process exits or is asked to stop. */
function installCleanup(): void {
    if (cleanupInstalled) return;
    cleanupInstalled = true;
    process.on("exit", stopTrackedBrowsersNow);
    for (const signal of ["SIGINT", "SIGTERM"] as const) {
        const stop = () => {
            stopTrackedBrowsersNow();
            process.removeListener(signal, stop);
            if (process.listenerCount(signal) === 0) process.kill(process.pid, signal);
        };
        process.on(signal, stop);
    }
}

/** Kill every browser still tracked (also what the exit and signal hooks call; exported so a test can run it). */
export function stopTrackedBrowsersNow(): void {
    for (const entry of [...live.values()]) {
        killTreeNow(entry);
        finished.add(entry.child);
    }
    live.clear();
}

/** Remember a browser the harness started, so an exit or signal can still end its tree. */
export function trackBrowserProcess(child: ChildProcess): void {
    if (!child.pid || live.has(child) || finished.has(child)) return;
    installCleanup();
    const entry: BrowserEntry = { child, pid: child.pid, groupSignalled: false };
    live.set(child, entry);
    child.once("exit", () => {
        live.delete(child);
        // The browser ended by itself (or was just ended): on macOS/Linux let go of what is left of its group once.
        if (process.platform !== "win32") killGroupOnce(entry);
        finished.add(child);
    });
}

async function waitUntil(done: () => boolean, ms: number): Promise<boolean> {
    const deadline = Date.now() + ms;
    while (!done()) {
        if (Date.now() >= deadline) return false;
        await new Promise((resolve) => setTimeout(resolve, 25));
    }
    return true;
}

async function finishStop(entry: BrowserEntry): Promise<void> {
    const { child, pid } = entry;
    if (ended(child)) {
        live.delete(child);
        if (process.platform !== "win32") killGroupOnce(entry);
        return;
    }
    killTreeNow(entry);
    const gone = () =>
        process.platform === "win32"
            ? child.exitCode !== null || child.signalCode !== null || !browserSignals.probe(pid)
            : !browserSignals.probe(-pid) && (child.exitCode !== null || child.signalCode !== null);
    const done = await waitUntil(gone, 10_000);
    live.delete(child);
    if (!done) throw new Error(`the browser process tree started at PID ${pid} did not end`);
}

/** End the browser's whole process tree, wait until it is gone, and stop tracking it. A second call does nothing. */
export async function stopBrowserTree(child: ChildProcess): Promise<void> {
    const flight = inFlight.get(child);
    if (flight) return flight;
    if (finished.has(child) || !child.pid || !live.has(child)) return;
    const entry = live.get(child)!;
    const stopping = finishStop(entry).finally(() => {
        inFlight.delete(child);
        finished.add(child);
    });
    inFlight.set(child, stopping);
    return stopping;
}

/** For tests: how many browsers the harness still holds. */
export function liveBrowserCount(): number {
    return live.size;
}
