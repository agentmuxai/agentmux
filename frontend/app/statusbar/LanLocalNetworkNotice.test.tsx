// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The macOS Local Network notice: only for that cause with LAN on, its button only where it can open this Mac's settings,
// and the words for the desktop app or Headless.

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ surface: "desktop" as "desktop" | "web", mac: true, openExternal: vi.fn() }));
vi.mock("@/util/host-caps", () => ({ hostSurface: () => h.surface }));
vi.mock("@/util/platformutil", () => ({ isMacOS: () => h.mac }));
vi.mock("@/util/app-api", () => ({ getApi: () => ({ openExternal: h.openExternal }) }));

import type { LanDiscoverability } from "@/types/rpc/LanDiscoverability";
import { canOpenLocalNetworkSettings, LanLocalNetworkNotice, LOCAL_NETWORK_SETTINGS_URL } from "./LanLocalNetworkNotice";

const blocked: LanDiscoverability = { state: "undiscoverable", missing: [], rebuilds: 1, blocked_by: "macos-local-network" };
const show = (health: LanDiscoverability | null, lanOn = true) => render(() => <LanLocalNetworkNotice lanOn={lanOn} health={health} />);
const notice = () => screen.queryByTestId("lan-local-network-notice");

describe("LanLocalNetworkNotice", () => {
    beforeEach(() => {
        h.surface = "desktop";
        h.mac = true;
        h.openExternal.mockReset();
    });
    afterEach(cleanup);

    it("says macOS is blocking the local network, and opens that settings page", () => {
        show(blocked);
        expect(notice()?.textContent).toContain("macOS is blocking the local network");
        expect(document.body.textContent).toContain("Switch on AgentMux's entry");
        fireEvent.click(screen.getByTestId("lan-local-network-open"));
        expect(h.openExternal).toHaveBeenCalledWith(LOCAL_NETWORK_SETTINGS_URL);
    });

    it("is absent for any other trouble, with LAN off, and with nothing known", () => {
        show({ state: "undiscoverable", missing: [], rebuilds: 1 });
        show(blocked, false);
        show(null);
        expect(notice()).toBeNull();
    });

    it("names Headless's own entry on a web page, with no button from another computer", () => {
        h.surface = "web";
        show(blocked);
        expect(document.body.textContent).toContain("agentmux_srv");
        // The test page is on localhost, but its browser is not a Mac's.
        expect(screen.queryByTestId("lan-local-network-open")).toBeNull();
    });

    it("offers the button only where it opens this Mac's settings", () => {
        const mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)";
        expect(canOpenLocalNetworkSettings("desktop", true, "", "")).toBe(true);
        expect(canOpenLocalNetworkSettings("desktop", false, "", mac)).toBe(false);
        expect(canOpenLocalNetworkSettings("web", true, "127.0.0.1", mac)).toBe(true);
        expect(canOpenLocalNetworkSettings("web", true, "localhost", mac)).toBe(true);
        expect(canOpenLocalNetworkSettings("web", true, "server.example", mac)).toBe(false);
        expect(canOpenLocalNetworkSettings("web", true, "localhost", "Mozilla/5.0 (Windows NT 10.0)")).toBe(false);
    });
});
