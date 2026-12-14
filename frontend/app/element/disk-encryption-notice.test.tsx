// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The disk-encryption notice: a warning when it is off (naming this platform's tool), one line
 *  when it is on, and it says it could not tell. Never a dialog. */

import { cleanup, render, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ state: "off" as "on" | "off" | "unknown" }));

vi.mock("@/app/element/disk-encryption", async (importOriginal) => {
    const actual = await importOriginal<typeof import("./disk-encryption")>();
    return { ...actual, readDiskEncryption: async () => h.state };
});

import { DiskEncryptionNotice } from "./disk-encryption-notice";
import { setPlatform } from "@/util/platformutil";

afterEach(() => {
    cleanup();
    setPlatform("darwin");
});

describe("DiskEncryptionNotice", () => {
    it("warns, in a notice and not a dialog, when the disk is not encrypted", async () => {
        setPlatform("win32");
        h.state = "off";
        const { container } = render(() => <DiskEncryptionNotice />);
        await waitFor(() => expect(container.textContent).toContain("Disk encryption is off"));
        expect(container.textContent).toContain("BitLocker");
        expect(container.querySelector(".ui-notice--warning")).not.toBeNull();
        expect(container.querySelector("[role='dialog'], [aria-modal]")).toBeNull();
    });

    it("names the platform's own tool", async () => {
        setPlatform("darwin");
        h.state = "off";
        const { container } = render(() => <DiskEncryptionNotice />);
        await waitFor(() => expect(container.textContent).toContain("FileVault"));
    });

    it("says one line when it is on, and can stay quiet instead", async () => {
        h.state = "on";
        const on = render(() => <DiskEncryptionNotice />);
        await waitFor(() => expect(on.container.textContent).toContain("Disk encryption is on"));
        cleanup();
        const quiet = render(() => <DiskEncryptionNotice quietWhenOn />);
        await new Promise((resolve) => setTimeout(resolve, 10));
        expect(quiet.container.textContent).not.toContain("Disk encryption is on");
    });

    it("says it could not tell rather than guessing", async () => {
        h.state = "unknown";
        const { container } = render(() => <DiskEncryptionNotice />);
        await waitFor(() => expect(container.textContent).toContain("couldn't tell"));
    });
});
