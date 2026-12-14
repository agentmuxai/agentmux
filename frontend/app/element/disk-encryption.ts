// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What this computer's disk encryption is, as plain values: the type, the
// platform's own tool name, and the read. Kept apart from the notice component
// so the words and the mapping are tested without a browser.

import { authHeaders } from "@/app/store/auth-headers";
import { getWebServerEndpoint } from "@/util/endpoints";

/** What the system says about the volume holding AgentMux's data. */
export type DiskEncryption = "on" | "off" | "unknown";

/** The state and the operating system the server that answered runs on (`null` when it did not say). */
export interface DiskEncryptionReading {
    state: DiskEncryption;
    platform: NodeJS.Platform | null;
}

/** The value srv sent, or `unknown` for anything else (a page that could not ask). */
export function asDiskEncryption(value: unknown): DiskEncryption {
    return value === "on" || value === "off" ? value : "unknown";
}

/** srv's `std::env::consts::OS` as the platform name the frontend uses. */
export function serverPlatform(value: unknown): NodeJS.Platform | null {
    if (value === "windows") return "win32";
    if (value === "macos") return "darwin";
    if (value === "linux") return "linux";
    return null;
}

/** The tool a platform's full-disk encryption is turned on with, by its own name. */
export function diskEncryptionTool(platform: NodeJS.Platform): string {
    if (platform === "win32") return "BitLocker";
    if (platform === "darwin") return "FileVault";
    return "LUKS";
}

/** One read per notice; it is a system call on the server, not a poll. */
export async function readDiskEncryption(): Promise<DiskEncryptionReading> {
    try {
        const res = await fetch(`${getWebServerEndpoint()}/api/v1/app/disk-encryption`, { headers: authHeaders() });
        if (!res.ok) return { state: "unknown", platform: null };
        const body = (await res.json()) as { state?: unknown; platform?: unknown };
        return { state: asDiskEncryption(body.state), platform: serverPlatform(body.platform) };
    } catch {
        return { state: "unknown", platform: null };
    }
}
