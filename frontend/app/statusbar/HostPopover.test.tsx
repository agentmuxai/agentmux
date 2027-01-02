// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * HostPopoverPanel — Instance row removed, Data path is the file-manager link.
 * SPEC_STATUSBAR_HOST_POPOVER_INSTANCE_AND_OPEN_DATA_DIR_2026_09_25.md.
 */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@floating-ui/dom", () => ({
    autoUpdate: vi.fn(() => vi.fn()),
}));
vi.mock("@/app/platform/pane-overlay", () => ({
    useHiddenTabMarker: () => () => undefined,
    usePaneOverlay: vi.fn(),
}));
vi.mock("@/app/util/menu-position", () => ({
    computeMenuPosition: vi.fn(async () => ({
        style: { position: "fixed", left: "0px", top: "0px" },
    })),
}));
const hostName = vi.hoisted(() => ({ value: "niche" }));
vi.mock("@/store/global", () => ({
    getHostName: () => hostName.value,
    getApi: () => ({
        getAuthKey: () => "k",
        // The real CEF mapping, over the IPC mock below.
        openDataDirInFileManager: () => invokeCommandMock("open_in_file_manager", { target: "data" }),
        getHostInfo: () => invokeCommandMock("get_host_info", {}),
    }),
    lanInstancesAtom: () => [],
    lanDiscoveryErrorAtom: () => null,
    lanDiscoverabilityAtom: () => null,
    lanFirewallAtom: () => null,
    setLanDiscoveryErrorAtom: vi.fn(),
    settingsAtom: () => settingsMock(),
    viewerPairedAtom: () => null,
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
const hostFacts = vi.hoisted(() => ({ value: null as unknown }));
vi.mock("./host-facts", () => ({ useHostFacts: () => () => hostFacts.value }));
const openSettingsAt = vi.hoisted(() => vi.fn(async (_section: string) => {}));
vi.mock("@/app/view/settings/open-settings", () => ({ openSettingsAt }));
const devMode = vi.hoisted(() => ({ on: true }));
vi.mock("@/app/store/dev-mode", () => ({ devModeOn: () => devMode.on }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/view/accounts/AgentMuxConnectPanel", () => ({
    useMuxBusStatus: vi.fn(),
}));
vi.mock("qrcode", () => ({ default: { toCanvas: vi.fn() } }));
// The pairing list the pill reads: `list` is what srv answers, or null where this window cannot pair.
const pairingMock = vi.hoisted(() => ({ list: null as unknown }));
vi.mock("@/app/lan-pairing/lan-pairing-state", async (orig) => {
    const real = await orig<typeof import("@/app/lan-pairing/lan-pairing-state")>();
    return {
        ...real,
        pairingAvailable: () => pairingMock.list !== null,
        createPairingState: () => real.createPairingState(async () => pairingMock.list, false),
    };
});
vi.mock("@/app/store/agent-names", () => ({
    followAgentNames: vi.fn(),
    agentRoster: () => [{ id: "clare", slug: "clare", name: "Clare" }],
}));

const invokeCommandMock = vi.fn(async (_cmd: string, _args?: Record<string, unknown>): Promise<unknown> => null);
vi.mock("@/app/platform/ipc", () => ({
    invokeCommand: (cmd: string, args?: Record<string, unknown>) => invokeCommandMock(cmd, args),
}));

let platform: "win" | "mac" | "linux" = "win";
vi.mock("@/util/platformutil", () => ({
    isMacOS: () => platform === "mac",
    isLinux: () => platform === "linux",
    isWindows: () => platform === "win",
}));

import { useMuxBusStatus } from "@/app/view/accounts/AgentMuxConnectPanel";
import { HostPopover, HostPopoverPanel } from "./HostPopover";
import { onSrvInfo, UI_VERSION } from "@/app/store/srv-info";

const settingsMock = vi.fn((): Record<string, unknown> => ({}));

const DATA_DIR = "C:\\Users\\me\\.agentmux\\channels\\stable\\data";

const hostInfo = {
    hostname: "niche",
    os: "Windows x86_64",
    localIp: "198.51.100.20",
    version: "0.57.5",
    dataDir: DATA_DIR,
    pid: 4242,
    ports: { ipc: "127.0.0.1:1", web: "127.0.0.1:2", ws: "127.0.0.1:3", devtools: "127.0.0.1:4" },
};

const muxbus = {
    status: () => null,
    loading: () => false,
    signingIn: () => false,
    error: () => null,
    codeWanted: () => false,
    submitCode: async () => true,
    canUseCodeInstead: () => false,
    useCodeInstead: async () => {},
    signInUrl: () => null,
    refresh: async () => {},
    connect: async () => {},
    cancel: () => {},
    isConfigured: () => false,
} as any;

function renderPanel(mux = muxbus, extra: Record<string, unknown> = {}) {
    return render(() => (
        <HostPopoverPanel
            anchor={null}
            onClose={() => {}}
            hostname="niche"
            hostInfo={() => hostInfo}
            lanInstances={() => []}
            lanCount={() => 0}
            lanDiscoveryEnabled={() => false}
            lanDiscoveryError={() => null}
            lanDiscoverability={() => null}
            lanFirewall={() => null}
            onLanToggle={() => {}}
            muxbus={mux}
            {...(extra as any)}
        />
    ));
}

describe("Data-path link — balanced line breaks (stylesheet contract)", () => {
    // jsdom has no line layout; the behaviour was measured live via CDP
    // (spec §4.1). Guard the two declarations it depends on.
    it("breaks anywhere and balances lines", async () => {
        const { readFileSync } = await import("node:fs");
        const { join } = await import("node:path");
        const scss = readFileSync(join(__dirname, "StatusBar.scss"), "utf8");
        const start = scss.search(/^\s*\.status-bar-popover-link\s*\{/m);
        const body = scss.slice(start, scss.indexOf("}", start));
        expect(body).toMatch(/word-break:\s*break-all;/);
        expect(body).toMatch(/text-wrap:\s*balance;/);
        expect(body).not.toMatch(/text-overflow|max-width/);
    });
});

describe("HostPopoverPanel — Instance row and Data-path link", () => {
    beforeEach(() => {
        platform = "win";
        invokeCommandMock.mockReset();
        invokeCommandMock.mockResolvedValue(null);
    });

    afterEach(() => {
        cleanup();
    });

    it("shows the DevTools port only in dev mode, and keeps the other ports", () => {
        renderPanel();
        expect(screen.getByText("DevTools")).toBeInTheDocument();
        cleanup();
        devMode.on = false;
        try {
            renderPanel();
            expect(screen.queryByText("DevTools")).not.toBeInTheDocument();
            for (const row of ["IPC", "Backend", "WS"]) expect(screen.getByText(row)).toBeInTheDocument();
        } finally {
            devMode.on = true;
        }
    });

    it("no longer renders an Instance row", () => {
        renderPanel();
        expect(screen.queryByText("Instance")).not.toBeInTheDocument();
        // Neighbouring rows are still there.
        expect(screen.getByText("PID")).toBeInTheDocument();
        expect(screen.getByText("Data")).toBeInTheDocument();
    });

    it("renders the Data path as a button whose only content is the path (no icon)", () => {
        renderPanel();
        const link = screen.getByRole("button", { name: DATA_DIR });
        expect(link.tagName).toBe("BUTTON");
        expect(link).toHaveClass("status-bar-popover-link");
        expect(link.textContent).toBe(DATA_DIR);
        expect(link.children).toHaveLength(0);
        // Full text, never truncated.
        expect(link.style.textOverflow).toBe("");
        expect(link.style.maxWidth).toBe("");
    });

    it("clicking the path opens the data dir via a target, never the path string", async () => {
        renderPanel();
        fireEvent.click(screen.getByRole("button", { name: DATA_DIR }));
        await waitFor(() => expect(invokeCommandMock).toHaveBeenCalledTimes(1));
        expect(invokeCommandMock).toHaveBeenCalledWith("open_in_file_manager", { target: "data" });
    });

    it("shows the error inline when opening fails", async () => {
        invokeCommandMock.mockRejectedValueOnce("No file manager handler found (tried xdg-open and gio)");
        renderPanel();
        fireEvent.click(screen.getByRole("button", { name: DATA_DIR }));
        expect(await screen.findByText(/Couldn't open folder: No file manager handler found/)).toBeInTheDocument();
    });

    it.each([
        ["win", "Reveal in File Explorer"],
        ["mac", "Reveal in Finder"],
        ["linux", "Open in File Manager"],
    ] as const)("tooltip on %s names the action (the path itself is shown in full)", (os, label) => {
        platform = os;
        renderPanel();
        expect(screen.getByRole("button", { name: DATA_DIR })).toHaveAttribute("data-tip", label);
    });
});

describe("HostPopoverPanel — pairing a mobile device", () => {
    afterEach(() => {
        cleanup();
    });

    // The old QR carried the instance's full auth key in an
    // `agentmux://connect` link; "Pair a mobile device" replaces it (agentmux-mobile's
    // SPEC_AGENT_STATUS_AND_LIVE_PANE_FEED_2026_10_07 §13.2).
    it("offers Pair a mobile device and no longer shows the auth-key QR", () => {
        renderPanel(muxbus, { lanDiscoveryEnabled: () => true });
        fireEvent.click(screen.getByRole("button", { name: "Pair a mobile device" }));
        expect(screen.getByRole("button", { name: "Show the QR code" })).toBeEnabled();
        expect(screen.queryByRole("button", { name: "Show QR code" })).not.toBeInTheDocument();
        expect(document.body.innerHTML).not.toContain("agentmux://connect");
    });

    it("explains that pairing needs LAN discovery while it is off", () => {
        renderPanel();
        fireEvent.click(screen.getByRole("button", { name: "Pair a mobile device" }));
        expect(screen.getByRole("button", { name: "Show the QR code" })).toBeDisabled();
        expect(screen.getByText(/Turn on LAN discovery to pair a mobile device/)).toBeInTheDocument();
    });
});

describe("HostPopoverPanel — MuxBus Cloud row", () => {
    afterEach(() => {
        cleanup();
    });

    const cloud = (status: Record<string, unknown>, connect = vi.fn(async () => {})) =>
        ({
            ...muxbus,
            isConfigured: () => true,
            status: () => ({ cognitoDomain: "", expiresAt: 0, ...status }),
            connect,
        }) as any;

    // SPEC_CLOUD_SETTINGS_DISCOVERY_2026_09_27.md §3.5: a sign-in srv reports
    // as dead reads "Sign in again" with its email, even while its token
    // lasts, and runs the same connect action as a first sign-in.
    it("a dead sign-in offers Sign in again with the stored email", async () => {
        const connect = vi.fn(async () => {});
        renderPanel(cloud({ connected: true, valid: true, needsReauth: true, email: "me@example.com" }, connect));
        expect(screen.getByText("me@example.com")).toBeInTheDocument();
        expect(screen.queryByRole("button", { name: "Disconnect" })).not.toBeInTheDocument();
        fireEvent.click(screen.getByRole("button", { name: "Sign in again" }));
        await waitFor(() => expect(connect).toHaveBeenCalledTimes(1));
    });

    it("an expired but live sign-in still reads Expired — re-login", () => {
        renderPanel(cloud({ connected: true, valid: false, needsReauth: false, email: "me@example.com" }));
        expect(screen.getByRole("button", { name: "Expired — re-login" })).toBeInTheDocument();
        expect(screen.queryByRole("button", { name: "Sign in again" })).not.toBeInTheDocument();
    });

    it("a working sign-in shows the email and Disconnect", () => {
        renderPanel(cloud({ connected: true, valid: true, needsReauth: false, email: "me@example.com" }));
        expect(screen.getByText("me@example.com")).toBeInTheDocument();
        expect(screen.getByRole("button", { name: "Disconnect" })).toBeInTheDocument();
    });
});

// SPEC_STATUSBAR_HIDE_MUXBUS_SETTING_2026_10_08.md: `statusbar:showmuxbuscloud`
// hides MuxBus Cloud (the dot and the sign-in block) and nothing else.
describe("MuxBus Cloud visibility setting", () => {
    const signedIn = {
        ...muxbus,
        isConfigured: () => true,
        status: () => ({ connected: true, valid: true, needsReauth: false, email: "me@example.com" }),
        disconnect: async () => {},
    } as any;

    beforeEach(() => {
        settingsMock.mockReset();
        settingsMock.mockReturnValue({});
    });
    afterEach(() => {
        cleanup();
        vi.useRealTimers();
    });

    it("panel: the cloud block shows when the setting is absent", () => {
        renderPanel(signedIn);
        expect(screen.getByText("MuxBus Cloud")).toBeInTheDocument();
    });

    it("panel: hides the whole cloud block when false, and keeps the rest", () => {
        renderPanel(signedIn, { showMuxbusCloud: () => false, lanDiscoveryEnabled: () => true });
        expect(screen.queryByText("MuxBus Cloud")).not.toBeInTheDocument();
        expect(screen.queryByText("me@example.com")).not.toBeInTheDocument();
        expect(screen.queryByRole("button", { name: "Disconnect" })).not.toBeInTheDocument();
        // The Ports section and the LAN part are untouched.
        expect(screen.getByText("IPC")).toBeInTheDocument();
        expect(screen.getByRole("button", { name: "Pair a mobile device" })).toBeInTheDocument();
    });

    it("panel: hides the sign-in prompt and the keychain notice for a signed-out user", () => {
        platform = "mac";
        const signedOut = { ...muxbus, isConfigured: () => true, status: () => ({ connected: false, valid: false, needsReauth: false, email: "" }) } as any;
        renderPanel(signedOut, { showMuxbusCloud: () => false });
        expect(screen.queryByRole("button", { name: "Sign in" })).not.toBeInTheDocument();
        expect(screen.queryByText(/Keychain/)).not.toBeInTheDocument();
        platform = "win";
    });

    const renderTrigger = (mux: any) => {
        vi.mocked(useMuxBusStatus).mockReturnValue(mux);
        return render(() => <HostPopover />);
    };

    it("trigger: shows the dot when the setting is absent", () => {
        const { container } = renderTrigger(signedIn);
        expect(container.querySelector(".status-muxbus-dot")).not.toBeNull();
    });

    it("trigger: no dot when false, but the LAN diamond and hostname stay", () => {
        settingsMock.mockReturnValue({ "statusbar:showmuxbuscloud": false });
        const { container } = renderTrigger(signedIn);
        expect(container.querySelector(".status-muxbus-dot")).toBeNull();
        expect(container.querySelector(".status-lan-diamond")).not.toBeNull();
        expect(screen.getByText("niche")).toBeInTheDocument();
    });

    it("trigger: a highlight runs along the LAN diamond while LAN is on and searching, and not when it is off", () => {
        settingsMock.mockReturnValue({ "network:lan_discovery": true });
        const on = renderTrigger(signedIn);
        const diamond = on.container.querySelector(".status-lan-diamond") as HTMLElement;
        expect(diamond.querySelector(".status-connecting-ring")).not.toBeNull();
        expect(diamond.getAttribute("aria-label")).toBe("LAN discovery on — searching for other computers");
        cleanup();
        settingsMock.mockReturnValue({ "network:lan_discovery": false });
        const off = renderTrigger(signedIn);
        expect(off.container.querySelector(".status-lan-diamond .status-connecting-ring")).toBeNull();
    });

    it("trigger: a highlight runs around the cloud dot while it signs in or reconnects, and not when connected or signed out", () => {
        const dot = (c: HTMLElement) => c.querySelector(".status-muxbus-dot") as HTMLElement;
        const signingIn = renderTrigger({ ...signedIn, signingIn: () => true, status: () => ({ connected: false, valid: false, needsReauth: false, email: "" }) });
        expect(dot(signingIn.container).querySelector(".status-connecting-ring")).not.toBeNull();
        expect(dot(signingIn.container).getAttribute("aria-label")).toBe("Connecting to AgentMux Cloud");
        cleanup();
        // A sign-out in flight sets `loading` too, but it is not a connection attempt.
        const signingOut = renderTrigger({ ...signedIn, loading: () => true, status: () => ({ connected: false, valid: false, needsReauth: false, email: "" }) });
        expect(dot(signingOut.container).querySelector(".status-connecting-ring")).toBeNull();
        cleanup();
        const linkDown = renderTrigger({ ...signedIn, status: () => ({ connected: false, valid: true, needsReauth: false, email: "me@example.com" }) });
        expect(dot(linkDown.container).querySelector(".status-connecting-ring")).not.toBeNull();
        cleanup();
        const connected = renderTrigger(signedIn);
        expect(dot(connected.container).querySelector(".status-connecting-ring")).toBeNull();
        cleanup();
        const signedOut = renderTrigger({ ...signedIn, status: () => ({ connected: false, valid: false, needsReauth: false, email: "" }) });
        expect(dot(signedOut.container).querySelector(".status-connecting-ring")).toBeNull();
    });

    const request = {
        sid: "s1",
        role: "asked",
        phase: "hello",
        install_id: "amx-pat",
        person_id: "loc:2",
        name: "Pat",
        host: "pats-laptop",
        mode: "type",
        code: null,
        tries_left: 3,
        my_relation: null,
        their_relation: null,
        failed: null,
        expires_at: Math.floor(Date.now() / 1000) + 90,
    };
    const pairingList = (sessions: unknown[]) => ({ me: { install_id: "amx-me", person_id: "loc:1", name: "Sam" }, sessions, pairings: [], refusals: [], legacy: [] });

    it("trigger: a pairing request waiting shows its count on the pill, and no count when nothing waits", async () => {
        pairingMock.list = pairingList([request]);
        const waiting = renderTrigger(signedIn);
        const badge = await waiting.findByTestId("status-pairing-badge");
        expect(badge.textContent).toBe("1");
        expect(badge.getAttribute("aria-label")).toBe("1 pairing waiting for you in the network panel");
        cleanup();
        pairingMock.list = pairingList([]);
        const quiet = renderTrigger(signedIn);
        await waitFor(() => expect(quiet.container.querySelector(".status-lan-diamond")).not.toBeNull());
        expect(quiet.container.querySelector(".status-pairing-badge")).toBeNull();
        cleanup();
        pairingMock.list = null;
        expect(renderTrigger(signedIn).container.querySelector(".status-pairing-badge")).toBeNull();
    });

    it("trigger: a request to pair opens the network panel once, with its Pair and Ignore, and closing it does not bring it back for the same request", async () => {
        pairingMock.list = pairingList([request]);
        renderTrigger(signedIn);
        const panel = await screen.findByTestId("lan-pair-request");
        expect(panel.textContent).toContain("Pat (claimed) on pats-laptop wants to pair");
        expect(screen.getByRole("dialog", { name: "Host info" })).toBeInTheDocument();
        fireEvent.keyDown(document.body, { key: "Escape" });
        await waitFor(() => expect(screen.queryByRole("dialog", { name: "Host info" })).toBeNull());
        await new Promise((r) => setTimeout(r, 20));
        expect(screen.queryByRole("dialog", { name: "Host info" })).toBeNull();
        pairingMock.list = null;
    });

    it("trigger: a request that waits while the pill has no host name yet opens nothing", async () => {
        pairingMock.list = pairingList([request]);
        hostName.value = "unknown";
        try {
            renderTrigger(signedIn);
            await new Promise((r) => setTimeout(r, 30));
            expect(screen.queryByRole("dialog")).toBeNull();
        } finally {
            hostName.value = "niche";
            pairingMock.list = null;
        }
    });

    it("panel: the request is answered in the network panel, as a panel inside it", async () => {
        pairingMock.list = pairingList([request]);
        const { createPairingState } = await import("@/app/lan-pairing/lan-pairing-state");
        const state = createPairingState();
        renderPanel(muxbus, { pairing: state, lanDiscoveryEnabled: () => true });
        const panel = await screen.findByTestId("lan-pair-request");
        expect(panel.textContent).toContain("Pat (claimed) on pats-laptop wants to pair");
        expect(screen.getByRole("button", { name: "Pair" })).toBeInTheDocument();
        pairingMock.list = null;
    });

    it("trigger: a request from the Swarm opens the network panel, and a second one does not close it", async () => {
        const { requestHostPopover } = await import("./host-popover-request");
        const { queryByRole } = renderTrigger(signedIn);
        expect(queryByRole("dialog")).toBeNull();
        requestHostPopover();
        await waitFor(() => expect(screen.getByRole("dialog", { name: "Host info" })).toBeInTheDocument());
        requestHostPopover();
        await new Promise((r) => setTimeout(r, 20));
        expect(screen.getByRole("dialog", { name: "Host info" })).toBeInTheDocument();
    });

    it("trigger: a request while the pill is hidden (no host name yet) opens nothing, now or when the name arrives", async () => {
        const { requestHostPopover } = await import("./host-popover-request");
        hostName.value = "unknown";
        try {
            renderTrigger(signedIn);
            invokeCommandMock.mockClear();
            requestHostPopover();
            await new Promise((r) => setTimeout(r, 20));
            expect(screen.queryByRole("dialog")).toBeNull();
            // The open path was never taken, so nothing is left open for when the name arrives.
            expect(invokeCommandMock).not.toHaveBeenCalledWith("get_host_info", expect.anything());
        } finally {
            hostName.value = "niche";
        }
    });

    it("panel: no pairing block where this window cannot pair", () => {
        pairingMock.list = null;
        renderPanel(muxbus, { lanDiscoveryEnabled: () => true });
        expect(screen.queryByTestId("lan-pair-section")).toBeNull();
    });

    it("trigger: does not poll the cloud status while hidden", () => {
        vi.useFakeTimers();
        settingsMock.mockReturnValue({ "statusbar:showmuxbuscloud": false });
        const refresh = vi.fn(async () => {});
        renderTrigger({ ...signedIn, refresh });
        vi.advanceTimersByTime(180_000);
        expect(refresh).not.toHaveBeenCalled();
    });

    it("trigger: polls while shown", () => {
        vi.useFakeTimers();
        const refresh = vi.fn(async () => {});
        renderTrigger({ ...signedIn, refresh });
        expect(refresh).toHaveBeenCalledTimes(1);
        vi.advanceTimersByTime(60_000);
        expect(refresh).toHaveBeenCalledTimes(2);
    });
});

describe("HostPopoverPanel — many LAN peers on a short window", () => {
    afterEach(() => {
        cleanup();
    });

    // Clare@stockroom, macOS look check of #7002: four open peers made the popover 795 px tall in a 750 px
    // window, so its top went off the window. jsdom has no layout; guard the structure and the two declarations.
    it("keeps the peer list in its own scroll area, between the peer count and the MuxBus section", () => {
        renderPanel(muxbus, {
            lanDiscoveryEnabled: () => true,
            lanCount: () => 1,
            lanInstances: () => [
                { hostname: "peer-a", ip: "203.0.113.30", version: "0.60.26", channel: "stable", agents: [] },
            ],
        });
        const area = screen.getByTestId("lan-peers-scroll");
        expect(area).toHaveClass("host-popover-peers");
        expect(area.previousElementSibling).toHaveTextContent("1 peer");
    });

    it("caps the scroll area at the window's room over the chrome zoom, and the popover fits the window", async () => {
        const { readFileSync } = await import("node:fs");
        const { join } = await import("node:path");
        const scss = readFileSync(join(__dirname, "_lan-peer-row.scss"), "utf8");
        const start = scss.search(/^\s*\.host-popover-peers\s*\{/m);
        const body = scss.slice(start, scss.indexOf("}", start));
        expect(body).toMatch(/max-height:[^;]*100vh[^;]*var\(--zoomfactor/);
        expect(body).toMatch(/overflow-y:\s*auto;/);
        const tsx = readFileSync(join(__dirname, "HostPopover.tsx"), "utf8");
        expect(tsx).toMatch(/class="status-bar-popover host-popover"\s+fitHeight/);
    });
});

describe("HostPopoverPanel — undiscoverable warning", () => {
    afterEach(() => {
        cleanup();
    });

    // Atrium, 2026-10-01: it listed three peers while none of them listed it.
    it("warns that other machines cannot see this one, even with peers listed", () => {
        renderPanel(muxbus, {
            lanDiscoveryEnabled: () => true,
            lanCount: () => 3,
            lanDiscoverability: () => ({ state: "undiscoverable", missing: ["198.51.100.23"], rebuilds: 2 }),
        });
        const row = screen.getByTestId("lan-undiscoverable");
        expect(row).toHaveTextContent("Other machines can't see this one");
        expect(row).toHaveTextContent("UDP 5353");
        expect(row).toHaveTextContent("keeps retrying");
        expect(row).toHaveTextContent("2 so far");
    });

    it("shows nothing when discoverable, when LAN is off, or when there is no verdict", () => {
        renderPanel(muxbus, {
            lanDiscoveryEnabled: () => true,
            lanDiscoverability: () => ({ state: "healthy", missing: [], rebuilds: 0 }),
        });
        expect(screen.queryByTestId("lan-undiscoverable")).not.toBeInTheDocument();
        cleanup();

        renderPanel(muxbus, {
            lanDiscoveryEnabled: () => false,
            lanDiscoverability: () => ({ state: "undiscoverable", missing: ["198.51.100.23"], rebuilds: 1 }),
        });
        expect(screen.queryByTestId("lan-undiscoverable")).not.toBeInTheDocument();
        cleanup();

        renderPanel(muxbus, { lanDiscoveryEnabled: () => true, lanDiscoverability: () => null });
        expect(screen.queryByTestId("lan-undiscoverable")).not.toBeInTheDocument();
    });
});

describe("HostPopoverPanel — firewall warning", () => {
    afterEach(() => {
        cleanup();
    });

    it("explains a missing firewall rule while LAN is on", () => {
        renderPanel(muxbus, {
            lanDiscoveryEnabled: () => true,
            lanFirewall: () => ({ status: "needs-setup", adapters: [], localRulesIgnored: false }),
        });
        const row = screen.getByTestId("lan-firewall");
        expect(row).toHaveTextContent("Not on the LAN");
        expect(row).toHaveTextContent("Windows Firewall");
    });

    // Codex P1 on #4151: peers prove we received discovery traffic, not that anyone
    // can connect to us, so the warning shows with peers listed too, matching the
    // status bar, which keeps both facts.
    it("shows the firewall warning even when peers are listed", () => {
        for (const status of ["needs-setup", "blocked"] as const) {
            renderPanel(muxbus, {
                lanDiscoveryEnabled: () => true,
                lanCount: () => 2,
                lanFirewall: () => ({ status, adapters: [], localRulesIgnored: false }),
            });
            expect(screen.getByTestId("lan-firewall")).toBeInTheDocument();
            cleanup();
        }
    });

    it("names a Public network and a managed firewall", () => {
        renderPanel(muxbus, {
            lanDiscoveryEnabled: () => true,
            lanFirewall: () => ({ status: "public-network", adapters: [], localRulesIgnored: false }),
        });
        expect(screen.getByTestId("lan-firewall")).toHaveTextContent("Public");
        cleanup();
        renderPanel(muxbus, {
            lanDiscoveryEnabled: () => true,
            lanFirewall: () => ({ status: "managed", adapters: [], localRulesIgnored: true }),
        });
        expect(screen.getByTestId("lan-firewall")).toHaveTextContent("administrator");
    });

    it("shows nothing when the firewall is fine, off, absent, or LAN is off", () => {
        for (const status of ["ok", "off"] as const) {
            renderPanel(muxbus, {
                lanDiscoveryEnabled: () => true,
                lanFirewall: () => ({ status, adapters: [], localRulesIgnored: false }),
            });
            expect(screen.queryByTestId("lan-firewall")).not.toBeInTheDocument();
            cleanup();
        }
        renderPanel(muxbus, { lanDiscoveryEnabled: () => true, lanFirewall: () => null });
        expect(screen.queryByTestId("lan-firewall")).not.toBeInTheDocument();
        cleanup();
        renderPanel(muxbus, {
            lanDiscoveryEnabled: () => false,
            lanFirewall: () => ({ status: "blocked", adapters: [], localRulesIgnored: false }),
        });
        expect(screen.queryByTestId("lan-firewall")).not.toBeInTheDocument();
    });
});

describe("sameMachine", () => {
    it("is true only for the same, non-empty name, in any case", async () => {
        const { sameMachine } = await import("./HostPopover");
        expect(sameMachine("Box", "box")).toBe(true);
        expect(sameMachine("box", "other")).toBe(false);
        expect(sameMachine("", "")).toBe(false);
        expect(sameMachine(undefined, "box")).toBe(false);
    });
});

describe("HostPopoverPanel — the network block without the host's facts (the Headless page in a browser)", () => {
    afterEach(() => {
        cleanup();
        openSettingsAt.mockClear();
        hostFacts.value = null;
    });

    it("says which addresses and port it announces on once the daemon runs, and nothing before", () => {
        renderPanel(muxbus, { lanDiscoveryEnabled: () => true });
        expect(screen.queryByTestId("lan-announced")).toBeNull();
        cleanup();
        hostFacts.value = { lan: { wanted: true, running: true, port: 7001, addresses: ["203.0.113.20", "203.0.113.4"], health: "healthy", missing: [] }, installed_ms: null, shared_folder: null };
        renderPanel(muxbus, { lanDiscoveryEnabled: () => true });
        expect(screen.getByTestId("lan-announced")).toHaveTextContent("Announces on203.0.113.20, 203.0.113.4 · port 7001");
        cleanup();
        hostFacts.value = { lan: { wanted: true, running: false, port: null, addresses: [], health: "down", missing: [] }, installed_ms: null, shared_folder: null };
        renderPanel(muxbus, { lanDiscoveryEnabled: () => true });
        expect(screen.queryByTestId("lan-announced")).toBeNull();
    });

    it("still offers the LAN switch, the publish switch and the settings link when no host facts came", () => {
        renderPanel(muxbus, { hostInfo: () => null });
        expect(screen.getByRole("switch", { name: "LAN discovery" })).toBeInTheDocument();
        expect(screen.getByTestId("network-settings-link")).toBeInTheDocument();
        expect(screen.getByTestId("lan-this-computer")).toHaveTextContent("niche");
        // The host's own facts stay out: they would describe another machine.
        expect(screen.queryByText("PID")).toBeNull();
        expect(screen.queryByText("IPC")).toBeNull();
    });

    it("the LAN switch turns discovery on from a page with no host facts", () => {
        const onLanToggle = vi.fn();
        renderPanel(muxbus, { hostInfo: () => null, onLanToggle });
        fireEvent.click(screen.getByRole("switch", { name: "LAN discovery" }));
        expect(onLanToggle).toHaveBeenCalledWith(true);
    });

    it("says what this computer is on the LAN as and whether it is listening", () => {
        renderPanel(muxbus, { lanDiscoveryEnabled: () => false });
        expect(screen.getByTestId("lan-state")).toHaveTextContent("Off: other computers can't find this one");
        cleanup();
        renderPanel(muxbus, { lanDiscoveryEnabled: () => true });
        expect(screen.getByTestId("lan-state")).toHaveTextContent("On and listening; no other computer found yet");
        cleanup();
        renderPanel(muxbus, {
            lanDiscoveryEnabled: () => true,
            lanDiscoverability: () => ({ state: "undiscoverable", missing: [], rebuilds: 0 }),
        });
        expect(screen.getByTestId("lan-state")).toHaveTextContent("other computers can't see this one");
    });

    it("the publish switch follows the setting (on unless it is false) and changes it", () => {
        const onPublishToggle = vi.fn();
        renderPanel(muxbus, { publishPresence: () => true, onPublishToggle });
        const sw = screen.getByRole("switch", { name: "Publish to my devices" });
        expect(sw).toHaveAttribute("aria-checked", "true");
        fireEvent.click(sw);
        expect(onPublishToggle).toHaveBeenCalledWith(false);
        cleanup();
        renderPanel(muxbus, { publishPresence: () => false, onPublishToggle });
        expect(screen.getByRole("switch", { name: "Publish to my devices" })).toHaveAttribute("aria-checked", "false");
    });

    it("has no publish switch when the panel is given no handler for it", () => {
        renderPanel(muxbus);
        expect(screen.queryByRole("switch", { name: "Publish to my devices" })).toBeNull();
    });

    it("the link closes the panel and opens the Devices settings", () => {
        const onClose = vi.fn();
        renderPanel(muxbus, { onClose });
        fireEvent.click(screen.getByTestId("network-settings-link"));
        expect(onClose).toHaveBeenCalled();
        expect(openSettingsAt).toHaveBeenCalledWith("devices");
    });
});

describe("HostPopoverPanel — the LAN switch follows the server's capability table", () => {
    it("shows the switch for each kind that offers discovery, and before the server has said what it offers", async () => {
        const { onSrvInfo, UI_VERSION } = await import("@/app/store/srv-info");
        for (const caps of [undefined, { "lan.discovery": "opt-in" }, { "lan.discovery": "asked-at-setup" }]) {
            onSrvInfo({ version: UI_VERSION, serverKind: "desktop", caps });
            renderPanel();
            expect(screen.queryByRole("switch", { name: "LAN discovery" })).not.toBeNull();
            cleanup();
        }
    });

    it("leaves the switch out where the table says discovery is never offered", async () => {
        const { onSrvInfo, UI_VERSION } = await import("@/app/store/srv-info");
        onSrvInfo({ version: UI_VERSION, serverKind: "web", caps: { "lan.discovery": "never" } });
        renderPanel();
        expect(screen.queryByRole("switch", { name: "LAN discovery" })).toBeNull();
    });
});


describe("in a cloud workspace", () => {
    beforeEach(() => {
        cleanup();
        onSrvInfo({ version: UI_VERSION, serverKind: "web", caps: { "lan.discovery": "never", "relay.connect": "no", "container.agents": "no", "secrets.store": "workspace-files" } });
        vi.mocked(useMuxBusStatus).mockReturnValue(muxbus);
    });
    afterEach(() => {
        cleanup();
        onSrvInfo({ version: UI_VERSION });
    });

    it("the panel says nothing can connect to it, in place of the LAN state and the publish switch", () => {
        renderPanel(muxbus, { onPublishToggle: () => {} });
        expect(screen.getByTestId("workspace-unreachable").textContent).toBe("Phones and other computers can't connect to a cloud workspace yet.");
        expect(screen.queryByTestId("lan-state")).toBeNull();
        expect(screen.queryByTestId("publish-presence")).toBeNull();
    });

    it("the pill has no LAN mark", () => {
        const { container } = render(() => <HostPopover />);
        expect(container.querySelector(".status-hostname")?.textContent).toBe("niche");
        expect(container.querySelector(".status-lan-diamond")).toBeNull();
    });
});

it("elsewhere the panel keeps the LAN state and the publish switch, and the pill its mark", () => {
    vi.mocked(useMuxBusStatus).mockReturnValue(muxbus);
    renderPanel(muxbus, { onPublishToggle: () => {} });
    expect(screen.queryByTestId("workspace-unreachable")).toBeNull();
    expect(screen.getByTestId("lan-state")).toBeTruthy();
    expect(screen.getByTestId("publish-presence")).toBeTruthy();
    cleanup();
    const { container } = render(() => <HostPopover />);
    expect(container.querySelector(".status-lan-diamond")).not.toBeNull();
    cleanup();
});

describe("HostPopoverPanel — text about the server's system", () => {
    afterEach(() => {
        cleanup();
        onSrvInfo({ version: UI_VERSION });
    });

    const signedOut = { ...muxbus, isConfigured: () => true } as any;
    const shownOn = (server: string | undefined) => {
        onSrvInfo({ version: UI_VERSION, platform: server });
        renderPanel(signedOut, { lanDiscoveryEnabled: () => false });
        const text = document.body.textContent ?? "";
        const tips = [...document.body.querySelectorAll("[data-tip]")].map((e) => e.getAttribute("data-tip")).join("\n");
        cleanup();
        return { text, tips };
    };

    it("names the sign-in's key store by the server's system, not the page's", () => {
        platform = "win";
        expect(shownOn("darwin").text).toContain("Keychain");
        expect(shownOn("linux").text).toContain("keyring");
        platform = "mac";
        expect(shownOn("win32").text).not.toMatch(/Keychain|keyring/);
        expect(shownOn(undefined).text).not.toMatch(/Keychain|keyring/);
        platform = "win";
    });

    it("warns of a system's own prompt on the LAN button only there", () => {
        expect(shownOn("win32").tips).toContain("Windows Firewall");
        expect(shownOn("darwin").tips).toContain("macOS may ask");
        expect(shownOn("linux").tips).not.toMatch(/Windows|macOS/);
        expect(shownOn(undefined).tips).not.toMatch(/Windows|macOS/);
    });
});
