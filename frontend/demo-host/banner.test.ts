// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";
import {
    DEMO_BANNER_TEXT,
    DEMO_EXTERNAL_LINK_NOTE,
    DEMO_RESET_LABEL,
    installDemoBanner,
    offerDemoReset,
    showDemoNotice,
} from "./banner";
import { installDemoGuards, isExternalHref } from "./guards";
import { createLog } from "./transport/log";

afterEach(() => {
    document.body.innerHTML = "";
    vi.restoreAllMocks();
});

describe("the demo data banner", () => {
    it("shows the fixed DEMO DATA bar outside the app and restores it when removed", async () => {
        const dispose = installDemoBanner(document);
        const bar = document.getElementById("agentmux-demo-banner");
        expect(bar).not.toBeNull();
        expect(bar?.textContent).toBe(DEMO_BANNER_TEXT);
        expect(bar?.style.position).toBe("fixed");
        expect(bar?.getAttribute("role")).toBe("note");
        bar?.remove();
        await new Promise((resolve) => setTimeout(resolve, 0));
        expect(document.getElementById("agentmux-demo-banner")?.textContent).toBe(DEMO_BANNER_TEXT);
        expect(document.querySelectorAll("#agentmux-demo-banner")).toHaveLength(1);
        dispose();
        expect(document.getElementById("agentmux-demo-banner")).toBeNull();
    });

    it("keeps its own strip under the app instead of covering it", () => {
        const dispose = installDemoBanner(document);
        expect(document.body.style.height).toBe("calc(100vh - 32px)");
        expect(document.getElementById("agentmux-demo-banner")?.parentElement).toBe(document.documentElement);
        dispose();
        expect(document.body.style.height).toBe("");
    });

    it("offers a reset once there is something to drop, and keeps it when the bar is put back", async () => {
        const dispose = installDemoBanner(document);
        const button = () => document.querySelector<HTMLButtonElement>("#agentmux-demo-banner button");
        expect(button()).toBeNull();
        const onReset = vi.fn();
        offerDemoReset(onReset, document);
        offerDemoReset(onReset, document);
        expect(document.querySelectorAll("#agentmux-demo-banner button")).toHaveLength(1);
        expect(button()?.textContent).toBe(DEMO_RESET_LABEL);
        document.getElementById("agentmux-demo-banner")?.remove();
        await new Promise((resolve) => setTimeout(resolve, 0));
        button()?.click();
        expect(onReset).toHaveBeenCalledTimes(1);
        dispose();
    });

    it("shows a host-level notice separately from the app tree", () => {
        showDemoNotice("Example note", document, 50);
        expect(document.getElementById("agentmux-demo-notice")?.textContent).toBe("Example note");
    });
});

describe("the demo host guards", () => {
    it("tells an external href from one that stays in the demo", () => {
        const base = "http://localhost:3000/demo/";
        expect(isExternalHref("#pane", base)).toBe(false);
        expect(isExternalHref("/demo/assets/app.js", base)).toBe(false);
        expect(isExternalHref("https://docs.agentmux.ai", base)).toBe(true);
        expect(isExternalHref("mailto:hello@example.com", base)).toBe(true);
    });

    it("records a CSP violation as an error and keeps external links inside the page", () => {
        const log = createLog();
        const dispose = installDemoGuards(log, window, document);
        const violation = new Event("securitypolicyviolation");
        Object.assign(violation, { effectiveDirective: "connect-src", blockedURI: "https://example.com/x" });
        document.dispatchEvent(violation);
        expect(log.errors.join("\n")).toContain("blocked request: connect-src https://example.com/x");

        const anchor = document.createElement("a");
        anchor.href = "https://docs.agentmux.ai";
        anchor.textContent = "docs";
        document.body.appendChild(anchor);
        const event = new MouseEvent("click", { bubbles: true, cancelable: true });
        anchor.dispatchEvent(event);
        expect(event.defaultPrevented).toBe(true);
        expect(document.getElementById("agentmux-demo-notice")?.textContent).toBe(DEMO_EXTERNAL_LINK_NOTE);

        expect(window.open("https://docs.agentmux.ai")).toBeNull();
        dispose();
    });
});
