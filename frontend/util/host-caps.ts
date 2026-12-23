// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Host capabilities (`HostCaps`, declared in types/custom.d.ts).
// docs/specs/SPEC_HOST_API_SEAM_2026_09_26.md

/** The CEF desktop host: every capability. */
export const CEF_HOST_CAPS: Readonly<HostCaps> = Object.freeze({
    multiWindow: true,
    tearOff: true,
    nativeBrowserPane: true,
    streamedBrowserPane: false,
    nativeDialogs: true,
    updater: true,
    autostart: true,
    tray: true,
    localCliInstall: true,
    hostLogin: true,
    windowTransparency: true,
    nativeWindowChrome: true,
    nativeFileDrop: true,
    floatingAlwaysOnTop: true,
    hostHealthSignals: true,
});

/** A host with none of the desktop-only capabilities. */
export const NO_HOST_CAPS: Readonly<HostCaps> = Object.freeze({
    multiWindow: false,
    tearOff: false,
    nativeBrowserPane: false,
    streamedBrowserPane: false,
    nativeDialogs: false,
    updater: false,
    autostart: false,
    tray: false,
    localCliInstall: false,
    hostLogin: false,
    windowTransparency: false,
    nativeWindowChrome: false,
    nativeFileDrop: false,
    floatingAlwaysOnTop: false,
    hostHealthSignals: false,
});

/** Does the current host have `cap`? No host at all (window.api not yet set) has nothing. */
export function hostHas(cap: keyof HostCaps): boolean {
    return window.api?.getHostCaps?.()[cap] ?? false;
}

/**
 * Does the current host say it lacks `cap`, as AgentMux Web does? For leaving out what would do nothing there; with no
 * host at all, nothing is left out.
 */
export function hostLacks(cap: keyof HostCaps): boolean {
    return window.api?.getHostCaps?.()[cap] === false;
}

/**
 * The surface this app runs on, for the deep-link registry's `surfaces` (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md
 * R10, R18): the desktop host draws its own window chrome; AgentMux Web, in a browser tab, has no host capability.
 * AgentMux Mobile is another app and never runs this one.
 */
export function hostSurface(): "desktop" | "web" {
    return hostHas("nativeWindowChrome") ? "desktop" : "web";
}
