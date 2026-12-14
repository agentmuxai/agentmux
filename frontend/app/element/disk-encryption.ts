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

/** The value srv sent, or `unknown` for anything else (a page that could not ask). */
export function asDiskEncryption(value: unknown): DiskEncryption {
    return value === "on" || value === "off" ? value : "unknown";
}

/** The tool this platform's full-disk encryption is turned on with, by its own name. */
export function diskEncryptionTool(platform: NodeJS.Platform): string {
    if (platform === "win32") return "BitLocker";
    if (platform === "darwin") return "FileVault";
    return "LUKS";
}

/** One read per notice; it is a system call on the server, not a poll. */
export async function readDiskEncryption(): Promise<DiskEncryption> {
    try {
        const res = await fetch(`${getWebServerEndpoint()}/api/v1/app/disk-encryption`, { headers: authHeaders() });
        if (!res.ok) return "unknown";
        const body = (await res.json()) as { state?: unknown };
        return asDiskEncryption(body.state);
    } catch {
        return "unknown";
    }
}
