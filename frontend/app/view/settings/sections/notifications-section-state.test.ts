// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { waitFor } from "@solidjs/testing-library";
import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const setConfig = vi.fn();
let currentSettings: Record<string, unknown> = {};
const [settingsVersion, setSettingsVersion] = createSignal(0);
const bump = () => setSettingsVersion((v) => v + 1);

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        SetConfigCommand: (...args: unknown[]) => setConfig(...args),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/global", () => ({
    settingsAtom: () => (settingsVersion(), { ...currentSettings }),
}));

import { t } from "@/app/i18n/i18n";
import { NOTIFICATIONS_SETTINGS } from "./notifications-settings-index";
import { createAutostart, createHostNotifications, s } from "./notifications-section-state";

describe("notifications-section-state", () => {
    let getAutostartStatus: ReturnType<typeof vi.fn>;
    let openLoginItemsMock: ReturnType<typeof vi.fn>;

    beforeEach(() => {
        vi.useFakeTimers({ shouldAdvanceTime: true });
        setConfig.mockReset();
        currentSettings = {};
        bump();

        getAutostartStatus = vi.fn();
        openLoginItemsMock = vi.fn().mockResolvedValue(undefined);

        window.api = {
            getAutostartStatus,
            openLoginItems: openLoginItemsMock,
        } as any;
    });

    afterEach(() => {
        vi.useRealTimers();
    });

    it("s() reads settingsAtom", () => {
        currentSettings = { "app:startatlogin": true };
        bump();
        expect(s()["app:startatlogin"]).toBe(true);
    });

    describe("createHostNotifications", () => {
        it("returns null when systemNotifications or state is missing/not a function", () => {
            window.api = {} as any;
            expect(createHostNotifications()).toBeNull();

            window.api = { systemNotifications: {} } as any;
            expect(createHostNotifications()).toBeNull();
        });

        it("provides state signal and updates state on request()", async () => {
            const requestMock = vi.fn().mockResolvedValue("granted");
            window.api = {
                systemNotifications: {
                    state: () => "prompt",
                    request: requestMock,
                },
            } as any;

            const notifs = createHostNotifications();
            expect(notifs).not.toBeNull();
            expect(notifs!.state()).toBe("prompt");

            const result = await notifs!.request();
            expect(requestMock).toHaveBeenCalledTimes(1);
            expect(result).toBe("granted");
            expect(notifs!.state()).toBe("granted");
        });
    });

    describe("createAutostart — state, buttons and descriptions", () => {
        it("handles older host where getAutostartStatus throws by defaulting to available=false, enabled=false", async () => {
            getAutostartStatus.mockRejectedValue(new Error("method not implemented"));

            await createRoot(async (dispose) => {
                const auto = createAutostart();
                expect(auto.startAtLogin()).toBe(false);

                await waitFor(() => expect(auto.autostart.loading).toBe(false));

                expect(auto.autostart()).toEqual({ available: false, enabled: false });
                expect(auto.fix()).toBeNull();
                expect(auto.autostartDescription()).toBe("Unavailable in this build (not started by the AgentMux launcher).");
                dispose();
            });
        });

        it("returns null fix while re-fetching even when prior state was broken, and handles null autostart status", async () => {
            getAutostartStatus.mockResolvedValue({ available: true, enabled: false, state: "broken" });

            await createRoot(async (dispose) => {
                const auto = createAutostart();
                await waitFor(() => expect(auto.autostart.loading).toBe(false));
                expect(auto.fix()).toBe("repair");

                // Trigger a re-fetch with a pending promise
                let resolvePending: (v: any) => void;
                getAutostartStatus.mockReturnValue(new Promise((r) => (resolvePending = r)));
                currentSettings = { "app:startatlogin": true };
                bump();
                await vi.advanceTimersByTimeAsync(2500);

                expect(auto.autostart.loading).toBe(true);
                // While loading is true, fix() MUST return null even though previous st is still retained
                expect(auto.fix()).toBeNull();

                // Resolve with null status: fix() must safely return null without crashing
                resolvePending!(null);
                await waitFor(() => expect(auto.autostart.loading).toBe(false));
                expect(auto.fix()).toBeNull();

                dispose();
            });
        });

        it("waits exactly AUTOSTART_SETTLE_MS (2000ms): nothing at 1999ms, and reads at 2000ms", async () => {
            getAutostartStatus.mockResolvedValue({ available: true, enabled: false, state: "off" });

            await createRoot(async (dispose) => {
                const auto = createAutostart();
                await waitFor(() => expect(auto.autostart.loading).toBe(false));
                expect(getAutostartStatus).toHaveBeenCalledTimes(1);

                // Switch to manual clock that only moves when advanceTimersByTimeAsync is called
                vi.useRealTimers();
                vi.useFakeTimers();

                // Change setting to trigger second fetch
                currentSettings = { "app:startatlogin": true };
                bump();

                // At 1999ms (less than AUTOSTART_SETTLE_MS = 2000ms): second fetch has NOT run
                await vi.advanceTimersByTimeAsync(1999);
                expect(getAutostartStatus).toHaveBeenCalledTimes(1);

                // At exactly 2000ms: second fetch runs
                await vi.advanceTimersByTimeAsync(1);
                expect(getAutostartStatus).toHaveBeenCalledTimes(2);

                dispose();
            });
        });

        it("an unrelated setting that changes does not read the registration again", async () => {
            getAutostartStatus.mockResolvedValue({ available: true, enabled: false, state: "off" });

            await createRoot(async (dispose) => {
                const auto = createAutostart();
                await waitFor(() => expect(auto.autostart.loading).toBe(false));
                expect(getAutostartStatus).toHaveBeenCalledTimes(1);

                // Switch to manual clock that only moves when advanceTimersByTimeAsync is called
                vi.useRealTimers();
                vi.useFakeTimers();

                // An unrelated setting changes: settings atom changes, but startAtLogin memo returns false
                currentSettings = { "term:fontsize": 14 };
                bump();
                await vi.advanceTimersByTimeAsync(5000);

                // Must NOT trigger another fetch
                expect(getAutostartStatus).toHaveBeenCalledTimes(1);

                dispose();
            });
        });

        it("returns null fix while loading or when available is false", async () => {
            let resolveStatus: (v: any) => void;
            getAutostartStatus.mockReturnValue(new Promise((r) => (resolveStatus = r)));

            await createRoot(async (dispose) => {
                const auto = createAutostart();
                expect(auto.autostart.loading).toBe(true);
                expect(auto.fix()).toBeNull();

                resolveStatus!({ available: false, enabled: false });
                await waitFor(() => expect(auto.autostart.loading).toBe(false));

                expect(auto.autostart()?.available).toBe(false);
                expect(auto.fix()).toBeNull();
                dispose();
            });
        });

        it("identifies fix as 'approve' for needs_approval state and describes it", async () => {
            getAutostartStatus.mockResolvedValue({ available: true, enabled: false, state: "needs_approval" });

            await createRoot(async (dispose) => {
                const auto = createAutostart();
                await waitFor(() => expect(auto.autostart.loading).toBe(false));

                expect(auto.fix()).toBe("approve");
                expect(auto.autostartDescription()).toBe(t("settings.notifications.autostart.needsApproval"));
                dispose();
            });
        });

        it("identifies fix as 'repair' for broken state and describes it", async () => {
            getAutostartStatus.mockResolvedValue({ available: true, enabled: false, state: "broken" });

            await createRoot(async (dispose) => {
                const auto = createAutostart();
                await waitFor(() => expect(auto.autostart.loading).toBe(false));

                expect(auto.fix()).toBe("repair");
                expect(auto.autostartDescription()).toBe(t("settings.notifications.autostart.broken"));
                dispose();
            });
        });

        it("identifies fix as 'use-this-build' when on and movable, describing with ownerChannel", async () => {
            getAutostartStatus.mockResolvedValue({ available: true, enabled: true, state: "on", movable: true, ownerChannel: "stable" });

            await createRoot(async (dispose) => {
                const auto = createAutostart();
                await waitFor(() => expect(auto.autostart.loading).toBe(false));

                expect(auto.fix()).toBe("use-this-build");
                expect(auto.autostartDescription()).toBe(t("settings.notifications.autostart.owner", { channel: "stable" }));
                dispose();
            });
        });

        it("describes ownerUnknown when on and movable without ownerChannel", async () => {
            getAutostartStatus.mockResolvedValue({ available: true, enabled: true, state: "on", movable: true });

            await createRoot(async (dispose) => {
                const auto = createAutostart();
                await waitFor(() => expect(auto.autostart.loading).toBe(false));

                expect(auto.fix()).toBe("use-this-build");
                expect(auto.autostartDescription()).toBe(t("settings.notifications.autostart.ownerUnknown"));
                dispose();
            });
        });

        it("returns null fix when state is on but not movable, and not broken", async () => {
            getAutostartStatus.mockResolvedValue({ available: true, enabled: true, state: "on", movable: false });

            await createRoot(async (dispose) => {
                const auto = createAutostart();
                await waitFor(() => expect(auto.autostart.loading).toBe(false));

                expect(auto.fix()).toBeNull();
                dispose();
            });
        });

        it("shows package disabled_by_user description only when startAtLogin() is true", async () => {
            getAutostartStatus.mockResolvedValue({ available: true, enabled: false, state: "off", package: "disabled_by_user" });

            await createRoot(async (dispose) => {
                const auto = createAutostart();
                await waitFor(() => expect(auto.autostart.loading).toBe(false));

                // startAtLogin is false: does NOT show package disabled message, shows default description
                expect(auto.autostartDescription()).toBe(NOTIFICATIONS_SETTINGS.autostart.description);

                // Turn setting on: now shows package disabled message
                currentSettings = { "app:startatlogin": true };
                bump();
                await vi.advanceTimersByTimeAsync(3000);
                await waitFor(() => expect(auto.autostart.loading).toBe(false));

                expect(auto.autostartDescription()).toBe(t("settings.notifications.autostart.packageOffByUser"));
                dispose();
            });
        });

        it("shows package disabled_by_policy description when startAtLogin() is true", async () => {
            currentSettings = { "app:startatlogin": true };
            bump();
            getAutostartStatus.mockResolvedValue({ available: true, enabled: false, state: "off", package: "disabled_by_policy" });

            await createRoot(async (dispose) => {
                const auto = createAutostart();
                await waitFor(() => expect(auto.autostart.loading).toBe(false));

                expect(auto.autostartDescription()).toBe(t("settings.notifications.autostart.packageOffByPolicy"));
                dispose();
            });
        });

        it("shows 'On, but not registered with the system yet' when setting is on but enabled is false and no fix/package issue", async () => {
            currentSettings = { "app:startatlogin": true };
            bump();
            getAutostartStatus.mockResolvedValue({ available: true, enabled: false, state: "off" });

            await createRoot(async (dispose) => {
                const auto = createAutostart();
                await waitFor(() => expect(auto.autostart.loading).toBe(false));

                expect(auto.autostartDescription()).toBe("On, but not registered with the system yet. If this persists, see the launcher log.");
                dispose();
            });
        });

        it("shows default description when setting is on and enabled is true", async () => {
            currentSettings = { "app:startatlogin": true };
            bump();
            getAutostartStatus.mockResolvedValue({ available: true, enabled: true, state: "on", movable: false });

            await createRoot(async (dispose) => {
                const auto = createAutostart();
                await waitFor(() => expect(auto.autostart.loading).toBe(false));

                expect(auto.autostartDescription()).toBe(NOTIFICATIONS_SETTINGS.autostart.description);
                dispose();
            });
        });
    });

    describe("createAutostart — applyFix and openLoginItems", () => {
        it("executes repair by setting app:startatlogin=false, waits REPAIR_GAP_MS (nothing at 399ms, true at 400ms) and re-reads registration", async () => {
            getAutostartStatus.mockResolvedValue({ available: true, enabled: false, state: "broken" });

            await createRoot(async (dispose) => {
                const auto = createAutostart();
                await waitFor(() => expect(auto.autostart.loading).toBe(false));
                expect(getAutostartStatus).toHaveBeenCalledTimes(1);

                // Switch to manual clock that only moves when advanceTimersByTimeAsync is called
                vi.useRealTimers();
                vi.useFakeTimers();

                auto.applyFix();

                // Immediately writes false
                expect(setConfig).toHaveBeenCalledTimes(1);
                expect(setConfig).toHaveBeenNthCalledWith(1, expect.anything(), { "app:startatlogin": false });

                // At 399ms (before REPAIR_GAP_MS = 400ms), second write has NOT occurred
                await vi.advanceTimersByTimeAsync(399);
                expect(setConfig).toHaveBeenCalledTimes(1);

                // At exactly 400ms, writes true
                await vi.advanceTimersByTimeAsync(1);
                expect(setConfig).toHaveBeenCalledTimes(2);
                expect(setConfig).toHaveBeenNthCalledWith(2, expect.anything(), { "app:startatlogin": true });

                // Settle delay (2000ms) runs before re-fetch
                await vi.advanceTimersByTimeAsync(2000);
                expect(getAutostartStatus).toHaveBeenCalledTimes(2);

                dispose();
            });
        });

        it("calls openLoginItems for fix 'approve', registers focus listener with { once: true }, and re-reads registration on focus", async () => {
            getAutostartStatus.mockResolvedValue({ available: true, enabled: false, state: "needs_approval" });

            await createRoot(async (dispose) => {
                const auto = createAutostart();
                await waitFor(() => expect(auto.autostart.loading).toBe(false));
                expect(getAutostartStatus).toHaveBeenCalledTimes(1);

                // Switch to manual clock that only moves when advanceTimersByTimeAsync is called
                vi.useRealTimers();
                vi.useFakeTimers();

                auto.applyFix();
                expect(openLoginItemsMock).toHaveBeenCalledTimes(1);
                expect(setConfig).not.toHaveBeenCalled();

                // Trigger window focus event: re-reads registration once after settle delay (2000ms)
                window.dispatchEvent(new Event("focus"));
                await vi.advanceTimersByTimeAsync(2000);
                expect(getAutostartStatus).toHaveBeenCalledTimes(2);

                // A second window focus event must NOT trigger another re-read ({ once: true })
                window.dispatchEvent(new Event("focus"));
                await vi.advanceTimersByTimeAsync(5000);
                expect(getAutostartStatus).toHaveBeenCalledTimes(2);

                dispose();
            });
        });

        it("swallows error when openLoginItems rejects using a plain rejecting promise function", async () => {
            // A plain function that returns a rejecting promise, not a mocked vi.fn(),
            // so if .catch() is missing, an unhandled rejection is raised
            window.api.openLoginItems = () => Promise.reject(new Error("cannot open"));
            getAutostartStatus.mockResolvedValue({ available: true, enabled: false, state: "needs_approval" });

            await createRoot(async (dispose) => {
                const auto = createAutostart();
                await waitFor(() => expect(auto.autostart.loading).toBe(false));

                expect(() => auto.applyFix()).not.toThrow();
                await vi.advanceTimersByTimeAsync(100);

                dispose();
            });
        });
    });
});
