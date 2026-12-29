// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Notifications & Tray section — SPEC_OS_NOTIFICATIONS_SYSTEM_2026_09_24.md §4.1.
 *
 * Pins the two contracts that are easy to break silently:
 * - the tray-icon toggle writes exactly `app:showtray` (on by default) and the
 *   background toggle exactly `app:runinbackground` (off by default) — the
 *   keys `crates/launcher/src/background_config.rs` reads before the app runs;
 * - start at login writes exactly `app:startatlogin` (the one property the
 *   tray's check item also writes, and the launcher applies to the OS login
 *   entry), is off by default, and a host/launcher that can't manage a login
 *   entry renders the row as unavailable instead of a live toggle;
 * - a host without a tray or login entries (HostCaps) doesn't show those rows.
 */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const setConfig = vi.fn();
const notifyTest = vi.fn();
const getAutostartStatus = vi.fn();
let settings: Record<string, unknown> = {};
// Reading this inside the mocked atom makes it reactive, like the real one:
// `bump()` stands in for a settings broadcast replacing the whole object.
const [settingsVersion, setSettingsVersion] = createSignal(0);
const bump = () => setSettingsVersion((v) => v + 1);

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        SetConfigCommand: (...args: unknown[]) => setConfig(...args),
        NotifyTestCommand: (...args: unknown[]) => notifyTest(...args),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/global", () => ({ settingsAtom: () => (settingsVersion(), { ...settings }) }));

import { makeTestHostApi } from "@/app/host/test-host";
import { NotificationsSection } from "./notifications-section";
import { setPlatform } from "@/util/platformutil";

/** The desktop host: has a tray and login entries. */
function useHost(caps: Partial<HostCaps> = { tray: true, autostart: true }) {
    window.api = makeTestHostApi({ getAutostartStatus: () => getAutostartStatus() }, caps);
}

function toggleFor(label: string): HTMLElement {
    const row = screen.getByText((_, el) => el?.classList.contains("ui-field-label") && el.textContent === label).closest(".setting-row");
    expect(row).not.toBeNull();
    return row!.querySelector('[role="switch"]') as HTMLElement;
}

describe("Notifications & Tray — tray icon and run in background", () => {
    // The names below are Windows' and Linux's: macOS says menu bar.
    afterEach(() => setPlatform("darwin"));
    beforeEach(() => {
        setPlatform("linux");
        setConfig.mockReset();
        getAutostartStatus.mockReset();
        useHost();
        getAutostartStatus.mockResolvedValue({ available: true, enabled: false });
        settings = {};
    });
    afterEach(() => cleanup());

    it("shows the tray icon by default and writes app:showtray=false when turned off", () => {
        render(() => <NotificationsSection />);
        const t = toggleFor("Show icon in the system tray");
        expect(t.getAttribute("aria-checked")).toBe("true");
        fireEvent.click(t);
        expect(setConfig.mock.calls[0][1]).toEqual({ "app:showtray": false });
    });

    it("keeps running in the background only when opted in, writing app:runinbackground=true", () => {
        render(() => <NotificationsSection />);
        const t = toggleFor("Keep running after all windows are closed");
        expect(t.getAttribute("aria-checked")).toBe("false");
        fireEvent.click(t);
        expect(setConfig.mock.calls[0][1]).toEqual({ "app:runinbackground": true });
    });

    it("reflects stored values", () => {
        settings = { "app:runinbackground": true, "app:showtray": false };
        render(() => <NotificationsSection />);
        expect(toggleFor("Keep running after all windows are closed").getAttribute("aria-checked")).toBe("true");
        expect(toggleFor("Show icon in the system tray").getAttribute("aria-checked")).toBe("false");
    });
});

describe("Notifications & Tray — start at login", () => {
    beforeEach(() => {
        setConfig.mockReset();
        getAutostartStatus.mockReset();
        useHost();
        settings = {};
    });
    afterEach(() => cleanup());

    it("is off by default and writes app:startatlogin=true when turned on", async () => {
        getAutostartStatus.mockResolvedValue({ available: true, enabled: false });
        render(() => <NotificationsSection />);
        await waitFor(() => expect(getAutostartStatus).toHaveBeenCalled());
        const t = toggleFor("Start at login");
        expect(t.getAttribute("aria-checked")).toBe("false");
        fireEvent.click(t);
        expect(setConfig.mock.calls[0][1]).toEqual({ "app:startatlogin": true });
    });

    it("shows the setting, not the registration, so it matches the tray", async () => {
        settings = { "app:startatlogin": true };
        getAutostartStatus.mockResolvedValue({ available: true, enabled: true });
        render(() => <NotificationsSection />);
        await waitFor(() => expect(getAutostartStatus).toHaveBeenCalled());
        expect(toggleFor("Start at login").getAttribute("aria-checked")).toBe("true");
        fireEvent.click(toggleFor("Start at login"));
        expect(setConfig.mock.calls[0][1]).toEqual({ "app:startatlogin": false });
    });

    it("says so when the setting is on but nothing is registered", async () => {
        settings = { "app:startatlogin": true };
        getAutostartStatus.mockResolvedValue({ available: true, enabled: false });
        render(() => <NotificationsSection />);
        await waitFor(() => expect(screen.getByText(/not registered with the system yet/)).toBeTruthy());
    });

    it("re-reads the registration only when start at login itself changes", async () => {
        vi.useFakeTimers({ shouldAdvanceTime: true });
        try {
            getAutostartStatus.mockResolvedValue({ available: true, enabled: false });
            render(() => <NotificationsSection />);
            await waitFor(() => expect(getAutostartStatus).toHaveBeenCalledTimes(1));

            // An unrelated setting changes: the atom is replaced, nothing re-reads.
            settings = { "term:fontsize": 13 };
            bump();
            await vi.advanceTimersByTimeAsync(5000);
            expect(getAutostartStatus).toHaveBeenCalledTimes(1);

            // This setting changes: one re-read, after the settle delay.
            settings = { "term:fontsize": 13, "app:startatlogin": true };
            bump();
            await vi.advanceTimersByTimeAsync(5000);
            expect(getAutostartStatus).toHaveBeenCalledTimes(2);
        } finally {
            vi.useRealTimers();
        }
    });

    it("renders as unavailable when the host can't reach the launcher", async () => {
        getAutostartStatus.mockRejectedValue(new Error("unknown command"));
        render(() => <NotificationsSection />);
        await waitFor(() => expect(screen.getByText(/Unavailable in this build/)).toBeTruthy());
        fireEvent.click(toggleFor("Start at login"));
        expect(setConfig).not.toHaveBeenCalled();
    });
});

describe("Notifications & Tray — desktop notifications", () => {
    beforeEach(() => {
        setConfig.mockReset();
        notifyTest.mockReset().mockResolvedValue({ ok: true });
        getAutostartStatus.mockReset().mockResolvedValue({ available: true, enabled: false });
        useHost();
        settings = {};
    });
    afterEach(() => cleanup());

    it("defaults ON and writes notify:os:enabled=false when turned off", () => {
        render(() => <NotificationsSection />);
        const t = toggleFor("Desktop notifications");
        expect(t.getAttribute("aria-checked")).toBe("true");
        fireEvent.click(t);
        expect(setConfig.mock.calls[0][1]).toEqual({ "notify:os:enabled": false });
    });

    it("hides the per-kind rows when the master switch is off", () => {
        settings = { "notify:os:enabled": false };
        render(() => <NotificationsSection />);
        expect(screen.queryByText("Agent has a question")).toBeNull();
    });

    it("per-kind toggles write their own keys", () => {
        render(() => <NotificationsSection />);
        fireEvent.click(toggleFor("Agent finished"));
        expect(setConfig.mock.calls[0][1]).toEqual({ "notify:os:turncompleted": false });
    });

    it("the summary line defaults ON and writes notify:os:summary", () => {
        render(() => <NotificationsSection />);
        const t = toggleFor("Show what the agent is working on");
        expect(t.getAttribute("aria-checked")).toBe("true");
        fireEvent.click(t);
        expect(setConfig.mock.calls[0][1]).toEqual({ "notify:os:summary": false });
    });

    it("the test button calls notify.test", () => {
        render(() => <NotificationsSection />);
        fireEvent.click(screen.getByText("Send"));
        expect(notifyTest).toHaveBeenCalledTimes(1);
    });
});

describe("Notifications & Tray — quiet hours", () => {
    beforeEach(() => {
        setConfig.mockReset();
        getAutostartStatus.mockReset().mockResolvedValue({ available: true, enabled: false });
        useHost();
        settings = {};
    });
    afterEach(() => cleanup());

    const quietInput = () =>
        document.getElementById("setting-notifications.quiet_hours")?.querySelector("input") as HTMLInputElement | null;

    it("rejects text srv would ignore, shows the example inline, and does not save it", () => {
        render(() => <NotificationsSection />);
        const input = quietInput();
        expect(input).not.toBeNull();
        input!.value = "10pm-7am";
        fireEvent.blur(input!);
        expect(setConfig).not.toHaveBeenCalled();
        expect(screen.getByText("Not saved. Use 24-hour times, for example 22:00-07:00")).toBeTruthy();
        expect(input!.getAttribute("aria-invalid")).toBe("true");
    });

    it("shows the stored-value error from the start when the saved text is not a valid window", () => {
        settings = { "notify:quiethours": "10pm-7am" };
        render(() => <NotificationsSection />);
        const input = quietInput()!;
        expect(screen.getByText("These hours don't work. Use 24-hour times, for example 22:00-07:00")).toBeTruthy();
        expect(input.getAttribute("aria-invalid")).toBe("true");
        expect(setConfig).not.toHaveBeenCalled();

        fireEvent.blur(input);
        expect(screen.getByText("Not saved. Use 24-hour times, for example 22:00-07:00")).toBeTruthy();
        expect(setConfig).not.toHaveBeenCalled();
    });

    it("saves a valid 24-hour window as typed and clears an earlier error", () => {
        render(() => <NotificationsSection />);
        const input = quietInput()!;
        input.value = "10pm-7am";
        fireEvent.blur(input);
        input.value = "22:00-08:00";
        fireEvent.blur(input);
        expect(setConfig).toHaveBeenCalledWith(expect.anything(), { "notify:quiethours": "22:00-08:00" });
        expect(screen.queryByText("Not saved. Use 24-hour times, for example 22:00-07:00")).toBeNull();
        expect(input.getAttribute("aria-invalid")).toBeNull();
    });

    it("still clears quiet hours when the field is left empty", () => {
        render(() => <NotificationsSection />);
        const input = quietInput()!;
        input.value = "   ";
        fireEvent.blur(input);
        expect(setConfig).toHaveBeenCalledWith(expect.anything(), { "notify:quiethours": null });
        expect(screen.queryByText("Not saved. Use 24-hour times, for example 22:00-07:00")).toBeNull();
    });
});

describe("Notifications & Tray — a host without a tray or login entries", () => {
    // The names below are Windows' and Linux's: macOS says menu bar.
    afterEach(() => setPlatform("darwin"));
    beforeEach(() => {
        setPlatform("linux");
        getAutostartStatus.mockReset().mockResolvedValue({ available: false, enabled: false });
        settings = {};
    });
    afterEach(() => cleanup());

    it("shows neither row, nor the section header", () => {
        useHost({});
        render(() => <NotificationsSection />);
        expect(screen.queryByText("Show icon in the system tray")).toBeNull();
        expect(screen.queryByText("Keep running after all windows are closed")).toBeNull();
        expect(screen.queryByText("Start at login")).toBeNull();
        expect(screen.queryByText("System tray")).toBeNull();
        // The rest of the section is still there.
        expect(screen.getByText((_, el) => el?.classList.contains("ui-field-label") && el.textContent === "Desktop notifications")).toBeTruthy();
    });

    it("shows only what the host has", () => {
        useHost({ tray: true });
        render(() => <NotificationsSection />);
        expect(screen.getByText((_, el) => el?.classList.contains("ui-field-label") && el.textContent === "Show icon in the system tray")).toBeTruthy();
        expect(screen.getByText((_, el) => el?.classList.contains("ui-field-label") && el.textContent === "Keep running after all windows are closed")).toBeTruthy();
        expect(screen.queryByText("Start at login")).toBeNull();
        expect(screen.getByText("System tray")).toBeTruthy();
    });
});

describe("Notifications in AgentMux Web", () => {
    type State = "unsupported" | "default" | "granted" | "denied";
    const request = vi.fn();
    function useBrowser(state: State, answer: State = "granted") {
        let now = state;
        request.mockReset().mockImplementation(async () => (now = answer));
        window.api = makeTestHostApi({ systemNotifications: { state: () => now, request: () => request(), show: () => {}, close: () => {} } });
    }
    const labels = () => [...document.querySelectorAll(".ui-field-label")].map((l) => l.textContent!.replace(/\s+/g, " ").trim());
    beforeEach(() => {
        notifyTest.mockReset().mockResolvedValue({ ok: true });
        settings = {};
    });
    afterEach(() => cleanup());

    it("says when this browser can't show them, instead of offering switches and a test that do nothing", () => {
        useBrowser("unsupported");
        render(() => <NotificationsSection />);
        expect(screen.getByText("This browser can't show notifications.")).toBeTruthy();
        expect(labels()).not.toContain("Desktop notifications");
        expect(labels()).not.toContain("Send test notification");
    });

    it("asks the browser only when the person says Allow", async () => {
        useBrowser("default");
        render(() => <NotificationsSection />);
        expect(request).not.toHaveBeenCalled();
        fireEvent.click(screen.getByRole("button", { name: "Allow…" }));
        await waitFor(() => expect(screen.getByText("Allowed")).toBeTruthy());
    });

    it("asks before the first test notification, then sends it", async () => {
        useBrowser("default");
        render(() => <NotificationsSection />);
        fireEvent.click(screen.getByRole("button", { name: "Send" }));
        await waitFor(() => expect(notifyTest).toHaveBeenCalledTimes(1));
        expect(request).toHaveBeenCalledTimes(1);
    });

    it("sends no test into a browser that blocks them, and says where to change that", async () => {
        useBrowser("default", "denied");
        render(() => <NotificationsSection />);
        fireEvent.click(screen.getByRole("button", { name: "Send" }));
        await waitFor(() => expect(screen.getAllByText("Blocked for this site in your browser's settings.").length).toBeGreaterThan(0));
        expect(notifyTest).not.toHaveBeenCalled();
        expect(screen.queryByRole("button", { name: "Send" })).toBeNull();
    });

    it("has no taskbar badge row: a tab has no taskbar button", () => {
        // On Windows, where the app has the row: the browser is what leaves it out.
        setPlatform("win32");
        useBrowser("granted");
        render(() => <NotificationsSection />);
        expect(labels()).toContain("Desktop notifications");
        expect(labels()).not.toContain("Badge the taskbar button");
    });
});
