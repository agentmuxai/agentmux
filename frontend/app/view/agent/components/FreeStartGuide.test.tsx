// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { makeTestHostApi } from "@/app/host/test-host";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FreeStartGuide } from "./FreeStartGuide";

afterEach(() => cleanup());

const NOW = () => new Date("2026-10-29T12:00:00Z");

function renderGuide(provider: string, openExternal = vi.fn(), now = NOW) {
    window.api = makeTestHostApi({ openExternal } as never);
    return render(() => <FreeStartGuide provider={provider} name="OpenCode" now={now} />);
}

describe("FreeStartGuide", () => {
    it("shows the lead, the steps and the day the claims were checked", () => {
        const { getByTestId, container } = renderGuide("opencode");
        expect(getByTestId("agent-free-guide").textContent).toContain("Free models through OpenCode");
        expect(container.querySelector("[data-testid=agent-free-guide-disclosure]")).toBeNull();
        expect(getByTestId("agent-free-guide-open").textContent).toContain("Open the sign-up page");
        expect(container.querySelectorAll(".agent-free-guide-steps li").length).toBeGreaterThanOrEqual(2);
        expect(getByTestId("agent-free-guide-checked").textContent).toBe("checked 2026-10-29");
    });

    it("opens the sign-up page from the data in the system browser, and only that page", () => {
        const openExternal = vi.fn();
        const { getByTestId } = renderGuide("opencode", openExternal);
        fireEvent.click(getByTestId("agent-free-guide-open"));
        expect(openExternal).toHaveBeenCalledTimes(1);
        expect(openExternal).toHaveBeenCalledWith("https://opencode.ai/auth");
    });

    it("marks a stale claim in words", () => {
        const { getByTestId } = renderGuide("opencode", vi.fn(), () => new Date("2027-03-01T12:00:00Z"));
        expect(getByTestId("agent-free-guide-checked").textContent).toBe("Not re-checked since 2026-10-29");
    });

    it("keeps the Grok explanation behind Get a Grok account until the disclosure is opened", () => {
        const openExternal = vi.fn();
        window.api = makeTestHostApi({ openExternal } as never);
        const { getByTestId } = render(() => (
            <FreeStartGuide provider="grok" name="Grok Build" now={() => new Date("2026-12-06T12:00:00Z")} />
        ));
        const details = getByTestId("agent-free-guide-disclosure") as HTMLDetailsElement;
        // Closed: the account is assumed. The explanation, including the plans link, sits inside.
        expect(details.open).toBe(false);
        expect(getByTestId("agent-free-guide-get-account").textContent).toBe("Get a Grok account");
        expect(details.querySelector("[data-testid=agent-free-guide-open]")).toBeTruthy();
        // jsdom does not run the disclosure toggle, so open it the way a click does in a browser.
        details.open = true;
        expect(details.querySelector(".agent-free-guide-title")?.textContent).toBe("Sign in to Grok Build");
        expect(details.querySelector(".agent-free-guide-lead")?.textContent).toBe(
            "Sign in with your Grok or X account. A SuperGrok or X Premium subscription on it is used; without one, Grok Build is free to try with limits."
        );
        expect(getByTestId("agent-free-guide-open").textContent).toContain("See plans");
        expect(getByTestId("agent-free-guide-open").textContent).not.toContain("Open the sign-up page");
        fireEvent.click(getByTestId("agent-free-guide-open"));
        expect(openExternal).toHaveBeenCalledTimes(1);
        expect(openExternal).toHaveBeenCalledWith("https://grok.com/pricing");
        expect(getByTestId("agent-free-guide").textContent).toMatch(/device-code/);
        expect(details.textContent).not.toMatch(/for free|4\.5|aren't published/);
        expect(getByTestId("agent-free-guide-checked").textContent).toBe("checked 2026-12-06");
    });

    it("renders nothing for a provider without a free sign-in route", () => {
        const { queryByTestId } = renderGuide("codex");
        expect(queryByTestId("agent-free-guide")).toBeNull();
    });
});
