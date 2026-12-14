// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The disk-encryption notice: a warning when it is off (naming the answering server's tool), one
 *  line when it is on, and it says it could not tell. Never a dialog. */

import { cleanup, render, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ state: "off" as "on" | "off" | "unknown", platform: "windows" as string | null }));

vi.mock("@/app/element/disk-encryption", async (importOriginal) => {
    const actual = await importOriginal<typeof import("./disk-encryption")>();
    return {
        ...actual,
        readDiskEncryption: async () => ({
            state: h.state,
            platform: actual.serverPlatform(h.platform),
        }),
    };
});

import { DiskEncryptionLine, DiskEncryptionNotice } from "./disk-encryption-notice";
import { setPlatform } from "@/util/platformutil";

afterEach(() => {
    cleanup();
    setPlatform("darwin");
});

describe("DiskEncryptionNotice", () => {
    it("warns, in a notice and not a dialog, when the disk is not encrypted", async () => {
        h.state = "off";
        h.platform = "windows";
        const { container } = render(() => <DiskEncryptionNotice />);
        await waitFor(() => expect(container.textContent).toContain("Disk encryption is off"));
        expect(container.textContent).toContain("BitLocker");
        expect(container.querySelector(".ui-notice--warning")).not.toBeNull();
        expect(container.querySelector("[role='dialog'], [aria-modal]")).toBeNull();
    });

    it("names the answering server's tool, not the browser's", async () => {
        h.state = "off";
        h.platform = "macos";
        // The page is on a Linux browser (the frontend's own platform), the server is a Mac.
        setPlatform("linux");
        const { container } = render(() => <DiskEncryptionNotice />);
        await waitFor(() => expect(container.textContent).toContain("FileVault"));
        expect(container.textContent).not.toContain("LUKS");
    });

    it("says one line when it is on", async () => {
        h.state = "on";
        h.platform = "linux";
        const { container } = render(() => <DiskEncryptionNotice />);
        await waitFor(() => expect(container.textContent).toContain("Disk encryption is on"));
    });

    it("says it could not tell rather than guessing", async () => {
        h.state = "unknown";
        h.platform = null;
        const { container } = render(() => <DiskEncryptionNotice />);
        await waitFor(() => expect(container.textContent).toContain("couldn't tell"));
    });
});

describe("DiskEncryptionLine", () => {
    it("is one item of the Vault's note, with the same state", async () => {
        h.state = "off";
        h.platform = "linux";
        const { container } = render(() => (
            <ul>
                <DiskEncryptionLine />
            </ul>
        ));
        await waitFor(() => expect(container.querySelectorAll("li")).toHaveLength(1));
        expect(container.textContent).toContain("Disk encryption is off");
        expect(container.textContent).toContain("LUKS");
    });
});
