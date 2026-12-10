// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What a platform driver is: one module per operating system (windows, macos, linux) with these methods, so the core and the
// adapters never name an operating system. The runner calls only these.

/** The methods every driver has, with what each does. Times are milliseconds on the driver's clock (`now`). */
export const DRIVER_METHODS = {
    os: "the operating system, 'windows', 'macos' or 'linux'",
    now: "the clock, in milliseconds, that process start times and every marker are on (the system clock, so they compare directly)",
    sleep: "resolve after n milliseconds",
    hostInfo: "the host entry of the hosts file in, the host as the run file records it out: its id, operating-system build, hardware and display",
    metric: "the name of the memory number this driver reports: private_bytes, physical_footprint or pss",
    quiesce: "check the host is quiet before a run (no other AgentMux or agent process, low load for a while): { ok, reason }",
    prepareCold: "empty the operating system's file cache by the host's own command (a snapshot restore or a reboot step); throws when the host has none",
    spawn: "start a program with a private data folder and environment; returns { pid, startedAt } where startedAt is read from now() just before the call",
    processSnapshot: "every process now: [{ pid, ppid, name, exe, startedAt }]; with { memory: true } each also has privateBytes (the memory metric, or null when unread), so a sample is one read, and may have workingSetBytes, recorded beside it",
    memory: "the memory metric of the given pids: { bytes, byPid, partial } where partial is true when a process could not be read",
    arm: "start whatever watches the screen, before the product is launched, so the watcher's own start-up is never inside a marker; resolve when it is ready. Options: { echo: false } never types into the product (a memory run), { evidenceDir } saves a small picture of the window at each step",
    disarm: "stop that watcher and remove what it left; harmless when it was never armed",
    firstWindow: "resolve with the time the first visible window with a client area appears among the given pids, or null at the timeout",
    firstContent: "resolve with the time that window first shows something other than its first frame (screen capture), or null at the timeout",
    firstEcho: "the third marker, or null: once the window has settled, prove by typing into it that it answers, and resolve with the time it was ready for that input. A driver with t3Rule 'start-screen-complete' types nothing and resolves with the earliest moment from which the window looked as it does at the end of an observation",
    terminate: "end the given pids, children first, and resolve when none is left",
};

/**
 * Methods only some drivers have: `spawnPty({ exe, args, cwd, env })` starts a command-line product in a pseudo-terminal and resolves with
 * `{ pid, startedAt, terminal }` (macOS and Linux; see `pty.mjs`). A run of a command-line product refuses a driver without it.
 */
export const OPTIONAL_METHODS = { spawnPty: "start a command-line product in a pseudo-terminal: { pid, startedAt, terminal }" };

/** Throws with every missing member when `driver` is not complete. Returns it. */
export function assertDriver(driver, name = "driver") {
    if (!driver || typeof driver !== "object") throw new Error(`${name}: not an object`);
    const missing = Object.keys(DRIVER_METHODS).filter((m) => (m === "os" || m === "metric" ? typeof driver[m] !== "string" : typeof driver[m] !== "function"));
    if (missing.length) throw new Error(`${name} lacks: ${missing.join(", ")}`);
    return driver;
}
