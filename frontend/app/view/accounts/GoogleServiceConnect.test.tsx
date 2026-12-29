// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A Google service's Connect: Gmail for early users is told what Google's screen will say before it opens, and is
// told it is full instead of being sent to Google's error.

import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({ clientGet: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { AccountOAuthClientGetCommand: rpc.clientGet } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
const caps = vi.hoisted(() => ({ pageAccess: "host-proves" }));
vi.mock("@/app/store/server-caps", () => ({ serverCapIs: (id: string, value: string) => id === "page.access" && value === caps.pageAccess }));
vi.mock("./OAuthConnectPanel", () => ({
    OAuthConnectPanel: () => {
        const el = document.createElement("div");
        el.dataset.testid = "connect-panel";
        return el;
    },
}));

import { SERVICES } from "./google-services";
import { GoogleServiceConnect } from "./GoogleServiceConnect";

const gmail = SERVICES.find((s) => s.service === "gmail")!;
const drive = SERVICES.find((s) => s.service === "drive")!;
const BASE = { saved: false, hasSecret: false, builtinAvailable: true, offeredServices: ["drive", "gmail"] };

beforeEach(() => {
    rpc.clientGet.mockResolvedValue({ ...BASE, gmailEarly: { available: true, open: true, clientId: "early" } });
});

afterEach(() => {
    caps.pageAccess = "host-proves";
    cleanup();
    rpc.clientGet.mockReset();
});

describe("GoogleServiceConnect", () => {
    it("tells the person what Google will show before Gmail's sign-in, and then offers it", async () => {
        render(() => <GoogleServiceConnect info={gmail} onClose={() => {}} />);
        const notice = await screen.findByTestId("gmail-early-notice");
        expect(notice.textContent).toContain("Google hasn't verified this app");
        expect(notice.textContent).toContain("click Advanced");
        expect(notice.textContent).toContain("first 100 people");
        expect(screen.getByTestId("connect-panel")).toBeTruthy();
    });

    it("says to connect from the desktop app in a cloud workspace, and offers no sign-in there", () => {
        caps.pageAccess = "cloud-gateway";
        render(() => <GoogleServiceConnect info={gmail} onClose={() => {}} />);
        expect(screen.getByText(/Gmail can't be connected from a cloud workspace yet/)).toBeTruthy();
        expect(screen.queryByTestId("connect-panel")).toBeNull();
        expect(screen.queryByTestId("gmail-early-notice")).toBeNull();
    });

    it("says early access is full instead of sending the person to Google", async () => {
        rpc.clientGet.mockResolvedValue({ ...BASE, gmailEarly: { available: true, open: false, clientId: "early" } });
        render(() => <GoogleServiceConnect info={gmail} onClose={() => {}} />);
        const notice = await screen.findByTestId("gmail-early-notice");
        expect(notice.textContent).toContain("Gmail early access is full");
        expect(screen.queryByTestId("connect-panel")).toBeNull();
    });

    it("says nothing of it for Drive, for a build without the early-access client, or for a client the person brought", async () => {
        const { unmount } = render(() => <GoogleServiceConnect info={drive} onClose={() => {}} />);
        expect(await screen.findByTestId("connect-panel")).toBeTruthy();
        expect(screen.queryByTestId("gmail-early-notice")).toBeNull();
        unmount();
        rpc.clientGet.mockResolvedValue({ ...BASE, gmailEarly: { available: false, open: true, clientId: "early" } });
        const second = render(() => <GoogleServiceConnect info={gmail} onClose={() => {}} />);
        expect(await screen.findByTestId("connect-panel")).toBeTruthy();
        expect(screen.queryByTestId("gmail-early-notice")).toBeNull();
        second.unmount();
        rpc.clientGet.mockResolvedValue({ ...BASE, saved: true, mode: "byo", gmailEarly: { available: true, open: true, clientId: "early" } });
        render(() => <GoogleServiceConnect info={gmail} onClose={() => {}} />);
        expect(await screen.findByTestId("connect-panel")).toBeTruthy();
        expect(screen.queryByTestId("gmail-early-notice")).toBeNull();
    });
});
