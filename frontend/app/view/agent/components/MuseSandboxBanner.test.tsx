// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * MuseSandboxBanner: an existing Muse Code agent on Windows whose sandbox setup still hasn't run gets the one-line
 * block with the button that starts it, instead of a shell that can't run commands for no visible reason.
 */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const read = vi.hoisted(() => vi.fn());
const runSetup = vi.hoisted(() => vi.fn(async () => true));

vi.mock("../defaults/muse-sandbox-state", () => ({ readMuseSandboxState: read }));
vi.mock("../flows/run-muse-sandbox-setup", () => ({ runMuseSandboxSetup: runSetup }));

import { setPlatform } from "@/util/platformutil";
import { resetMuseSandboxForTest } from "../defaults/muse-sandbox-store";
import { MuseSandboxBanner } from "./MuseSandboxBanner";

describe("MuseSandboxBanner", () => {
    beforeEach(() => {
        setPlatform("win32");
        read.mockReset();
        runSetup.mockClear();
        resetMuseSandboxForTest();
    });
    afterEach(() => {
        cleanup();
        setPlatform("darwin");
    });

    it("shows the one-line reason and the setup button only when the sandbox setup is still to do", async () => {
        read.mockResolvedValue("setup_required");
        render(() => <MuseSandboxBanner providerId="muse" />);
        expect(await screen.findByTestId("muse-sandbox-banner")).toBeInTheDocument();
        expect(screen.getByText(/can't run commands until its Windows sandbox is set up/)).toBeInTheDocument();
        fireEvent.click(screen.getByTestId("muse-sandbox-banner-setup"));
        await waitFor(() => expect(runSetup).toHaveBeenCalledTimes(1));
        expect(await screen.findByText(/The setup is running in the terminal pane/)).toBeInTheDocument();
        expect(screen.getByTestId("muse-sandbox-banner-check-again")).toBeInTheDocument();
    });

    it("renders nothing and asks nothing for a watched remote agent's pane", async () => {
        read.mockResolvedValue("setup_required");
        render(() => (
            <MuseSandboxBanner providerId="muse" meta={{ "remote:computer": "c1", "remote:agent": "korp" }} />
        ));
        await waitFor(() => expect(read).not.toHaveBeenCalled());
        expect(screen.queryByTestId("muse-sandbox-banner")).toBeNull();
    });

    it("does not recheck the sandbox when the pane's meta object changes but stays local", async () => {
        const [meta, setMeta] = createSignal<Record<string, unknown>>({ zoom: 1 });
        read.mockResolvedValue("ready");
        render(() => <MuseSandboxBanner providerId="muse" meta={meta()} />);
        await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
        setMeta({ zoom: 1.25 });
        await new Promise((resolve) => setTimeout(resolve, 0));
        expect(read).toHaveBeenCalledTimes(1);
    });

    it("renders nothing for another harness, off Windows, or once the setup is done", async () => {
        read.mockResolvedValue("setup_required");
        render(() => <MuseSandboxBanner providerId="claude" />);
        await waitFor(() => expect(read).not.toHaveBeenCalled());
        cleanup();

        setPlatform("darwin");
        render(() => <MuseSandboxBanner providerId="muse" />);
        await waitFor(() => expect(read).not.toHaveBeenCalled());
        cleanup();

        setPlatform("win32");
        read.mockClear();
        read.mockResolvedValue("ready");
        render(() => <MuseSandboxBanner providerId="muse" />);
        await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
        expect(screen.queryByTestId("muse-sandbox-banner")).toBeNull();
    });
});
