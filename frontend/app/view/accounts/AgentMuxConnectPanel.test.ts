// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({
    MuxBusStatusCommand: vi.fn(),
    MuxBusCloudConfigCommand: vi.fn(),
    MuxBusLoginCommand: vi.fn(),
    MuxBusLoginBeginCommand: vi.fn(),
    MuxBusLoginCancelCommand: vi.fn(),
    MuxBusLoginCodeCommand: vi.fn(),
    MuxBusDisconnectCommand: vi.fn(),
}));

const host = vi.hoisted(() => ({ openExternalChecked: vi.fn() }));

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/util/app-api", async (original) => ({
    ...(await original<Record<string, unknown>>()),
    getApi: () => ({ openExternalChecked: host.openExternalChecked, writeClipboardText: async () => {} }),
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

const SIGNED_OUT = { connected: false, email: "", cognitoDomain: "", expiresAt: 0, valid: false, needsReauth: false };

const cloudConfig = (clientId: string) => ({
    source: clientId ? "discovered" : "default",
    api: "https://relay.example.test",
    ws: "wss://ws.example.test",
    console: "",
    cognitoDomain: clientId ? "https://auth.example.test" : "",
    clientId,
    region: "",
    userPoolId: "",
    identityProviders: clientId ? ["Google", "SignInWithApple"] : [],
});

beforeEach(() => {
    rpc.MuxBusCloudConfigCommand.mockResolvedValue(cloudConfig(""));
});

// The controller's one cloud config lives at module level, so each test gets
// a fresh module with its own build env.
async function controller(compiledClientId: string, platform?: NodeJS.Platform) {
    vi.stubEnv("VITE_MUXBUS_CLIENT_ID", compiledClientId);
    vi.stubEnv("VITE_MUXBUS_COGNITO_DOMAIN", "https://auth.compiled.test");
    vi.resetModules();
    // Set on the module instance the panel is about to import.
    if (platform) (await import("@/util/platformutil")).setPlatform(platform);
    const { useMuxBusStatus } = await import("./AgentMuxConnectPanel");
    return useMuxBusStatus();
}

// SPEC_CLOUD_SETTINGS_DISCOVERY_2026_09_27.md §3.5.
describe("useMuxBusStatus isConfigured", () => {
    beforeEach(() => {
        rpc.MuxBusStatusCommand.mockResolvedValue(SIGNED_OUT);
        rpc.MuxBusLoginCommand.mockResolvedValue({ success: false, email: "", error: "sign-in cancelled" });
    });
    afterEach(() => {
        vi.unstubAllEnvs();
        vi.clearAllMocks();
    });

    it("a build with a compiled client id is configured at once, and signs in with it", async () => {
        const muxbus = await controller("compiled-id");
        expect(muxbus.isConfigured()).toBe(true);
        await muxbus.refresh();
        await muxbus.connect();
        expect(rpc.MuxBusLoginCommand).toHaveBeenCalledWith(expect.anything(), {
            cognitoDomain: "https://auth.compiled.test",
            clientId: "compiled-id",
        });
    });

    it("offers the cloud's published sign-ins, and sends the chosen one with the build's pair", async () => {
        rpc.MuxBusCloudConfigCommand.mockResolvedValue(cloudConfig("discovered-id"));
        const muxbus = await controller("compiled-id");
        expect(muxbus.identityProviders()).toEqual([]);
        await muxbus.refresh();
        await vi.waitFor(() => expect(muxbus.identityProviders()).toEqual(["Google", "SignInWithApple"]));
        await muxbus.connect("Google");
        expect(rpc.MuxBusLoginCommand).toHaveBeenCalledWith(expect.anything(), {
            cognitoDomain: "https://auth.compiled.test",
            clientId: "compiled-id",
            identityProvider: "Google",
        });
    });

    it("a build without one is configured once muxbus.cloudconfig returns a client id", async () => {
        rpc.MuxBusCloudConfigCommand.mockResolvedValue(cloudConfig("discovered-id"));
        const muxbus = await controller("");
        expect(muxbus.isConfigured()).toBe(false);
        await muxbus.refresh();
        await vi.waitFor(() => expect(muxbus.isConfigured()).toBe(true));
        await muxbus.connect();
        expect(rpc.MuxBusLoginCommand).toHaveBeenCalledWith(expect.anything(), {
            cognitoDomain: "https://auth.example.test",
            clientId: "discovered-id",
        });
    });

    it("a build without one stays unconfigured when srv has only its defaults", async () => {
        rpc.MuxBusCloudConfigCommand.mockResolvedValue(cloudConfig(""));
        const muxbus = await controller("");
        await muxbus.refresh();
        await muxbus.connect();
        expect(muxbus.isConfigured()).toBe(false);
        expect(muxbus.error()).toMatch(/not configured/);
        expect(rpc.MuxBusLoginCommand).not.toHaveBeenCalled();
    });
});

describe("useMuxBusStatus across controllers", () => {
    afterEach(() => {
        vi.unstubAllEnvs();
        vi.clearAllMocks();
    });

    // The status bar's MuxBus dot and the version panel each own a controller;
    // a sign-in through one must update the other at once.
    it("a successful sign-in through one controller refreshes the others", async () => {
        const SIGNED_IN = { ...SIGNED_OUT, connected: true, valid: true, email: "a@example.test", expiresAt: 9e9 };
        vi.stubEnv("VITE_MUXBUS_CLIENT_ID", "compiled-id");
        vi.stubEnv("VITE_MUXBUS_COGNITO_DOMAIN", "https://auth.compiled.test");
        vi.resetModules();
        const { useMuxBusStatus } = await import("./AgentMuxConnectPanel");
        rpc.MuxBusStatusCommand.mockResolvedValue(SIGNED_OUT);
        const panel = useMuxBusStatus();
        const dot = useMuxBusStatus();
        await dot.refresh();
        expect(dot.status()?.connected).toBe(false);

        rpc.MuxBusStatusCommand.mockResolvedValue(SIGNED_IN);
        rpc.MuxBusLoginCommand.mockResolvedValue({ success: true, email: "a@example.test" });
        await panel.connect();
        await vi.waitFor(() => expect(dot.status()?.connected).toBe(true));
    });
});

describe("useMuxBusStatus refresh ordering", () => {
    afterEach(() => {
        vi.unstubAllEnvs();
        vi.clearAllMocks();
    });

    it("an older refresh that finishes last does not overwrite a newer one", async () => {
        const SIGNED_IN = { ...SIGNED_OUT, connected: true, valid: true, email: "a@example.test", expiresAt: 9e9 };
        const muxbus = await controller("compiled-id");
        let releaseOld!: (v: typeof SIGNED_OUT) => void;
        rpc.MuxBusStatusCommand.mockImplementationOnce(() => new Promise((r) => (releaseOld = r)));
        const older = muxbus.refresh();
        rpc.MuxBusStatusCommand.mockResolvedValueOnce(SIGNED_IN);
        await muxbus.refresh();
        expect(muxbus.status()?.connected).toBe(true);
        releaseOld(SIGNED_OUT);
        await older;
        expect(muxbus.status()?.connected).toBe(true);
    });
});

// A browser signed in to a Headless server: the server has no window of its own, so it hands back the sign-in page's address and
// the page opens it, then watches `muxbus.status` for the end.
describe("useMuxBusStatus on a Headless server's page", () => {
    afterEach(() => {
        vi.unstubAllEnvs();
        vi.clearAllMocks();
        vi.restoreAllMocks();
        delete (window as unknown as { api?: unknown }).api;
    });

    it("opens the address the server gives, and ends connected when the server says so", async () => {
        (window as unknown as { api?: unknown }).api = { signOutThisBrowser: async () => {} };
        const opened = vi.spyOn(window, "open").mockReturnValue({} as Window);
        rpc.MuxBusLoginBeginCommand.mockResolvedValue({ url: "https://auth.example.test/oauth2/authorize?x=1" });
        rpc.MuxBusStatusCommand.mockResolvedValue({ ...SIGNED_OUT, connected: true, email: "p@example.test", valid: true, loginState: "idle" });
        const muxbus = await controller("compiled-id");
        await muxbus.refresh();
        await muxbus.connect("Google");
        expect(rpc.MuxBusLoginCommand).not.toHaveBeenCalled();
        expect(rpc.MuxBusLoginBeginCommand).toHaveBeenCalledWith(expect.anything(), {
            cognitoDomain: "https://auth.compiled.test",
            clientId: "compiled-id",
            identityProvider: "Google",
            pasteCode: true,
        });
        expect(opened).toHaveBeenCalledWith("https://auth.example.test/oauth2/authorize?x=1", "_blank");
        expect(muxbus.status()?.connected).toBe(true);
        expect(muxbus.signInUrl()).toBeNull();
        expect(muxbus.error()).toBeNull();
    });

    it("shows what the server says when it could not start the sign-in", async () => {
        (window as unknown as { api?: unknown }).api = { signOutThisBrowser: async () => {} };
        const opened = vi.spyOn(window, "open").mockReturnValue(null);
        rpc.MuxBusLoginBeginCommand.mockResolvedValue({ url: "", error: "could not reach the login relay" });
        rpc.MuxBusStatusCommand.mockResolvedValue(SIGNED_OUT);
        const muxbus = await controller("compiled-id");
        await muxbus.connect();
        expect(opened).not.toHaveBeenCalled();
        expect(muxbus.error()).toBe("could not reach the login relay");
    });

    it("ends what a start the page lost may have begun in the server, and shows the error", async () => {
        (window as unknown as { api?: unknown }).api = { signOutThisBrowser: async () => {} };
        vi.spyOn(window, "open").mockReturnValue({} as Window);
        rpc.MuxBusLoginBeginCommand.mockRejectedValue(new Error("EC-TIME: timed out"));
        rpc.MuxBusLoginCancelCommand.mockResolvedValue({ cancelled: true });
        rpc.MuxBusStatusCommand.mockResolvedValue(SIGNED_OUT);
        const muxbus = await controller("compiled-id");
        await muxbus.connect();
        expect(rpc.MuxBusLoginCancelCommand).toHaveBeenCalledTimes(1);
        expect(muxbus.error()).toContain("timed out");
        expect(muxbus.signInUrl()).toBeNull();
    });
});

// The browser is not on this computer (or can't reach it): the sign-in page shows a code, and the person pastes it back.
describe("useMuxBusStatus with a code to paste", () => {
    afterEach(() => {
        vi.unstubAllEnvs();
        vi.clearAllMocks();
        vi.restoreAllMocks();
        delete (window as unknown as { api?: unknown }).api;
    });

    it("asks for the code while a Headless page's sign-in waits, gives it to the server and ends connected", async () => {
        (window as unknown as { api?: unknown }).api = { signOutThisBrowser: async () => {} };
        vi.spyOn(window, "open").mockReturnValue({} as Window);
        rpc.MuxBusLoginBeginCommand.mockResolvedValue({ url: "https://auth.example.test/a" });
        rpc.MuxBusStatusCommand.mockResolvedValue({ ...SIGNED_OUT, loginState: "waiting" });
        const muxbus = await controller("compiled-id");
        const done = muxbus.connect();
        await vi.waitFor(() => expect(muxbus.codeWanted()).toBe(true));
        expect(muxbus.canUseCodeInstead()).toBe(false);

        rpc.MuxBusLoginCodeCommand.mockResolvedValueOnce({ accepted: false, error: "that does not look like a sign-in code" });
        expect(await muxbus.submitCode("a b")).toBe(false);
        expect(muxbus.error()).toBe("that does not look like a sign-in code");

        rpc.MuxBusLoginCodeCommand.mockResolvedValueOnce({ accepted: true });
        rpc.MuxBusStatusCommand.mockResolvedValue({ ...SIGNED_OUT, connected: true, valid: true, loginState: "idle" });
        expect(await muxbus.submitCode("the-code")).toBe(true);
        expect(rpc.MuxBusLoginCodeCommand).toHaveBeenLastCalledWith(expect.anything(), { code: "the-code" });
        await done;
        expect(muxbus.codeWanted()).toBe(false);
        expect(muxbus.error()).toBeNull();
        expect(muxbus.status()?.connected).toBe(true);
    }, 10_000);

    it("starts a waiting desktop sign-in again with a code, and the one it replaces says nothing", async () => {
        host.openExternalChecked.mockResolvedValue(undefined);
        let endFirst!: (v: { success: boolean; email: string; error: string }) => void;
        rpc.MuxBusLoginCommand.mockImplementation(() => new Promise((r) => (endFirst = r)));
        rpc.MuxBusLoginBeginCommand.mockResolvedValue({ url: "https://auth.example.test/b" });
        rpc.MuxBusStatusCommand.mockResolvedValue({ ...SIGNED_OUT, loginState: "waiting" });
        const muxbus = await controller("compiled-id", "win32");
        const first = muxbus.connect("Google");
        await vi.waitFor(() => expect(muxbus.canUseCodeInstead()).toBe(true));

        const second = muxbus.useCodeInstead();
        await vi.waitFor(() => expect(muxbus.codeWanted()).toBe(true));
        expect(rpc.MuxBusLoginBeginCommand).toHaveBeenCalledWith(expect.anything(), expect.objectContaining({ identityProvider: "Google", pasteCode: true }));
        endFirst({ success: false, email: "", error: "this login attempt was superseded by a newer one" });
        await first;
        expect(muxbus.error()).toBeNull();
        expect(muxbus.signingIn()).toBe(true);

        rpc.MuxBusStatusCommand.mockResolvedValue({ ...SIGNED_OUT, loginState: "idle" });
        await second;
        expect(muxbus.signingIn()).toBe(false);
        expect(muxbus.codeWanted()).toBe(false);
    }, 10_000);
});

describe("useMuxBusStatus on a Linux desktop", () => {
    afterEach(() => {
        vi.unstubAllEnvs();
        vi.clearAllMocks();
    });

    const linuxController = () => controller("compiled-id", "linux");

    it("opens the address the server gives through the host, not in the server", async () => {
        host.openExternalChecked.mockResolvedValue(undefined);
        rpc.MuxBusLoginBeginCommand.mockResolvedValue({ url: "https://auth.example.test/oauth2/authorize?x=1" });
        rpc.MuxBusStatusCommand.mockResolvedValue({ ...SIGNED_OUT, connected: true, email: "p@example.test", valid: true, loginState: "idle" });
        const muxbus = await linuxController();
        await muxbus.connect("Google");
        expect(rpc.MuxBusLoginCommand).not.toHaveBeenCalled();
        expect(host.openExternalChecked).toHaveBeenCalledWith("https://auth.example.test/oauth2/authorize?x=1");
        expect(muxbus.status()?.connected).toBe(true);
        expect(muxbus.error()).toBeNull();
    });

    it("takes its address away when a sign-in started somewhere else replaces it", async () => {
        host.openExternalChecked.mockResolvedValue(undefined);
        rpc.MuxBusLoginBeginCommand.mockResolvedValue({ url: "https://auth.example.test/a" });
        rpc.MuxBusStatusCommand.mockResolvedValue({ ...SIGNED_OUT, loginState: "waiting" });
        const here = await linuxController();
        const there = (await import("./AgentMuxConnectPanel")).useMuxBusStatus();
        const first = here.connect();
        await vi.waitFor(() => expect(here.signInUrl()).toBe("https://auth.example.test/a"));
        rpc.MuxBusLoginBeginCommand.mockResolvedValue({ url: "https://auth.example.test/b" });
        const second = there.connect();
        await vi.waitFor(() => expect(there.signInUrl()).toBe("https://auth.example.test/b"));
        rpc.MuxBusStatusCommand.mockResolvedValue({ ...SIGNED_OUT, loginState: "idle" });
        await Promise.all([first, second]);
        expect(here.signInUrl()).toBeNull();
    }, 10_000);

    it("says why no browser opened and keeps the address, until the sign-in ends", async () => {
        host.openExternalChecked.mockRejectedValue(new Error("Could not open the link in a browser: xdg-open: exited with exit status: 3"));
        rpc.MuxBusLoginBeginCommand.mockResolvedValue({ url: "https://auth.example.test/a" });
        let shown: { url: string | null; error: string | null } | null = null;
        const muxbus = await linuxController();
        rpc.MuxBusStatusCommand.mockImplementation(async () => {
            shown ??= { url: muxbus.signInUrl(), error: muxbus.error() };
            return { ...SIGNED_OUT, loginState: "failed", loginError: "the sign-in was cancelled" };
        });
        await muxbus.connect();
        expect(shown).toEqual({ url: "https://auth.example.test/a", error: expect.stringContaining("xdg-open") });
        expect(muxbus.signInUrl()).toBeNull();
        expect(muxbus.error()).toBe("the sign-in was cancelled");
    });
});

// A sign-in in one window reaches another only as srv's `muxbus:status` event (each window is its own runtime):
// the second window's controller, with no panel open, asks srv again.
describe("useMuxBusStatus follows the session across windows", () => {
    const SIGNED_IN = { connected: true, email: "a@example.test", cognitoDomain: "", expiresAt: 1, valid: true, needsReauth: false };

    afterEach(() => {
        vi.useRealTimers();
        vi.clearAllMocks();
    });

    async function openWindow() {
        vi.resetModules();
        const { createRoot } = await import("solid-js");
        const panel = await import("./AgentMuxConnectPanel");
        const store = await import("@/store/muxbus-delivery");
        let controller!: ReturnType<typeof panel.useMuxBusStatus>;
        const dispose = createRoot((d) => {
            controller = panel.useMuxBusStatus();
            return d;
        });
        return { controller, store, dispose };
    }

    it("turns the session from signed out to signed in on the event, without a refresh of its own", async () => {
        rpc.MuxBusStatusCommand.mockResolvedValue(SIGNED_OUT);
        const { controller, store, dispose } = await openWindow();
        await controller.refresh();
        expect(controller.status()?.connected).toBe(false);

        vi.useFakeTimers();
        rpc.MuxBusStatusCommand.mockResolvedValue(SIGNED_IN);
        store.acceptMuxbusEvent({ state: "connected", since_ms: 1, account_email: "a@example.test" });
        store.acceptMuxbusEvent({ state: "connected", since_ms: 2, account_email: "a@example.test" });
        await vi.advanceTimersByTimeAsync(300);

        expect(controller.status()?.connected).toBe(true);
        // The two events in a row were one refresh, plus the one before them.
        expect(rpc.MuxBusStatusCommand).toHaveBeenCalledTimes(2);
        dispose();
    });

    it("asks again when its window gets the focus, and stops once its owner is gone", async () => {
        rpc.MuxBusStatusCommand.mockResolvedValue(SIGNED_OUT);
        const { controller, store, dispose } = await openWindow();
        await controller.refresh();
        vi.useFakeTimers();
        rpc.MuxBusStatusCommand.mockResolvedValue(SIGNED_IN);

        window.dispatchEvent(new Event("focus"));
        await vi.advanceTimersByTimeAsync(300);
        expect(controller.status()?.connected).toBe(true);

        dispose();
        rpc.MuxBusStatusCommand.mockClear();
        store.acceptMuxbusEvent({ state: "signed_out", since_ms: 3 });
        window.dispatchEvent(new Event("focus"));
        await vi.advanceTimersByTimeAsync(300);
        expect(rpc.MuxBusStatusCommand).not.toHaveBeenCalled();
    });
});

// A sign-in started from a notice has no panel to show the sign-in page's address in.
describe("signInToAgentMuxCloud through the address", () => {
    afterEach(() => {
        vi.unstubAllEnvs();
        vi.clearAllMocks();
    });

    it("offers the address while it waits, with why the page did not open, and takes it away at the end", async () => {
        vi.stubEnv("VITE_MUXBUS_CLIENT_ID", "compiled-id");
        vi.stubEnv("VITE_MUXBUS_COGNITO_DOMAIN", "https://auth.compiled.test");
        vi.resetModules();
        const actions = new Map<string, () => void>();
        vi.doMock("@/app/notification/usenotification", () => ({
            setNotificationAction: (key: string, fn: () => void) => actions.set(key, fn),
        }));
        (await import("@/util/platformutil")).setPlatform("linux");
        const { signInToAgentMuxCloud } = await import("./AgentMuxConnectPanel");
        const { notifications } = await import("@/app/store/flash-notifications");
        rpc.MuxBusLoginBeginCommand.mockResolvedValue({ url: "https://auth.example.test/authorize" });
        rpc.MuxBusStatusCommand.mockResolvedValue({ ...SIGNED_OUT, loginState: "pending" });
        host.openExternalChecked.mockRejectedValue(new Error("no launcher"));
        const toast = () => notifications().find((n) => n.id === "cloud-sign-in-address");

        const done = signInToAgentMuxCloud();
        await vi.waitFor(() => expect(toast()).toBeDefined());
        expect(toast()!.message).toContain("no launcher");
        expect(toast()!.persistent).toBe(true);
        expect(toast()!.actions?.map((a) => a.actionKey)).toEqual(["cloud-sign-in:open", "cloud-sign-in:copy"]);

        // A button takes the toast away: it comes back while the sign-in waits.
        const { removeNotificationById } = await import("@/app/store/flash-notifications");
        removeNotificationById("cloud-sign-in-address");
        actions.get("cloud-sign-in:copy")!();
        await vi.waitFor(() => expect(toast()).toBeDefined());

        // Cancelled: the toast goes, and the failed open is not said as a failed sign-in.
        rpc.MuxBusStatusCommand.mockResolvedValue({ ...SIGNED_OUT, loginState: "idle" });
        await done;
        expect(toast()).toBeUndefined();
        expect(notifications()).toEqual([]);
    }, 15_000);
});

describe("signInToAgentMuxCloud on a Headless server page", () => {
    afterEach(() => {
        vi.doUnmock("@/app/store/section-panes");
        vi.clearAllMocks();
        delete (window as unknown as { api?: unknown }).api;
    });

    it("opens the AgentMux card in Connectors, which has the code field, and starts no sign-in of its own", async () => {
        (window as unknown as { api?: unknown }).api = { signOutThisBrowser: async () => {} };
        const openConnectors = vi.fn(async () => {});
        vi.doMock("@/app/store/section-panes", () => ({ openConnectors }));
        vi.resetModules();
        const { signInToAgentMuxCloud } = await import("./AgentMuxConnectPanel");
        await signInToAgentMuxCloud();
        expect(openConnectors).toHaveBeenCalledWith("accounts", "agentmux");
        expect(rpc.MuxBusLoginBeginCommand).not.toHaveBeenCalled();
    });
});

describe("signInToAgentMuxCloud clicked again", () => {
    afterEach(() => {
        vi.unstubAllEnvs();
        vi.clearAllMocks();
    });

    it("ends the waiting attempt without reporting it, and starts again", async () => {
        vi.stubEnv("VITE_MUXBUS_CLIENT_ID", "compiled-id");
        vi.stubEnv("VITE_MUXBUS_COGNITO_DOMAIN", "https://auth.compiled.test");
        vi.resetModules();
        (await import("@/util/platformutil")).setPlatform("win32");
        const { signInToAgentMuxCloud } = await import("./AgentMuxConnectPanel");
        const { notifications } = await import("@/app/store/flash-notifications");
        const ends: ((result: { success: boolean; email: string; error?: string }) => void)[] = [];
        rpc.MuxBusStatusCommand.mockResolvedValue(SIGNED_OUT);
        rpc.MuxBusLoginCommand.mockImplementation(() => new Promise((resolve) => ends.push(resolve)));
        rpc.MuxBusLoginCancelCommand.mockImplementation(async () => {
            ends[0]({ success: false, email: "", error: "this login attempt was superseded by a newer one" });
            return { cancelled: true };
        });

        const first = signInToAgentMuxCloud();
        await vi.waitFor(() => expect(ends).toHaveLength(1));
        const second = signInToAgentMuxCloud();
        await vi.waitFor(() => expect(ends).toHaveLength(2));
        ends[1]({ success: true, email: "person@example.test" });
        await Promise.all([first, second]);
        expect(notifications()).toEqual([]);
    });
});

describe("useMuxBusStatus after a refusal for a locked keyring", () => {
    afterEach(() => {
        vi.unstubAllEnvs();
        vi.clearAllMocks();
    });

    it("drops the refusal once the keyring is open", async () => {
        rpc.MuxBusStatusCommand.mockResolvedValue({ connected: true, valid: true });
        rpc.MuxBusCloudConfigCommand.mockResolvedValue({});
        rpc.MuxBusDisconnectCommand.mockRejectedValue(new Error("The keyring is locked. Unlock it first, then sign out."));
        const muxbus = await controller("compiled-id");
        const { acceptMuxbusDelivery } = await import("@/store/muxbus-delivery");
        acceptMuxbusDelivery({ state: "keyring_locked", keyring_locked: true, since_ms: 1 });
        await muxbus.disconnect();
        // As srv said it: no "Error:" or command name in front.
        expect(muxbus.error()).toBe("The keyring is locked. Unlock it first, then sign out.");
        acceptMuxbusDelivery({ state: "connected", keyring_locked: false, since_ms: 2 });
        expect(muxbus.error()).toBeNull();
    });

    const SAVE_REFUSED =
        "login succeeded but credentials couldn't be saved: keychain write failed: the keyring is locked — unlock your keyring with Unlock in the Vault";
    const REFUSED = "The keyring is locked. Unlock it first, then sign out.";

    async function refusedFirst() {
        rpc.MuxBusStatusCommand.mockResolvedValue({ connected: false, valid: false });
        rpc.MuxBusCloudConfigCommand.mockResolvedValue({});
        const muxbus = await controller("compiled-id");
        const { acceptMuxbusDelivery } = await import("@/store/muxbus-delivery");
        const keyring = (keyring_locked: boolean, since_ms: number) =>
            acceptMuxbusDelivery({ state: keyring_locked ? "keyring_locked" : "signed_out", keyring_locked, since_ms });
        return { muxbus, keyring };
    }

    it("keeps a sign-in the lock refused on screen, though the status reports no lock before a first sign-in", async () => {
        rpc.MuxBusLoginCommand.mockResolvedValue({ success: false, email: "", error: SAVE_REFUSED });
        const { muxbus, keyring } = await refusedFirst();
        keyring(false, 1);
        await muxbus.connect();
        expect(muxbus.error()).toContain("Unlock in the Vault");
        // Nor does a lock seen and lifted afterwards take it away: that is for a sign-out's refusal.
        keyring(true, 2);
        expect(muxbus.error()).toBe(SAVE_REFUSED);
        keyring(false, 3);
        expect(muxbus.error()).toBe(SAVE_REFUSED);
    });

    it("drops a sign-out refusal after the unlock also when the status said locked only after the refusal", async () => {
        rpc.MuxBusDisconnectCommand.mockRejectedValue(new Error(REFUSED));
        const { muxbus, keyring } = await refusedFirst();
        keyring(false, 1);
        await muxbus.disconnect();
        expect(muxbus.error()).toBe(REFUSED);
        keyring(true, 2);
        expect(muxbus.error()).toBe(REFUSED);
        keyring(false, 3);
        expect(muxbus.error()).toBeNull();
    });

    it("keeps a sign-out failure that had nothing to do with the lock", async () => {
        rpc.MuxBusDisconnectCommand.mockRejectedValue(new Error("muxbus.disconnect: the store could not be written"));
        const { muxbus, keyring } = await refusedFirst();
        keyring(false, 1);
        await muxbus.disconnect();
        expect(muxbus.error()).toBe("muxbus.disconnect: the store could not be written");
    });

    it("clears the old message at a new attempt", async () => {
        rpc.MuxBusDisconnectCommand.mockRejectedValue(new Error(REFUSED));
        rpc.MuxBusLoginCommand.mockResolvedValue({ success: false, email: "", error: "sign-in cancelled" });
        const { muxbus, keyring } = await refusedFirst();
        keyring(true, 1);
        await muxbus.disconnect();
        await muxbus.connect();
        expect(muxbus.error()).toBeNull();
    });
});
