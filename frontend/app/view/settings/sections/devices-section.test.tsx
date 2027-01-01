// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Settings › Paired devices: the list from `viewer.devices`, Can send, and Revoke. */

import { cleanup, fireEvent, render, screen, waitFor, within } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const listDevices = vi.fn();
const revoke = vi.fn();
const canSend = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ViewerDevicesCommand: (...args: unknown[]) => listDevices(...args),
        // The list of computers this one watches (watched-computers.tsx): none here.
        RemotePaneComputersCommand: async () => ({ computers: [] }),
        ViewerRevokeCommand: (...args: unknown[]) => revoke(...args),
        ViewerCanSendCommand: (...args: unknown[]) => canSend(...args),
        ListAgentDefinitionsCommand: () => Promise.resolve([]),
        SetConfigCommand: (...args: unknown[]) => setConfig(...args),
        PresenceStatusCommand: () => Promise.resolve({ state: "signed_out", since_ms: 0, record_version: 2 }),
        PinsListCommand: () => Promise.resolve({ lan: [], wan: [] }),
        ContactsViewCommand: () => Promise.resolve({ requests: [], contacts: [], blocked: [] }),
        JektInstallCardCommand: () => Promise.resolve({ card: "{}", name: "niche", instance: "i", key: "k", fingerprint: "ABCD" }),
        MuxBusStatusCommand: () => Promise.reject(new Error("no srv")),
        MuxBusCloudConfigCommand: () => Promise.reject(new Error("no srv")),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
const muxHandlers = new Map<string, () => void>();
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (event: string, handler: () => void) => {
        muxHandlers.set(event, handler);
        return () => muxHandlers.delete(event);
    },
}));
vi.mock("@/app/store/ws", () => ({ addWSReconnectHandler: () => {} }));
const setConfig = vi.fn();
let settings: Record<string, unknown> = {};
let firewall: { status: string } | null = null;
vi.mock("@/app/store/global", () => ({ settingsAtom: () => settings, lanFirewallAtom: () => firewall }));

import { onSrvInfo, UI_VERSION } from "@/app/store/srv-info";
import { ago, DevicesSection, DEVICES_SETTINGS } from "./devices-section";

const HOUR = 3_600_000;

describe("ago", () => {
    it("reads coarse and relative", () => {
        expect(ago(1_000, 30_000)).toBe("just now");
        expect(ago(0, 5 * 60_000)).toBe("5 min ago");
        expect(ago(0, 3 * HOUR)).toBe("3 h ago");
        // A clock behind never reads negative.
        expect(ago(5_000, 1_000)).toBe("just now");
    });
});

describe("DevicesSection", () => {
    beforeEach(() => {
        listDevices.mockReset();
        revoke.mockReset();
        canSend.mockReset();
        setConfig.mockReset();
        settings = {};
        firewall = null;
    });
    afterEach(() => cleanup());

    it("shows no lobby row, and Settings search leads to none", () => {
        listDevices.mockResolvedValue({ devices: [] });
        render(() => <DevicesSection />);
        expect(screen.queryByText("Lobby")).toBeNull();
        expect(Object.values(DEVICES_SETTINGS).map((entry) => entry.id)).not.toContain("devices.lobby");
    });

    it("lists each device with when it paired and was last seen", async () => {
        const now = Date.now();
        listDevices.mockResolvedValue({
            devices: [
                { device_id: "d1", device_name: "Pixel 9", created_ms: now - 2 * HOUR, last_seen_ms: now - 10 * 60_000 },
                { device_id: "d2", device_name: "Tablet", created_ms: now - 30_000, last_seen_ms: 0 },
            ],
        });
        render(() => <DevicesSection />);
        const pixel = (await screen.findByText("Pixel 9")).closest("tr")!;
        expect(within(pixel).getByText("2 h ago")).toBeInTheDocument();
        expect(within(pixel).getByText("10 min ago")).toBeInTheDocument();
        const tablet = screen.getByText("Tablet").closest("tr")!;
        expect(within(tablet).getByText("never")).toBeInTheDocument();
    });

    it("shows a device that paired, and drops one revoked elsewhere, when srv says the devices changed", async () => {
        const device = (id: string, name: string) => ({ device_id: id, device_name: name, created_ms: Date.now(), last_seen_ms: 0 });
        listDevices.mockResolvedValue({ devices: [device("d1", "Pixel 9")] });
        render(() => <DevicesSection />);
        await screen.findByText("Pixel 9");
        listDevices.mockResolvedValue({ devices: [device("d2", "Tablet")] });
        muxHandlers.get("viewerdevices:changed")!();
        await waitFor(() => {
            expect(screen.getByText("Tablet")).toBeInTheDocument();
            expect(screen.queryByText("Pixel 9")).not.toBeInTheDocument();
        });
        listDevices.mockResolvedValue({ devices: [device("d2", "Tablet"), device("d3", "Phone")] });
        muxHandlers.get("viewer:paired")!();
        await screen.findByText("Phone");
    });

    it("Revoke removes the device", async () => {
        listDevices.mockResolvedValue({
            devices: [{ device_id: "d1", device_name: "Pixel 9", created_ms: Date.now(), last_seen_ms: 0 }],
        });
        revoke.mockResolvedValue({ revoked: true, feeds_closed: 1 });
        render(() => <DevicesSection />);
        const row = (await screen.findByText("Pixel 9")).closest("tr")!;
        fireEvent.click(within(row).getByRole("button", { name: "Revoke" }));
        await waitFor(() => expect(screen.queryByText("Pixel 9")).not.toBeInTheDocument());
        expect(revoke).toHaveBeenCalledWith({}, { device_id: "d1" });
        expect(screen.getByText(/No mobile devices paired/)).toBeInTheDocument();
    });

    it("keeps the device and says so when Revoke fails", async () => {
        listDevices.mockResolvedValue({
            devices: [{ device_id: "d1", device_name: "Pixel 9", created_ms: Date.now(), last_seen_ms: 0 }],
        });
        revoke.mockRejectedValue(new Error("database is locked"));
        render(() => <DevicesSection />);
        const row = (await screen.findByText("Pixel 9")).closest("tr")!;
        fireEvent.click(within(row).getByRole("button", { name: "Revoke" }));
        expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't revoke Pixel 9: database is locked");
        expect(screen.getByText("Pixel 9")).toBeInTheDocument();
    });

    it("Can send is off until turned on, and turns on through viewer.can-send", async () => {
        listDevices.mockResolvedValue({
            devices: [
                { device_id: "d1", device_name: "Pixel 9", created_ms: Date.now(), last_seen_ms: 0, can_send: false, has_key: true },
            ],
        });
        canSend.mockResolvedValue({ can_send: true });
        render(() => <DevicesSection />);
        const toggle = await screen.findByRole("switch", { name: "Pixel 9 can send messages" });
        expect(toggle).toHaveAttribute("aria-checked", "false");
        fireEvent.click(toggle);
        await waitFor(() =>
            expect(screen.getByRole("switch", { name: "Pixel 9 can send messages" })).toHaveAttribute("aria-checked", "true")
        );
        expect(canSend).toHaveBeenCalledWith({}, { device_id: "d1", can_send: true });
    });

    it("a device without a key says Pair again instead of a switch", async () => {
        listDevices.mockResolvedValue({
            devices: [
                { device_id: "d1", device_name: "Old phone", created_ms: Date.now(), last_seen_ms: 0, can_send: false, has_key: false },
            ],
        });
        render(() => <DevicesSection />);
        const row = (await screen.findByText("Old phone")).closest("tr")!;
        expect(within(row).getByText("Pair again")).toBeInTheDocument();
        expect(within(row).queryByRole("switch")).not.toBeInTheDocument();
    });

    it("keeps the switch where it was and says why when the change fails", async () => {
        listDevices.mockResolvedValue({
            devices: [
                { device_id: "d1", device_name: "Pixel 9", created_ms: Date.now(), last_seen_ms: 0, can_send: false, has_key: true },
            ],
        });
        canSend.mockRejectedValue(new Error("Pixel 9 paired before devices had keys. Pair it again to let it send."));
        render(() => <DevicesSection />);
        const toggle = await screen.findByRole("switch", { name: "Pixel 9 can send messages" });
        fireEvent.click(toggle);
        expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't change Pixel 9: Pixel 9 paired before");
        expect(toggle).toHaveAttribute("aria-checked", "false");
    });

    it("says how to pair when nothing is paired", async () => {
        listDevices.mockResolvedValue({ devices: [] });
        render(() => <DevicesSection />);
        expect(await screen.findByText(/No mobile devices paired/)).toBeInTheDocument();
    });

    it("says what Windows Firewall does to other computers, with the setup button, only when it is a problem", async () => {
        listDevices.mockResolvedValue({ devices: [] });
        const { unmount } = render(() => <DevicesSection />);
        await screen.findByText("Cloud presence");
        expect(screen.queryByTestId("lan-firewall-notice")).toBeNull();
        unmount();
        firewall = { status: "needs-setup" };
        render(() => <DevicesSection />);
        expect(await screen.findByTestId("lan-firewall-notice")).toHaveTextContent("Not on the LAN");
        expect(screen.getByTestId("lan-firewall-setup")).toBeInTheDocument();
    });
    it("shows Cloud presence below the paired devices", async () => {
        listDevices.mockResolvedValue({ devices: [] });
        render(() => <DevicesSection />);
        expect(await screen.findByText("Sign in to publish")).toBeInTheDocument();
        expect(screen.getByText("Cloud presence")).toBeInTheDocument();
    });
    it("offers Share terminals with paired devices, off unless set", async () => {
        listDevices.mockResolvedValue({ devices: [] });
        render(() => <DevicesSection />);
        const toggle = await screen.findByRole("switch", { name: "Share terminals with paired devices" });
        expect(toggle).toHaveAttribute("aria-checked", "false");
        fireEvent.click(toggle);
        expect(setConfig).toHaveBeenCalledWith({}, { "viewer:shareterminals": true });
    });

    it("turning terminal sharing off clears the setting", async () => {
        settings = { "viewer:shareterminals": true };
        listDevices.mockResolvedValue({ devices: [] });
        render(() => <DevicesSection />);
        const toggle = await screen.findByRole("switch", { name: "Share terminals with paired devices" });
        expect(toggle).toHaveAttribute("aria-checked", "true");
        fireEvent.click(toggle);
        expect(setConfig).toHaveBeenCalledWith({}, { "viewer:shareterminals": null });
    });

    // SPEC_STATUSBAR_HIDE_MUXBUS_SETTING_2026_10_08.md
    it("offers the MuxBus Cloud status-bar toggle, on when the setting is absent", async () => {
        listDevices.mockResolvedValue({ devices: [] });
        render(() => <DevicesSection />);
        const toggle = await screen.findByRole("switch", { name: "Show AgentMux Cloud in the status bar" });
        expect(toggle).toHaveAttribute("aria-checked", "true");
    });

    it("turning it off writes statusbar:showmuxbuscloud = false", async () => {
        listDevices.mockResolvedValue({ devices: [] });
        render(() => <DevicesSection />);
        fireEvent.click(await screen.findByRole("switch", { name: "Show AgentMux Cloud in the status bar" }));
        expect(setConfig).toHaveBeenCalledWith({}, { "statusbar:showmuxbuscloud": false });
    });

    it("reads off when the setting is false", async () => {
        settings = { "statusbar:showmuxbuscloud": false };
        listDevices.mockResolvedValue({ devices: [] });
        render(() => <DevicesSection />);
        const toggle = await screen.findByRole("switch", { name: "Show AgentMux Cloud in the status bar" });
        expect(toggle).toHaveAttribute("aria-checked", "false");
    });

    it("offers Publish this computer to my devices, on when the setting is absent", async () => {
        listDevices.mockResolvedValue({ devices: [] });
        render(() => <DevicesSection />);
        const toggle = await screen.findByRole("switch", { name: "Publish this computer to my devices" });
        expect(toggle).toHaveAttribute("aria-checked", "true");
        fireEvent.click(toggle);
        expect(setConfig).toHaveBeenCalledWith({}, { "cloud:publishpresence": false });
    });

    it("reads Publish this computer off when the setting is false", async () => {
        settings = { "cloud:publishpresence": false };
        listDevices.mockResolvedValue({ devices: [] });
        render(() => <DevicesSection />);
        const toggle = await screen.findByRole("switch", { name: "Publish this computer to my devices" });
        expect(toggle).toHaveAttribute("aria-checked", "false");
    });

    it("offers Share what my agents are working on, on when the setting is absent", async () => {
        listDevices.mockResolvedValue({ devices: [] });
        render(() => <DevicesSection />);
        const toggle = await screen.findByRole("switch", { name: "Share what my agents are working on" });
        expect(toggle).toHaveAttribute("aria-checked", "true");
        fireEvent.click(toggle);
        expect(setConfig).toHaveBeenCalledWith({}, { "swarm:sharesummaries": false });
    });

    it("reads Share what my agents are working on off when the setting is false", async () => {
        settings = { "swarm:sharesummaries": false };
        listDevices.mockResolvedValue({ devices: [] });
        render(() => <DevicesSection />);
        const toggle = await screen.findByRole("switch", { name: "Share what my agents are working on" });
        expect(toggle).toHaveAttribute("aria-checked", "false");
    });
});


describe("DevicesSection in a cloud workspace", () => {
    beforeEach(() => {
        settings = {};
        listDevices.mockReset();
        listDevices.mockResolvedValue({ devices: [] });
        onSrvInfo({ version: UI_VERSION, serverKind: "web", caps: { "lan.discovery": "never", "relay.connect": "no", "container.agents": "no", "secrets.store": "workspace-files" } });
    });
    afterEach(() => {
        cleanup();
        onSrvInfo({ version: UI_VERSION });
    });

    it("says in one sentence that nothing can connect to it, and offers no switch or list that needs a connection", () => {
        render(() => <DevicesSection />);
        expect(screen.getByText("Phones and other computers can't connect to a cloud workspace yet.")).toBeTruthy();
        expect(document.querySelectorAll("[id^='setting-devices.']")).toHaveLength(3);
        for (const gone of ["Paired devices", "Computers you watch", "Hidden from devices", "Cloud presence", "Pinned senders", "This install's Jekt card"]) {
            expect(screen.queryByText(gone), gone).toBeNull();
        }
    });

    it("keeps what works in a workspace", () => {
        render(() => <DevicesSection />);
        for (const id of ["devices.tokenless_jekts", "devices.muxbus", "devices.statusbar_muxbus_cloud"]) {
            expect(document.getElementById(`setting-${id}`), id).not.toBeNull();
        }
    });
});
