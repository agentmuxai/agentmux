// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Whether sounds are on. `notify:sounds:enabled` decides when the person has set it. Unset, the build decides: on in an
 * installed build, off in a source-tree (`task dev`) build. A test or lab starts extra instances beside the installed
 * one, each its own process with its own audio device, and the operating system mixes what they all play: a person
 * listening to a machine they are not at (a remote session) hears the sum. A dev instance is silent until someone
 * turns its sounds on in its own settings. Every gate asks `soundsOn()`; nothing else reads the key.
 */
import { getSettingsKeyAtom } from "@/app/store/global";

export const SOUNDS_MASTER_KEY = "notify:sounds:enabled";

/** The pure rule, for the tests and for a view that holds the setting already. */
export function soundsMasterValue(setting: boolean | undefined, devBuild: boolean): boolean {
    return typeof setting === "boolean" ? setting : !devBuild;
}

/**
 * Whether the host says this is a source-tree build (a cached value there). Asked of the bridge directly: this module
 * stays below the store layer, which the sound service is loaded before.
 */
function devBuild(): boolean {
    try {
        return typeof window !== "undefined" && window.api?.getIsDev?.() === true;
    } catch {
        // The host cannot say (a test, a page that has not finished starting): not a dev build.
        return false;
    }
}

/** Reactive: reads the settings atom, so a computation that calls it follows the toggle. */
export function soundsOn(): boolean {
    return soundsMasterValue(getSettingsKeyAtom(SOUNDS_MASTER_KEY)(), devBuild());
}

/** For a view that already holds the setting's value (the settings section). */
export function soundsOnFor(setting: boolean | undefined): boolean {
    return soundsMasterValue(setting, devBuild());
}
