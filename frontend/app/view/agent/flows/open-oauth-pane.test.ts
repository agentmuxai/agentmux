// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Tests for openOAuthBrowserPane (P2.1 of SPEC_REAUTH_FROM_AUTH_ERROR_2026_06_20,
 * flipped to system-browser-first — retro-agent-login-browser-2026-07-18).
 *
 * System-browser-first, in-app-pane fallback, never-throws contract:
 *   - success → open_external fires, returns "external"
 *   - open_external throws → createBlock with a browser BlockDef, returns "pane"
 *   - both fail → returns "failed" (no throw)
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({
    createBlock: vi.fn(),
    invokeCommand: vi.fn(),
    testMode: { on: false },
    openInAgentPane: vi.fn(),
}));

vi.mock("./test-mode-login", () => ({
    signInTestMode: () => hub.testMode.on,
    openInAgentPane: hub.openInAgentPane,
}));

vi.mock("@/app/store/block-layout-actions", () => ({
    createBlock: hub.createBlock,
}));

vi.mock("@/app/platform/ipc", () => ({
    invokeCommand: hub.invokeCommand,
}));

import { openOAuthBrowserPane } from "./open-oauth-pane";
import { installCefWireHost } from "../../../../test/cef-wire-host";

installCefWireHost();

const URL = "https://claude.ai/oauth/authorize?client_id=abc";

beforeEach(() => {
    hub.createBlock.mockReset();
    hub.invokeCommand.mockReset();
    hub.openInAgentPane.mockReset();
    hub.testMode.on = false;
});
afterEach(() => vi.clearAllMocks());

describe("openOAuthBrowserPane", () => {
    it("opens the system browser and returns 'external' on success", async () => {
        hub.invokeCommand.mockResolvedValue(undefined);
        const result = await openOAuthBrowserPane(URL);

        expect(result).toBe("external");
        expect(hub.invokeCommand).toHaveBeenCalledExactlyOnceWith("open_external", { url: URL });
        expect(hub.createBlock).not.toHaveBeenCalled();
    });

    it("falls back to an in-app browser pane and returns 'pane' when the system browser fails", async () => {
        hub.invokeCommand.mockRejectedValue(new Error("no shell"));
        hub.createBlock.mockResolvedValue("block-1");
        const result = await openOAuthBrowserPane(URL);

        expect(result).toBe("pane");
        expect(hub.createBlock).toHaveBeenCalledExactlyOnceWith({ meta: { view: "browser", url: URL } });
    });

    it("in sign-in test mode, opens the page in the named agent's own pane and never touches the system browser", async () => {
        hub.testMode.on = true;
        hub.openInAgentPane.mockResolvedValue(undefined);
        const result = await openOAuthBrowserPane(URL, "korp");

        expect(result).toBe("pane");
        expect(hub.openInAgentPane).toHaveBeenCalledExactlyOnceWith("korp", URL);
        expect(hub.invokeCommand).not.toHaveBeenCalled();
        expect(hub.createBlock).not.toHaveBeenCalled();
    });

    it("in sign-in test mode, a login with no agent opens as it always did", async () => {
        hub.testMode.on = true;
        hub.invokeCommand.mockResolvedValue(undefined);

        await expect(openOAuthBrowserPane(URL)).resolves.toBe("external");
        expect(hub.openInAgentPane).not.toHaveBeenCalled();
    });

    it("with test mode off, a named agent changes nothing", async () => {
        hub.invokeCommand.mockResolvedValue(undefined);

        await expect(openOAuthBrowserPane(URL, "korp")).resolves.toBe("external");
        expect(hub.openInAgentPane).not.toHaveBeenCalled();
    });

    it("in sign-in test mode, if srv will not open the pane, the page opens the usual way", async () => {
        hub.testMode.on = true;
        hub.openInAgentPane.mockRejectedValue(new Error("sign-in test mode is off"));
        hub.invokeCommand.mockResolvedValue(undefined);

        await expect(openOAuthBrowserPane(URL, "korp")).resolves.toBe("external");
    });

    it("returns 'failed' (no throw) when both the system browser and pane fail", async () => {
        hub.invokeCommand.mockRejectedValue(new Error("no shell"));
        hub.createBlock.mockRejectedValue(new Error("no layout model"));

        await expect(openOAuthBrowserPane(URL)).resolves.toBe("failed");
    });
});
