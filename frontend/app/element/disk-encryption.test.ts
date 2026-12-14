// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The plain values behind the disk-encryption notice: what the server's word maps to, the server's
 *  OS as the frontend names it, and the platform's own name for the thing to turn on. */

import { describe, expect, it } from "vitest";

import { asDiskEncryption, diskEncryptionTool, serverPlatform } from "./disk-encryption";

describe("asDiskEncryption", () => {
    it("takes the server's two definite words and calls everything else unknown", () => {
        expect(asDiskEncryption("on")).toBe("on");
        expect(asDiskEncryption("off")).toBe("off");
        expect(asDiskEncryption("unknown")).toBe("unknown");
        expect(asDiskEncryption(undefined)).toBe("unknown");
        expect(asDiskEncryption(null)).toBe("unknown");
        expect(asDiskEncryption("ON")).toBe("unknown");
        expect(asDiskEncryption(1)).toBe("unknown");
    });
});

describe("serverPlatform", () => {
    it("reads srv's operating-system name as the frontend's", () => {
        expect(serverPlatform("windows")).toBe("win32");
        expect(serverPlatform("macos")).toBe("darwin");
        expect(serverPlatform("linux")).toBe("linux");
        expect(serverPlatform("freebsd")).toBeNull();
        expect(serverPlatform(undefined)).toBeNull();
    });
});

describe("diskEncryptionTool", () => {
    it("names each platform's own full-disk encryption", () => {
        expect(diskEncryptionTool("win32")).toBe("BitLocker");
        expect(diskEncryptionTool("darwin")).toBe("FileVault");
        expect(diskEncryptionTool("linux")).toBe("LUKS");
    });
});
