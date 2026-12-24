// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import { makeTestHostApi } from "@/app/host/test-host";
import { noteSrvConnectionOpened, onSrvInfo, UI_VERSION } from "@/app/store/srv-info";
import { VersionSkewStatus } from "./VersionSkewStatus";

afterEach(() => {
    cleanup();
    window.api = undefined as unknown as AppApi;
});

describe("VersionSkewStatus", () => {
    it("shows nothing when the backend is this UI's version", () => {
        onSrvInfo({ version: UI_VERSION });
        render(() => <VersionSkewStatus />);
        expect(screen.queryByText(/Reload for/)).toBeNull();
    });

    it("offers a reload when the backend is another version", () => {
        onSrvInfo({ version: "9.9.9" });
        render(() => <VersionSkewStatus />);
        expect(screen.getByText("Reload for 9.9.9")).toBeTruthy();
    });

    it("asks the host to reload the window when clicked", () => {
        const reloadWindow = vi.fn();
        window.api = makeTestHostApi({ reloadWindow });
        onSrvInfo({ version: "9.9.9" });
        render(() => <VersionSkewStatus />);
        fireEvent.click(screen.getByText("Reload for 9.9.9"));
        expect(reloadWindow).toHaveBeenCalledTimes(1);
    });
});

describe("in a cloud workspace", () => {
    const cloud = (version: string) => onSrvInfo({ version, serverKind: "web", caps: { "update.who": "cloud" } });
    const UPDATE = "Stop and start this workspace to update it";

    it("says how to update a workspace older than the page, and offers no reload, which would not clear it", () => {
        const reloadWindow = vi.fn();
        window.api = makeTestHostApi({ reloadWindow });
        cloud("0.0.1");
        render(() => <VersionSkewStatus />);
        expect(screen.getByText(UPDATE)).toBeTruthy();
        expect(screen.queryByText(/Reload for/)).toBeNull();
        expect(screen.queryByRole("button")).toBeNull();
        fireEvent.click(screen.getByText(UPDATE));
        expect(reloadWindow).not.toHaveBeenCalled();
    });

    it("keeps saying so while the connection comes back", () => {
        cloud("0.0.1");
        noteSrvConnectionOpened();
        render(() => <VersionSkewStatus />);
        expect(screen.getByText(UPDATE)).toBeTruthy();
    });

    it("offers the reload when the workspace is newer than the page", () => {
        cloud("9999.0.0");
        render(() => <VersionSkewStatus />);
        expect(screen.getByText("Reload for 9999.0.0")).toBeTruthy();
        expect(screen.queryByText(UPDATE)).toBeNull();
    });
});

it("offers the reload to a server that is not the cloud's, older or not", () => {
    onSrvInfo({ version: "0.0.1", serverKind: "headless", caps: { "update.who": "person" } });
    render(() => <VersionSkewStatus />);
    expect(screen.getByText("Reload for 0.0.1")).toBeTruthy();
});
