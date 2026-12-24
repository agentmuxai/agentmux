// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The notice of an upgrade that did not finish (SPEC_UNATTENDED_UPGRADES_NEVER_WAIT_ON_A_PERSON_2026_12_20.md §4): it shows in the
 * update chip's popover and in the version panel, with Try again (or the installer's download link) and Dismiss, and it is never
 * a modal.
 */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const updateStatus = vi.fn();
const updateCheck = vi.fn();
const appUpdateAction = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { AppUpdateStatusCommand: (...a: unknown[]) => updateStatus(...a), AppUpdateCheckCommand: (...a: unknown[]) => updateCheck(...a) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/util/app-api", () => ({
    getApi: () => ({
        approvals: {
            appUpdate: (action: string, now?: boolean) => appUpdateAction(action, now),
            storeUpdateCheck: vi.fn(),
            storeUpdateCameBack: vi.fn().mockResolvedValue({ state: "none", from: "", target: "" }),
        },
    }),
}));
const openLink = vi.fn();
vi.mock("@/store/global", async () => {
    const { createSignal } = await import("solid-js");
    const [status] = createSignal("up-to-date");
    const [version] = createSignal<string | null>(null);
    return {
        atoms: { updaterStatusAtom: status, updaterVersionAtom: version },
        getApi: () => ({
            installAppUpdate: vi.fn(),
            approvals: {},
            listen: () => Promise.resolve(() => {}),
        }),
        openLink: (u: string) => openLink(u),
        getSettingsKeyAtom: () => () => undefined,
    };
});

import { acceptAppUpdate, upgradeNotice } from "@/app/store/app-update";
import { MaintenanceSection } from "./MaintenanceSection";
import { UpdateStatus } from "./UpdateStatus";

const AVAILABLE = {
    state: "available",
    current: "0.60.88",
    latest: "0.60.89",
    url: "https://github.com/agentmuxai/agentmux/releases/tag/v0.60.89",
    checked_ms: 1,
    install: "windows-setup",
    can_download: true,
};

const LONG_AGO = Math.floor(Date.now() / 1000) - 3600;
const STILL_ON_OLD = {
    kind: "still_on_old",
    to: "0.60.89",
    from: "0.60.88",
    line: "AgentMux could not update to v0.60.89. You are still on v0.60.88. The installer ended with code 7.",
    retry_after_unix: LONG_AGO,
};
const NOT_UPDATED = {
    kind: "not_updated",
    to: "0.60.89",
    from: "0.60.88",
    line: "AgentMux was not updated to v0.60.89. The installer ended with code 7.",
    retry_after_unix: LONG_AGO,
};

beforeEach(() => {
    updateStatus.mockReset();
    updateCheck.mockReset().mockResolvedValue(AVAILABLE);
    appUpdateAction.mockReset().mockResolvedValue(AVAILABLE);
    openLink.mockReset();
    acceptAppUpdate({ state: "unknown", current: "0.60.88", checked_ms: 0, install: "unknown", can_download: false });
});
afterEach(() => cleanup());

describe("the notice of an upgrade that did not finish", () => {
    it("shows in the chip's popover with Try again and Dismiss, as a panel and never a modal", async () => {
        updateStatus.mockResolvedValue({ ...AVAILABLE, upgrade_notice: STILL_ON_OLD });
        render(() => <UpdateStatus />);
        fireEvent.click(await screen.findByText("Update to 0.60.89"));
        const dialog = await screen.findByRole("dialog");
        expect(dialog.textContent).toContain(STILL_ON_OLD.line);
        expect(dialog.getAttribute("aria-modal")).not.toBe("true");
        expect(document.querySelector("[aria-modal='true']")).toBeNull();
        expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
        expect(screen.getByRole("button", { name: "Dismiss" })).toBeTruthy();
        // Try again offers the same update again, through the host; the click installs nothing by itself.
        fireEvent.click(screen.getByRole("button", { name: "Try again" }));
        await waitFor(() => expect(appUpdateAction).toHaveBeenCalledWith("download", undefined));
        // The release is looked up afresh first.
        expect(updateCheck).toHaveBeenCalled();
        expect(appUpdateAction).not.toHaveBeenCalledWith("restart", expect.anything());
    });

    it("Dismiss asks the host to take the notice and its record away", async () => {
        updateStatus.mockResolvedValue({ ...AVAILABLE, upgrade_notice: STILL_ON_OLD });
        render(() => <UpdateStatus />);
        fireEvent.click(await screen.findByText("Update to 0.60.89"));
        appUpdateAction.mockResolvedValue({ ...AVAILABLE });
        fireEvent.click(await screen.findByRole("button", { name: "Dismiss" }));
        await Promise.resolve();
        expect(appUpdateAction).toHaveBeenCalledWith("dismiss_notice", undefined);
        await Promise.resolve();
        expect(upgradeNotice()).toBeNull();
    });

    it("Try again stays off for a minute after the failed try, and says how long", async () => {
        const soon = Math.floor(Date.now() / 1000) + 45;
        updateStatus.mockResolvedValue({ ...AVAILABLE, upgrade_notice: { ...STILL_ON_OLD, retry_after_unix: soon } });
        render(() => <UpdateStatus />);
        fireEvent.click(await screen.findByText("Update to 0.60.89"));
        const wait = (await screen.findByRole("button", { name: /Try again in \d+ s/ })) as HTMLButtonElement;
        expect(wait.disabled || wait.getAttribute("aria-disabled") === "true").toBe(true);
        expect(screen.getByRole("button", { name: "Dismiss" })).toBeTruthy();
    });

    it("shows in the version panel as a row with the same two actions", async () => {
        updateStatus.mockResolvedValue({ ...AVAILABLE, upgrade_notice: STILL_ON_OLD });
        render(() => <MaintenanceSection />);
        expect(await screen.findByText(STILL_ON_OLD.line)).toBeTruthy();
        expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
        expect(screen.getByRole("button", { name: "Dismiss" })).toBeTruthy();
        expect(document.querySelector("[aria-modal='true']")).toBeNull();
    });

    it("when nothing was able to start, the installer's download link takes the place of Try again", async () => {
        updateStatus.mockResolvedValue({ ...AVAILABLE, upgrade_notice: NOT_UPDATED });
        render(() => <MaintenanceSection />);
        expect(await screen.findByText(NOT_UPDATED.line)).toBeTruthy();
        expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
        fireEvent.click(screen.getByRole("button", { name: "Download the installer" }));
        expect(openLink).toHaveBeenCalledWith("https://agentmux.ai/downloads#windows");
        expect(screen.getByRole("button", { name: "Dismiss" })).toBeTruthy();
    });

    it("keeps the chip, reading Update failed, when no release is on offer", async () => {
        updateStatus.mockResolvedValue({ state: "up-to-date", current: "0.60.88", latest: "0.60.88", checked_ms: 1, install: "windows-setup", can_download: false, upgrade_notice: NOT_UPDATED });
        render(() => <UpdateStatus />);
        fireEvent.click(await screen.findByText("Update failed"));
        const dialog = await screen.findByRole("dialog");
        expect(dialog.textContent).toContain(NOT_UPDATED.line);
        expect(screen.getByRole("button", { name: "Dismiss" })).toBeTruthy();
    });

    it("says nothing when there is no notice", async () => {
        updateStatus.mockResolvedValue(AVAILABLE);
        render(() => <MaintenanceSection />);
        await Promise.resolve();
        expect(screen.queryByRole("button", { name: "Dismiss" })).toBeNull();
        expect(screen.queryByText(/could not update/)).toBeNull();
    });
});
