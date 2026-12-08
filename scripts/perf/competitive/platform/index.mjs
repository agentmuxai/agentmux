// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The driver of an operating system, by the name the hosts file uses. Loaded on demand: a host never reads another system's driver.

const DRIVERS = {
    windows: async () => (await import("./windows.mjs")).createWindowsDriver(),
    macos: async () => (await import("./macos.mjs")).createMacosDriver(),
    linux: async () => (await import("./linux.mjs")).createLinuxDriver(),
};

/** The operating systems that have a driver. */
export const SUPPORTED = Object.keys(DRIVERS);

/** The `process.platform` of each operating system, to check the hosts file against the machine the run is on. */
export const PLATFORM_OF = { windows: "win32", macos: "darwin", linux: "linux" };

export async function createDriver(os) {
    if (!DRIVERS[os]) throw new Error(`the ${os} driver is not built yet; only ${SUPPORTED.join(" and ")} can be checked`);
    return DRIVERS[os]();
}
